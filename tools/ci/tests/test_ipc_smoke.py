"""No-program controls for the smoke runner's result judgement, folder ownership, redaction and step outcomes."""
import copy
import contextlib
import io
import json
import os
import sys
import tempfile
import unittest
from unittest import mock
from pathlib import Path
from support import ROOT
import run_ipc_smoke as smoke
from _common import CouldNotRun

RUN = '0123456789abcdef0123456789abcdef'
# Made-up folders beside the repository, so that each one is found only through its own entry.
ROOTS = [(ROOT, '<repository>'), (ROOT.parent / 'smoke-work', '<work>'), (ROOT.parent / 'smoke-target', '<target>'),
         (ROOT.parent / 'smoke-cargo', '<cargo>')]
# Exit code and timeout of each step when everything is as it should be.
STEPS = {'build': (0, False), 'leak-build': (0, False), 'tests-build': (0, False), 'tests': (0, False), 'green': (0, False),
         'control': (1, False)}


def green():
    return {'runId': RUN, 'exitCode': 0, 'findings': [], 'survivors': []}


def control():
    return {'runId': RUN, 'exitCode': 1, 'leakSamples': True, 'survivors': [],
            'findings': [{'code': 'LINK_CEILING', 'link': link, 'end': 'core', 'method': method} for link, method in smoke.EXPECTED_CONTROL]}


def run_folder(parent, run=RUN):
    """A run folder as crates/utai-harness/src/run.rs makes it."""
    folder = parent / f'h.{run[:8]}'
    folder.mkdir(parents=True)
    (folder / 'harness.marker').write_text(f'utai-harness\n{run}\n', encoding='utf-8', newline='\n')
    return folder


