"""No-program controls for the smoke runner's result judgement, folder ownership, redaction and step outcomes."""
import copy
import contextlib
import io
import json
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
            folder = parent / ('harness.' + RUN)
            folder.mkdir()
            with self.assertRaisesRegex(CouldNotRun, 'SMOKE_RESULT_MISSING'):
                smoke.load_result(parent)
            (folder / 'result.json').write_text(json.dumps(dict(green(), runId='f' * 32)), encoding='utf-8')
            with self.assertRaisesRegex(CouldNotRun, 'SMOKE_RESULT_RUN'):
                smoke.load_result(parent)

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
    def command(self, work, steps):
        """Runs main with made-up step outcomes; a smoke step that did not time out leaves a result of its own run."""
        def run_step(command, root, output, environment, limit, roots):
            name = output.name.split('.')[2]
            code, timed_out = steps[name]
            if name in ('green', 'control') and not timed_out:
                folder = Path(command[command.index('--runs') + 1]) / ('harness.' + RUN)
                folder.mkdir()
                result = dict(green() if name == 'green' else control(), exitCode=code)
                (folder / 'result.json').write_text(json.dumps(result), encoding='utf-8')
            return code, timed_out
        with mock.patch.object(sys, 'argv', ['run_ipc_smoke.py', '--work', str(work)]), contextlib.redirect_stdout(io.StringIO()) as shown:
            status = smoke.main(run_step)
        return status, shown.getvalue()

    def run_parents(self, work):
        return sorted(path.name.rsplit('.', 1)[-1] for path in work.glob('run.*'))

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
            folder = work / 'run.foreign' / ('harness.' + RUN)
            folder.mkdir(parents=True)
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
