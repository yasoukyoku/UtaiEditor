"""Step controls for the drill command; no application or desktop is needed."""
import contextlib
import io
import os
import sys
from unittest import mock
from support import CheckTest, ROOT
import run_drill_kit as kit
import run_ipc_smoke as smoke
import run_all
from _common import workspaces
from pathlib import Path
import subprocess


class DrillKitTests(CheckTest):
    def test_shared_step_and_redactor(self):
        self.assertIs(kit.step, smoke.step)
        self.assertIs(kit.redact, smoke.redact)
        self.assertIs(kit.prepare, smoke.prepare)

    def test_good_steps_and_one_failed_step_at_a_time(self):
        good = [(name, 0, False) for name, *_ in kit.commands(ROOT)]
        self.assertEqual(kit.assess(good).findings, [])
        for index, (name, _, _) in enumerate(good):
            with self.subTest(name=name):
                broken = good.copy()
                broken[index] = name, 101, False
                report = kit.assess(broken)
                self.assertEqual([item[2] for item in report.findings], ['DRILL_' + name.upper()])
                self.assertEqual(report.errors, [])

    def test_each_deadline_is_an_operational_error(self):
        for name, *_ in kit.commands(ROOT):
            report = kit.assess([(name, 1, True)])
            self.assertEqual(report.findings, [])
            self.assertEqual(len(report.errors), 1)
            self.assertIn(name + ' exceeded its deadline', report.errors[0])

    def run_main(self, work, *arguments, limit=1000):
        """The steps of a run in which each one passes; the length of this machine's folders plays no part by default."""
        calls = []

        def step(command, directory, output, environment, limit, roots):
            calls.append((command, directory, output, environment, limit, roots))
            if command == ['rustc', '-V']:
                output.write_text('rustc 1.100.1 (fixture)\n', encoding='utf-8')
            elif command[1] == 'test' and '--no-run' not in command:
                name = 'programs' if '--test' in command else 'utai_drill_kit'
                output.write_text(f'Running tests/{name}.rs (target/{name}-abcd.exe)\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n', encoding='utf-8')
            return 0, False

        with (mock.patch.object(sys, 'argv', ['run_drill_kit.py', '--work', str(work), *arguments]),
              mock.patch.object(smoke, 'RUN_PARENT_MAX_BYTES', limit), mock.patch.dict(os.environ, {smoke.RUNS_VARIABLE: ''}),
              contextlib.redirect_stdout(io.StringIO())):
            self.assertEqual(kit.main(step), 0)
        return calls

    def test_the_named_folder_for_runs_reaches_every_step(self):
        work = self.scratch()
        for call in self.run_main(work):
            self.assertEqual(call[3][smoke.RUNS_VARIABLE], '')
        runs = work / 'runs'
        for call in self.run_main(work, '--runs', str(runs)):
            self.assertEqual(call[3][smoke.RUNS_VARIABLE], str(runs.resolve()))
            self.assertIn((runs.resolve(), '<runs>'), call[5])
        self.assertTrue(runs.is_dir())

    def test_a_parent_above_the_limit_is_refused_before_the_first_step(self):
        work = self.scratch()
        for arguments in ((), ('--runs', str(work / 'runs'))):
            with self.subTest(arguments=arguments), self.assertRaisesRegex(kit.CouldNotRun, 'may have 8,.* with --runs'):
                self.run_main(work, *arguments, limit=8)
        self.assertEqual(list(work.glob('step.*')), [])

    def test_commands_cwd_features_and_always_build(self):
        work = self.scratch()
        calls = self.run_main(work) + self.run_main(work)
        self.assertEqual(len(calls), 22)
        self.assertEqual(len({call[2] for call in calls}), 22)
        for command, directory, output, environment, limit, roots in calls:
            self.assertEqual(output.name.split('.')[0], 'step')
            # The runner resolves --work: a short (8.3) or linked TEMP has another form.
            self.assertEqual(output.parent, work.resolve())
            self.assertGreater(limit, 0)
            self.assertTrue(roots)
            self.assertIn('CARGO_TARGET_DIR', environment)
            if command[1] == 'build':
                self.assertEqual(directory, ROOT)
                self.assertIn('utai-stand-in-core', command)
            else:
                self.assertEqual(directory, ROOT / 'tools/drill-kit')
            if command[1] == 'test' and '--no-run' not in command:
                self.assertNotIn('machine', ','.join(command))
            if command[1] == 'clippy':
                self.assertIn('diag-programs,machine', command)
                self.assertEqual(command[-3:], ['--', '-D', 'warnings'])

    def test_the_crash_matrix_uses_the_programs_and_the_folder_of_the_steps_before(self):
        work = self.scratch()
        target = work / 'target'
        with mock.patch.dict(os.environ, {'CARGO_TARGET_DIR': str(target)}):
            plain, named = self.run_main(work), self.run_main(work, '--runs', str(work / 'runs'))
        for calls, out in ((plain, target / 'tmp'), (named, work / 'runs')):
            commands = [call[0] for call in calls]
            matrix = next(command for command in commands if command[1] == 'crash')
            debug = target.resolve() / 'debug'
            self.assertEqual(matrix, [str(debug / 'slice-e2e.exe'), 'crash', '--programs', str(debug), '--out', str(out.resolve())])
            builds = [index for index, command in enumerate(commands) if command[1] == 'build' or '--no-run' in command]
            self.assertGreater(commands.index(matrix), max(builds))
        # The matrix ends by itself after at most three minutes, and then its own verdict has to be in the log.
        self.assertGreater(kit.MATRIX_LIMIT, 180)

    def test_markers_cannot_be_used_by_the_other_command(self):
        work = self.scratch()
        kit.prepare(ROOT, work, marker=kit.MARKER, marker_text=kit.MARKER_TEXT)
        with self.assertRaisesRegex(kit.CouldNotRun, 'no smoke marker'):
            smoke.prepare(ROOT, work)
        work = self.scratch()
        smoke.prepare(ROOT, work)
        with self.assertRaisesRegex(kit.CouldNotRun, 'no command marker'):
            kit.prepare(ROOT, work, marker=kit.MARKER, marker_text=kit.MARKER_TEXT)

    def test_programs_zero_executed_is_a_finding_even_with_ignored_tests(self):
        good = 'Running tests/programs.rs (target/programs-abcd.exe)\ntest result: ok. 1 passed; 0 failed; 13 ignored; 0 measured; 0 filtered out\n'
        self.assertEqual(kit.assess_test_output(good, {}, programs=True).findings, [])
        report = kit.assess_test_output(good.replace('1 passed', '0 passed'), {}, programs=True)
        self.assertEqual([item[2] for item in report.findings], ['DRILL_PROGRAMS_ZERO'])

    def test_kit_package_zero_is_found_by_the_shared_parser(self):
        data = {'workspace_members':['kit'], 'packages':[{'id':'kit','name':'utai-drill-kit','targets':[{'name':'utai-drill-kit'}]}]}
        good = 'Running unittests src/lib.rs (target/utai_drill_kit-abcd.exe)\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(kit.assess_test_output(good,data).findings, [])
            report = kit.assess_test_output(good.replace('1 passed','0 passed'),data)
        self.assertEqual([item[2] for item in report.findings],['TEST_ZERO'])

    def test_kit_rustc_must_match_the_pin(self):
        self.assertEqual(kit.assess_toolchain('rustc 1.100.1 (fixture)', '1.100.1').findings, [])
        self.assertEqual([item[2] for item in kit.assess_toolchain('rustc 1.99.0 (fixture)', '1.100.1').findings], ['DRILL_TOOLCHAIN'])

    def test_job_list_has_one_deny_row_per_workspace_with_its_directory(self):
        rows = run_all.jobs(ROOT, None, ['--files', 'fixture.txt'])
        denied = [(name,directory) for name,command,directory in rows if command is None]
        self.assertEqual(denied, [(f'cargo-deny[{relative.as_posix()}]', directory) for relative,directory in workspaces(ROOT)])

    def test_kit_deny_policy_rejects_a_reachable_banned_crate(self):
        result=subprocess.run(['cargo','deny','--config',str(ROOT/'tools/drill-kit/deny.toml'),'--locked','--offline','check','bans'],cwd=ROOT/'tools/ci/tests/fixtures/drill-banned',capture_output=True,text=True,encoding='utf-8',errors='replace')
        self.assertEqual(result.returncode,2,result.stdout+result.stderr)
        self.assertIn('cpal',result.stdout+result.stderr)
        self.assertIn('banned',result.stdout+result.stderr)

    def test_kit_compiles_before_tests_under_its_own_build_limit(self):
        rows=kit.commands(ROOT)
        names=[row[0] for row in rows]
        build=rows[names.index('kit-build')]
        self.assertLess(names.index('kit-build'),names.index('tests'))
        self.assertIn('--no-run',build[1])
        self.assertEqual(build[3],smoke.BUILD_LIMIT)
        self.assertGreater(build[3],smoke.TEST_LIMIT)

    def test_each_test_step_has_an_identical_preceding_no_run_build(self):
        rows = kit.commands(ROOT)
        for index, (name, command, directory, limit) in enumerate(rows):
            if name not in ('tests', 'programs'):
                continue
            builds = [(args, cwd, cap) for _, args, cwd, cap in rows[:index]
                      if args[:2] == ['cargo', 'test'] and '--no-run' in args]
            self.assertTrue(any([arg for arg in args if arg != '--no-run'] == command
                                and cwd == directory and cap == smoke.BUILD_LIMIT
                                for args, cwd, cap in builds), name)
            self.assertEqual(limit, smoke.TEST_LIMIT)
        machine = next(row for row in rows if row[0] == 'machine-build')
        self.assertIn('--no-run', machine[1])
        self.assertIn('machine', machine[1])
        self.assertEqual(machine[3], smoke.BUILD_LIMIT)