class SmokeJudgementTests(unittest.TestCase):
    def codes(self, findings):
        return [code for code, _ in findings]

    def test_both_results_as_required_pass(self):
        self.assertEqual(smoke.assess_green(0, green(), RUN, ROOTS), [])
        self.assertEqual(smoke.assess_control(1, control(), RUN, ROOTS), [])
        result = control()
        result['findings'].append({'code': 'LINK_BUDGET', 'link': smoke.EXPECTED_CONTROL[0][0]})
        self.assertEqual(smoke.assess_control(1, result, RUN, ROOTS), [])

    def test_green_with_a_finding(self):
        result = green()
        result['findings'] = [{'code': 'TAP_BITS'}]
        self.assertEqual(self.codes(smoke.assess_green(0, result, RUN, ROOTS)), ['SMOKE_GREEN_FINDINGS'])

    def test_green_with_the_leaking_build(self):
        result = dict(green(), leakSamples=True)
        self.assertEqual(self.codes(smoke.assess_green(0, result, RUN, ROOTS)), ['SMOKE_GREEN_LEAK'])

    def test_green_with_leak_samples_false(self):
        result = dict(green(), leakSamples=False)
        self.assertEqual(self.codes(smoke.assess_green(0, result, RUN, ROOTS)), ['SMOKE_GREEN_LEAK'])

    def test_control_with_exit_zero(self):
        result = dict(control(), exitCode=0)
        self.assertEqual(self.codes(smoke.assess_control(0, result, RUN, ROOTS)), ['CONTROL_PASSED'])

    def test_control_with_exit_three(self):
        result = dict(control(), exitCode=3)
        self.assertEqual(self.codes(smoke.assess_control(3, result, RUN, ROOTS)), ['CONTROL_WRONG_EXIT'])

    def test_control_with_either_required_finding_missing(self):
        for index in range(2):
            result = control()
            result['findings'].pop(index)
            self.assertEqual(self.codes(smoke.assess_control(1, result, RUN, ROOTS)), ['CONTROL_FINDINGS'])

    def test_control_with_an_additional_finding(self):
        result = control()
        result['findings'].append({'code': 'TAP_BITS'})
        self.assertEqual(self.codes(smoke.assess_control(1, result, RUN, ROOTS)), ['CONTROL_UNEXPECTED_FINDING'])

    def test_control_with_the_ordinary_build(self):
        result = control()
        result.pop('leakSamples')
        self.assertEqual(self.codes(smoke.assess_control(1, result, RUN, ROOTS)), ['CONTROL_ORDINARY_BUILD'])

    def test_each_judgement_checks_the_result_it_is_given(self):
        for assess, result in ((smoke.assess_green, green()), (smoke.assess_control, control())):
            for broken, code in ((dict(result, runId='f' * 32), 'SMOKE_RESULT_RUN'),
                                 (dict(result, findings=[{'link': 'core-audio'}]), 'SMOKE_RESULT_INVALID'),
                                 (dict(result, exitCode='1'), 'SMOKE_RESULT_INVALID'),
                                 ({key: value for key, value in result.items() if key != 'survivors'},
                                  'SMOKE_RESULT_INVALID')):
                with self.subTest(assess=assess.__name__, code=code), self.assertRaisesRegex(CouldNotRun, code):
                    assess(result['exitCode'], broken, RUN, ROOTS)

    def test_missing_result_and_result_from_another_run(self):
        with tempfile.TemporaryDirectory() as temporary:
            parent = Path(temporary)
            folder = run_folder(parent)
            with self.assertRaisesRegex(CouldNotRun, 'SMOKE_RESULT_MISSING'):
                smoke.load_result(parent)
            for run in ('f' * 32, RUN[:8] + 'f' * 24):
                (folder / 'result.json').write_text(json.dumps(dict(green(), runId=run)), encoding='utf-8')
                with self.subTest(run=run), self.assertRaisesRegex(CouldNotRun, 'SMOKE_RESULT_RUN: result.json belongs to another run'):
                    smoke.load_result(parent)
            (folder / 'result.json').write_text(json.dumps(green()), encoding='utf-8')
            self.assertEqual(smoke.load_result(parent), (green(), RUN))

    def test_a_run_folder_without_the_marker_of_its_run_is_refused(self):
        with tempfile.TemporaryDirectory() as temporary:
            parent = Path(temporary)
            folder = run_folder(parent)
            (folder / 'result.json').write_text(json.dumps(green()), encoding='utf-8')
            marker = folder / 'harness.marker'
            for text in ('', f'utai-harness\n{RUN[:8]}\n', f'another\n{RUN}\n', 'utai-harness\n' + 'f' * 32 + '\n'):
                marker.write_text(text, encoding='utf-8', newline='\n')
                with self.subTest(text=text), self.assertRaisesRegex(CouldNotRun, 'SMOKE_RESULT_RUN: .* does not name its run'):
                    smoke.load_result(parent)
            marker.unlink()
            with self.assertRaisesRegex(CouldNotRun, 'SMOKE_RESULT_RUN: .* cannot be read'):
                smoke.load_result(parent)

    def test_the_limit_of_a_run_parent_is_the_one_of_the_harness(self):
        source = (ROOT / 'crates/utai-harness/src/run.rs').read_text(encoding='utf-8')
        self.assertIn(f'pub const RUN_PARENT_MAX_BYTES: usize = {smoke.RUN_PARENT_MAX_BYTES};', source)
        self.assertIn(f'pub const RUNS_VARIABLE: &str = "{smoke.RUNS_VARIABLE}";', source)
        smoke.check_parent(Path('x' * smoke.RUN_PARENT_MAX_BYTES))
        for name in ('x' * (smoke.RUN_PARENT_MAX_BYTES + 1), 'ウ' * 24):
            with self.assertRaisesRegex(CouldNotRun, f'has {len(name.encode())} bytes and may have 70,'):
                smoke.check_parent(Path(name))

    def test_a_network_parent_has_the_bytes_of_its_extended_form_as_in_the_harness(self):
        share = '\\\\server\\share\\'
        smoke.check_parent(Path(share + 'x' * (64 - len(share))))
        with self.assertRaisesRegex(CouldNotRun, 'has 71 bytes and may have 70,'):
            smoke.check_parent(Path(share + 'x' * (65 - len(share))))
        # The extended form itself is counted as it is.
        extended = '\\\\?\\UNC\\server\\share\\'
        smoke.check_parent(Path(extended + 'x' * (70 - len(extended))))

    def test_work_folder_without_marker_is_refused_and_untouched(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = Path(temporary)
            (work / 'foreign.txt').write_text('keep', encoding='utf-8')
            with self.assertRaisesRegex(CouldNotRun, 'no smoke marker'):
                smoke.prepare(ROOT, work)
            self.assertEqual((work / 'foreign.txt').read_text(encoding='utf-8'), 'keep')

    def test_added_shell_control_pair_is_data(self):
        expected = smoke.EXPECTED_CONTROL + [('core<->shell', 'transport.stateChanged')]
        result = control()
        result['findings'].append({'code': 'LINK_CEILING', 'link': expected[-1][0], 'end': 'core', 'method': expected[-1][1]})
        self.assertEqual(smoke.assess_control(1, result, RUN, ROOTS, expected), [])

    def test_a_ceiling_reported_at_both_ends_of_an_added_link_passes(self):
        expected = smoke.EXPECTED_CONTROL + [('core<->shell', 'transport.stateChanged')]
        result = control()
        for end in ('core', 'shell'):
            result['findings'].append({'code': 'LINK_CEILING', 'link': expected[-1][0], 'end': end, 'method': expected[-1][1]})
        self.assertEqual(smoke.assess_control(1, result, RUN, ROOTS, expected), [])

    def test_repeated_finding_and_mismatched_exit_are_found(self):
        result = control()
        result['findings'].append(copy.deepcopy(result['findings'][0]))
        self.assertEqual(self.codes(smoke.assess_control(1, result, RUN, ROOTS)), ['CONTROL_FINDINGS'])
        result = dict(green(), exitCode=1)
        self.assertEqual(self.codes(smoke.assess_green(0, result, RUN, ROOTS)), ['SMOKE_RESULT_EXIT'])

    def test_a_local_folder_in_either_result_is_found(self):
        for path, placeholder in ROOTS:
            for spelling, media in (('native', str(path / 'export.wav')), ('forward slash', (path / 'export.wav').as_posix())):
                with self.subTest(root=placeholder, spelling=spelling):
                    self.assertEqual(self.codes(smoke.assess_green(0, dict(green(), media=media), RUN, ROOTS)), ['SMOKE_RESULT_PATH'])
                    self.assertEqual(self.codes(smoke.assess_control(1, dict(control(), media=media), RUN, ROOTS)), ['SMOKE_RESULT_PATH'])

    def test_step_timeout_ends_the_process_object_it_started(self):
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / 'step.test.log'
            with mock.patch.object(smoke.subprocess, 'Popen') as start, contextlib.redirect_stdout(io.StringIO()) as shown:
                process = start.return_value
                process.wait.side_effect = [smoke.subprocess.TimeoutExpired(['fixture'], 1), 1]
                code, expired = smoke.step(['fixture'], ROOT, output, {}, 1, [])
            self.assertEqual(code, 1)
            self.assertTrue(expired)
            process.kill.assert_called_once_with()
            self.assertEqual(process.wait.call_args_list, [mock.call(timeout=1), mock.call(timeout=5)])
            self.assertNotEqual(start.call_args.kwargs['stdout'], smoke.subprocess.PIPE)
            self.assertIn('processes of that run may be left', shown.getvalue())

    def test_an_earlier_output_file_is_never_reused_or_deleted(self):
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / 'step.test.log'
            output.write_bytes(b'earlier output')
            with mock.patch.object(smoke.subprocess, 'Popen') as start:
                with self.assertRaises(CouldNotRun):
                    smoke.step(['fixture'], ROOT, output, {}, 1, [])
                start.assert_not_called()
            self.assertEqual(output.read_bytes(), b'earlier output')


class SmokeCommandTests(unittest.TestCase):
    def command(self, work, steps, *arguments, named='', limit=1000):
        """Runs main with made-up step outcomes; a smoke step that did not time out leaves a result of its own run. The
        length of this machine's folders plays no part by default."""
        self.environments, self.roots = {}, {}

        def run_step(command, root, output, environment, limit, roots):
            name = output.name.split('.')[2]
            self.environments[name], self.roots[name] = environment, roots
            code, timed_out = steps[name]
            if name in ('green', 'control') and not timed_out:
                folder = run_folder(Path(command[command.index('--runs') + 1]))
                result = dict(green() if name == 'green' else control(), exitCode=code)
                (folder / 'result.json').write_text(json.dumps(result), encoding='utf-8')
            return code, timed_out
        with (mock.patch.object(sys, 'argv', ['run_ipc_smoke.py', '--work', str(work), *arguments]),
              mock.patch.object(smoke, 'RUN_PARENT_MAX_BYTES', limit),
              mock.patch.dict(os.environ, {smoke.RUNS_VARIABLE: named}), contextlib.redirect_stdout(io.StringIO()) as shown):
            status = smoke.main(run_step)
        return status, shown.getvalue()

    def run_parents(self, work):
        names = [path.name for path in work.glob('r.*')]
        for name in names:
            self.assertRegex(name, r'\Ar\.[0-9a-f]{8}\.(green|control)\Z')
        return sorted(name.rsplit('.', 1)[-1] for name in names)

    def test_a_named_folder_takes_the_runs_of_the_tests_and_of_the_smoke(self):
        failed = dict(STEPS, tests=(101, False))
        for by_argument in (True, False):
            with self.subTest(by_argument=by_argument), tempfile.TemporaryDirectory() as temporary:
                work, runs = Path(temporary) / 'work', Path(temporary) / 'runs'
                named = {'named': str(runs)} if not by_argument else {}
                arguments = ('--runs', str(runs)) if by_argument else ()
                status, shown = self.command(work, failed, *arguments, **named)
                self.assertEqual(status, 1, shown)
                self.assertEqual(self.environments['tests'][smoke.RUNS_VARIABLE], str(runs.resolve()))
                self.assertIn((runs.resolve(), '<runs>'), self.roots['tests'])
                self.assertEqual((self.run_parents(runs), self.run_parents(work)), (['control', 'green'], []))
                for left in runs.iterdir():
                    smoke.remove_passed(left, runs.resolve())
                status, shown = self.command(work, STEPS, *arguments, **named)
                self.assertEqual(status, 0, shown)
                self.assertEqual(list(runs.iterdir()), [])

    def test_a_parent_above_the_limit_is_refused_before_the_first_step(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = Path(temporary).resolve()
            for arguments in ((), ('--runs', str(work / 'runs'))):
                with self.subTest(arguments=arguments), self.assertRaisesRegex(CouldNotRun, 'may have 8,.* with --runs'):
                    self.command(work, {}, *arguments, limit=8)
            # A named folder that fits itself also needs room for the two parents of the smoke.
            with self.assertRaisesRegex(CouldNotRun, 'with --runs'):
                self.command(work, {}, '--runs', str(work), limit=len(os.fsencode(work)) + 18)
            self.assertEqual(self.environments, {})

    def test_a_target_folder_too_deep_for_the_harness_tests_is_refused_unless_a_folder_is_named(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = Path(temporary).resolve()
            # WORK has just enough room for the two parents of the smoke, so only the target folder is too deep.
            limit = len(os.fsencode(work)) + 19
            target = work / ('x' * 40)
            with mock.patch.dict(os.environ, {'CARGO_TARGET_DIR': str(target)}):
                with self.assertRaisesRegex(CouldNotRun, f'has {len(os.fsencode(target / "tmp"))} bytes and may have {limit},'):
                    self.command(work, {}, limit=limit)
                self.assertEqual(self.environments, {})
                status, shown = self.command(work, STEPS, '--runs', str(work), limit=limit)
                self.assertEqual(status, 0, shown)

    def test_a_folder_for_runs_inside_the_repository_is_refused_and_not_made(self):
        with tempfile.TemporaryDirectory() as temporary:
            with self.assertRaisesRegex(CouldNotRun, 'outside the repository'):
                self.command(Path(temporary), {}, '--runs', str(ROOT / 'runs-of-a-test'))
            self.assertFalse((ROOT / 'runs-of-a-test').exists())

    def test_failed_harness_tests_are_a_finding_and_keep_both_runs(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = Path(temporary)
            status, shown = self.command(work, dict(STEPS, tests=(101, False)))
            self.assertEqual(status, 1, shown)
            self.assertIn('SMOKE_HARNESS_TESTS harness tests exited 101', shown)
            self.assertEqual(self.run_parents(work), ['control', 'green'])

    def test_harness_tests_that_do_not_build_are_a_finding_and_are_not_run(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = Path(temporary)
            steps = dict(STEPS, **{'tests-build': (101, False)})
            del steps['tests']  # running the tests step would raise KeyError in the made-up runner
            status, shown = self.command(work, steps)
            self.assertEqual(status, 1, shown)
            self.assertIn('SMOKE_HARNESS_TESTS harness tests could not be built, exit 101', shown)
            self.assertEqual(self.run_parents(work), ['control', 'green'])

    def test_a_failed_build_could_not_run(self):
        with tempfile.TemporaryDirectory() as temporary:
            status, shown = self.command(Path(temporary), dict(STEPS, build=(101, False)))
            self.assertEqual(status, 2, shown)
            self.assertIn('NOT_RUN diagnostic programs could not be built', shown)

    def test_a_green_run_over_its_limit_could_not_run_and_keeps_both_runs(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = Path(temporary)
            status, shown = self.command(work, dict(STEPS, green=(1, True)))
            self.assertEqual(status, 2, shown)
            self.assertIn('NOT_RUN green exceeded its deadline', shown)
            self.assertEqual(self.run_parents(work), ['control', 'green'])

    def test_a_full_pass_removes_both_runs_and_leaves_only_the_marker(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = Path(temporary)
            status, shown = self.command(work, STEPS)
            self.assertEqual(status, 0, shown)
            self.assertEqual([path.name for path in work.iterdir()], [smoke.MARKER])

    def test_a_run_parent_without_its_marker_is_refused_and_kept(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = Path(temporary).resolve()
            folder = run_folder(work / 'r.foreign')
            with self.assertRaisesRegex(CouldNotRun, 'unowned'):
                smoke.remove_passed(folder.parent, work)
            self.assertTrue(folder.is_dir())

    def test_every_spelling_of_a_root_is_replaced(self):
        path = ROOT.parent / 'smoke-work'
        for spelling, text in (('native', str(path)), ('forward slash', path.as_posix()), ('JSON', json.dumps(str(path))[1:-1])):
            with self.subTest(spelling=spelling):
                self.assertEqual(smoke.redact(f'log {text}/step.log', [(path, '<work>')]), 'log <work>/step.log')

    def test_a_root_inside_another_keeps_its_own_placeholder(self):
        target = ROOT / 'target'
        self.assertEqual(smoke.redact(f'built {target} here', [(ROOT, '<repository>'), (target, '<target>')]), 'built <target> here')
