import contextlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from unittest import mock

from support import CheckTest
from _common import run
import electron_stand_in
import run_shell_electron

# A script of tools/dev in the tree under check, which hands over to the stand-in under its own name.
DEV_SCRIPT = '''
import runpy, sys
sys.argv[1:1] = [{answers!r}, {name!r}]
runpy.run_path({stand_in!r}, run_name='__main__')
'''

INSTALL, ESLINT, CONTROLS = 'npm ci', 'eslint.js', 'check-lint-controls.js'
TYPES, TESTS, TEST_CONTROL = 'npm run typecheck', 'npm test', 'not-passed.ts'
PIPES, BUILD, ASSEMBLY, CHECKS = 'npm run test:pipes', 'vite.js build', 'electron_package.py', 'electron_checks.py'
EVERY_STEP = [INSTALL, ESLINT, CONTROLS, TYPES, TESTS, TEST_CONTROL, PIPES, BUILD, ASSEMBLY, CHECKS]
MODULE = 'utai_pipe_node.dll'
PROGRAMS = ('stand-in-core.exe', 'UtaiEditor.exe', 'utai-core.exe', MODULE)
ARCHIVE = 'electron-v1.2.3-win32-x64.zip'


def summary(tests, **counts):
    """The end of what node --test prints."""
    kinds = {'tests': tests, 'suites': 0, 'pass': 0, 'fail': 0, 'cancelled': 0, 'skipped': 0, 'todo': 0, **counts}
    return ''.join(f'i {kind} {count}\n' for kind, count in kinds.items())


# What node --test shows for a file without a test.
FILE_LINE = 'v tests/a.test.ts (1.2ms)\n'


class Answered:
    """What the runner uses of subprocess.Popen, for a program that has already answered."""

    def __init__(self, args, status, output):
        self.args, self.returncode, self.output = args, status, output

    def __enter__(self):
        return self

    def __exit__(self, *_):
        pass

    def communicate(self, input=None, timeout=None):
        return self.output, ''

    def poll(self):
        return self.returncode


class ShellElectronTests(CheckTest):
    """run_shell_electron.py with stand-ins for node, npm and the scripts of tools/dev on a small tree. Starting all of
    them takes seconds, so most cases run the runner in this process, where the stand-in answers as a function."""

    def setUp(self):
        self.root, self.work, self.bin = self.scratch(), self.scratch(), self.scratch()
        self.programs, inputs = self.scratch(), self.scratch()
        for name, text in {'.node-version': '1.2.3\n', 'shell/electron/package-lock.json': '{}',
                           'shell/electron/src/plain/a.ts': '', 'ui/lint/rules.js': '', 'ui/package.json': '',
                           'protocol/vectors/frame.bin': '', 'shell/tauri/build.rs': '',
                           'shell/tauri/icons/icon.ico': '', 'docs/a.md': ''}.items():
            (self.root / name).parent.mkdir(parents=True, exist_ok=True)
            (self.root / name).write_text(text, encoding='utf-8')
        script = electron_stand_in.__file__
        for name in ('node', 'npm'):
            command = f'"{sys.executable}" -I -B "{script}" "{self.bin}" {name}'
            if os.name == 'nt':
                (self.bin / f'{name}.cmd').write_text(f'@{command} %*\n', encoding='utf-8')
            else:
                (self.bin / name).write_text(f'#!/bin/sh\nexec {command} "$@"\n', encoding='utf-8')
                (self.bin / name).chmod(0o755)
        (self.root / 'tools/dev').mkdir(parents=True)
        for name in (ASSEMBLY, CHECKS):
            (self.root / 'tools/dev' / name).write_text(
                DEV_SCRIPT.format(answers=str(self.bin), name=name, stand_in=script), encoding='utf-8')
        for name in PROGRAMS:
            (self.programs / name).write_bytes(b'')
        self.archive = inputs / ARCHIVE
        self.archive.write_bytes(b'')
        self.checked = {'eslint.config.js': [], 'src/plain/a.ts': []}
        self.answers = {
            'node --version': (0, 'v1.2.3'),
            CONTROLS: (0, 'lint controls: 21 cases, 0 failed'),
            TYPES: (0, 'Lines of TypeScript:     1199'),
            TEST_CONTROL: (1, FILE_LINE + summary(5, suites=1, fail=1, cancelled=1, skipped=1, todo=1)),
            TESTS: (0, summary(5, **{'pass': 5})),
            PIPES: (0, summary(6, **{'pass': 6})),
            BUILD: (0, 'dist/main.cjs  1.00 kB\nbuilt in 120ms.'),
            ASSEMBLY: (0, 'packed: utai-ui.exe 0.0.0 with 2 scripts and 9 fuses'),
            CHECKS: (0, 'ok: variable TZ\nelectron checks: 20 cases, 0 failed'),
        }

    def check(self, *options, start=False):
        """Run the check; returns its exit code, its findings as (path, line, code) and the commands it started. Only with
        start are the runner and what it starts programs."""
        (self.bin / 'answers.json').write_text(json.dumps(self.answers), encoding='utf-8')
        (self.bin / 'eslint.json').write_text(json.dumps(self.checked), encoding='utf-8')
        (self.bin / 'calls.txt').write_text('', encoding='utf-8')
        options = options or ('--programs', str(self.programs), '--electron', str(self.archive))
        options = ('--work', str(self.work), *options)
        # Only the runner may set the variable of the programs.
        env = {name: value for name, value in os.environ.items() if name.upper() != 'UTAI_TEST_PROGRAMS'}
        env['PATH'] = str(self.bin) + os.pathsep + os.environ['PATH']
        with mock.patch.dict(os.environ, env, clear=True):
            if start:
                result = self.cli('run_shell_electron.py', *options, root=self.root)
            else:
                result = self.run_here('run_shell_electron.py', '--root', str(self.root), *options)
        self.shown = result.stdout + result.stderr
        found = re.findall(r'^(\S+?):(\d+): ([A-Z_]+) ', result.stdout, re.MULTILINE)
        calls = (self.bin / 'calls.txt').read_text(encoding='utf-8').splitlines()
        return result.returncode, found, calls[1:]

    def run_here(self, *command):
        """The same as cli(), with the runner in this process."""
        printed = io.TextIOWrapper(io.BytesIO(), encoding='utf-8')
        with (mock.patch.object(sys, 'argv', command), mock.patch.object(subprocess, 'Popen', self.answer),
              contextlib.redirect_stdout(printed)):
            status = run(run_shell_electron.main)
        printed.seek(0)
        return subprocess.CompletedProcess(command, status, printed.read(), '')

    def answer(self, args, cwd=None, env=None, **_):
        """Takes the place of subprocess.Popen, for the programs of this test and for git, which finds no repository."""
        program = Path(args[0])
        if program.parent == self.bin and program.stem in ('node', 'npm'):
            command = [program.stem, *args[1:]]
        elif args[0] == sys.executable:
            script = next(index for index, argument in enumerate(args) if argument.endswith('.py'))
            self.assertEqual(Path(args[script]).parent, self.root.resolve() / 'tools/dev')
            command = [Path(args[script]).name, *args[script + 1:]]
        else:
            self.assertEqual(args[0], 'git')
            return Answered(args, 128, '')
        directory = Path.cwd() if cwd is None else Path(cwd)
        return Answered(args, *electron_stand_in.stand_in(self.bin, command, directory, os.environ if env is None else env))

    def check_started(self):
        """A check that starts real programs. The same check in this process has to find, show and start the same, because
        the other cases rely on that."""
        seen = []
        for self.work, start in ((self.scratch(), False), (self.work, True)):
            status, found, calls = self.check(start=start)
            seen.append([text.replace(str(self.work.resolve()), 'WORK') for text in (str(status), self.shown, *calls)])
        self.assertEqual(*seen)
        return status, found, calls

    def assert_order(self, calls, expected):
        self.assertEqual(len(calls), len(expected), self.shown)
        for call, name in zip(calls, expected):
            self.assertIn(name, call, self.shown)

    def test_a_clean_run_passes_and_goes_through_every_step(self):
        status, found, calls = self.check_started()
        self.assertEqual((status, found), (0, []), self.shown)
        self.assert_order(calls, EVERY_STEP)
        self.assertIn('--ignore-scripts', calls[0])
        self.assertTrue(calls[1].endswith(' .'), self.shown)
        self.assertIn('no-test.ts', calls[5])
        self.assertIn('ESLint checked 2 files, 1 of them in src', self.shown)
        copied = {p.relative_to(self.work / 'tree').as_posix() for p in (self.work / 'tree').rglob('*') if p.is_file()}
        self.assertEqual(copied, {'shell/electron/package-lock.json', 'shell/electron/src/plain/a.ts', 'ui/lint/rules.js',
                                  'ui/package.json', 'protocol/vectors/frame.bin'})

    def test_the_steps_with_programs_get_them_and_write_into_the_work_folder(self):
        status, _, calls = self.check()
        self.assertEqual(status, 0, self.shown)
        # Only the pipe tests get the folder of the programs, as a variable.
        self.assertEqual([call for call in calls if ' | programs ' in call],
                         [f'npm run test:pipes | programs {self.programs.resolve()}'], self.shown)
        build, assembled, checks = (str(self.work.resolve() / name) for name in ('build', 'assembled', 'checks'))
        package = str(self.work.resolve() / 'tree' / 'shell' / 'electron')
        # The assembly and the refused starts get the module from the folder of the programs.
        archive = ['--electron', str(self.archive.resolve()), '--package', package, '--build', build,
                   '--module', str(self.programs.resolve() / MODULE)]
        self.assertTrue(calls[7].endswith(' '.join(['build', '--outDir', build, '--emptyOutDir'])), self.shown)
        self.assertEqual(calls[8], ' '.join([ASSEMBLY, *archive, '--out', assembled]), self.shown)
        self.assertEqual(calls[9], ' '.join([CHECKS, *archive, '--work', checks]), self.shown)
        self.assertIn('build: main.cjs', self.shown)

    def test_a_missing_program_or_archive_ends_the_run_with_2_before_anything_runs(self):
        for name in PROGRAMS:
            with self.subTest(name):
                (self.programs / name).unlink()
                status, found, calls = self.check()
                self.assertEqual((status, found, calls), (2, [('run_shell_electron', '0', 'NOT_RUN')], []), self.shown)
                self.assertIn(f'lacks {name}', self.shown)
                (self.programs / name).write_bytes(b'')
        self.archive.unlink()
        status, found, calls = self.check_started()
        self.assertEqual((status, found, calls), (2, [('run_shell_electron', '0', 'NOT_RUN')], []), self.shown)
        self.assertIn(ARCHIVE, self.shown)
        self.assertFalse((self.work / 'tree').exists())
        # Without the options at all.
        for options in (('--programs', str(self.programs)), ('--electron', str(self.archive))):
            with self.subTest(options[0]):
                self.assertEqual(self.check(*options, start=True)[0], 2, self.shown)

    def test_a_deleted_source_is_gone_in_the_next_run(self):
        self.check()
        (self.root / 'ui/lint/rules.js').unlink()
        self.assertEqual(self.check()[0], 0, self.shown)
        self.assertFalse((self.work / 'tree/ui/lint/rules.js').exists())
        self.assertTrue((self.work / 'tree/ui/package.json').exists())

    def test_a_folder_of_something_else_is_not_cleared(self):
        (self.work / 'tree').mkdir()
        (self.work / 'tree/kept.txt').write_text('mine', encoding='utf-8')
        status, found, calls = self.check()
        self.assertEqual((status, found, calls), (2, [('run_shell_electron', '0', 'NOT_RUN')], []), self.shown)
        self.assertEqual((self.work / 'tree/kept.txt').read_text(encoding='utf-8'), 'mine')

    def test_every_step_runs_after_a_failure(self):
        self.checked = {}
        self.answers.update({CONTROLS: (1, ''), TYPES: (2, ''), TESTS: (1, ''), TEST_CONTROL: (1, ''), PIPES: (1, ''),
                             ASSEMBLY: (1, ''), CHECKS: (1, '')})
        status, found, calls = self.check_started()
        self.assertEqual(status, 1, self.shown)
        self.assert_order(calls, EVERY_STEP)
        self.assertEqual([code for _, _, code in found], [
            'SHELL_ELECTRON_ESLINT', 'SHELL_ELECTRON_LINT_CONTROLS', 'SHELL_ELECTRON_TYPECHECK', 'SHELL_ELECTRON_TESTS',
            'SHELL_ELECTRON_TEST_CONTROL', 'SHELL_ELECTRON_PIPE_TESTS', 'SHELL_ELECTRON_ASSEMBLY',
            'SHELL_ELECTRON_REFUSED_STARTS'], self.shown)

    def test_without_a_build_the_assembly_and_the_starts_are_not_run(self):
        # The build of the run before must not count.
        self.assertEqual(self.check()[0], 0, self.shown)
        self.answers[BUILD] = (1, '')
        status, found, calls = self.check()
        self.assertEqual(status, 1, self.shown)
        # The packages of the run before are kept.
        self.assert_order(calls, EVERY_STEP[1:-2])
        self.assertEqual([code for _, _, code in found], [
            'SHELL_ELECTRON_BUILD', 'SHELL_ELECTRON_ASSEMBLY', 'SHELL_ELECTRON_REFUSED_STARTS'], self.shown)
        self.assertIn('assembly not run: the build produced no output folder', self.shown)

    def test_a_failed_install_ends_the_run(self):
        self.answers[INSTALL] = (1, '')
        status, found, calls = self.check_started()
        self.assertEqual((status, found),
                         (1, [('shell/electron/package-lock.json', '1', 'SHELL_ELECTRON_INSTALL')]), self.shown)
        self.assert_order(calls, [INSTALL])

    def test_another_version_of_node_ends_the_run(self):
        self.answers['node --version'] = (0, 'v1.2.4')
        status, found, calls = self.check_started()
        self.assertEqual((status, found), (1, [('.node-version', '1', 'SHELL_ELECTRON_NODE_VERSION')]), self.shown)
        self.assertEqual(calls, [])

    def test_packages_are_installed_again_only_for_another_lock(self):
        self.assertIn(INSTALL, self.check()[2][0])
        self.assertIn(ESLINT, self.check()[2][0])
        (self.root / 'shell/electron/package-lock.json').write_text('{"lockfileVersion": 3}', encoding='utf-8')
        self.assertIn(INSTALL, self.check()[2][0])

    def test_a_step_that_exits_0_must_show_what_it_checked(self):
        for name, shown, code in (
                (CONTROLS, 'lint controls: 0 cases, 0 failed', 'SHELL_ELECTRON_LINT_CONTROLS'),
                (TYPES, 'Lines of TypeScript:     0', 'SHELL_ELECTRON_TYPECHECK'),
                (TESTS, summary(0), 'SHELL_ELECTRON_TESTS'),
                (PIPES, summary(0), 'SHELL_ELECTRON_PIPE_TESTS'),
                (BUILD, 'nothing to do', 'SHELL_ELECTRON_BUILD'),
                (ASSEMBLY, 'packed: utai-ui.exe 0.0.0 with 0 scripts and 9 fuses', 'SHELL_ELECTRON_ASSEMBLY'),
                (CHECKS, 'electron checks: 0 cases, 0 failed', 'SHELL_ELECTRON_REFUSED_STARTS')):
            with self.subTest(name), mock.patch.dict(self.answers, {name: (0, shown)}):
                status, found, _ = self.check()
                self.assertEqual((status, found), (1, [('shell/electron', '1', code)]), self.shown)

    def test_refused_starts_that_failed_are_a_finding_whatever_the_exit_code(self):
        self.answers[CHECKS] = (0, 'FAILED: variable TZ\nelectron checks: 20 cases, 1 failed')
        status, found, _ = self.check()
        self.assertEqual((status, found), (1, [('shell/electron', '1', 'SHELL_ELECTRON_REFUSED_STARTS')]), self.shown)

    def test_eslint_must_have_looked_at_the_sources(self):
        self.assertEqual(self.check()[0], 0, self.shown)
        # First it writes no result, as when it crashes; the result of the clean run must not count.
        for self.checked in ({}, {'eslint.config.js': []}):
            status, found, _ = self.check()
            self.assertEqual((status, found), (1, [('shell/electron', '1', 'SHELL_ELECTRON_ESLINT')]), self.shown)

    def test_a_message_of_eslint_is_a_finding_at_its_line(self):
        # A warning too: ESLint exits 0 with it.
        self.checked['src/plain/a.ts'] = [
            {'ruleId': 'no-undef', 'line': 7, 'severity': 1, 'message': 'x is not defined.'}]
        status, found, _ = self.check()
        self.assertEqual((status, found),
                         (1, [('shell/electron/src/plain/a.ts', '7', 'SHELL_ELECTRON_ESLINT')]), self.shown)
        self.assertIn('no-undef: x is not defined.', self.shown)

    def test_a_unit_or_pipe_test_that_did_not_pass_is_a_finding_whatever_the_exit_code(self):
        for step, code in ((TESTS, 'SHELL_ELECTRON_TESTS'), (PIPES, 'SHELL_ELECTRON_PIPE_TESTS')):
            for kind in ('cancelled', 'skipped', 'todo', 'suites'):
                with self.subTest(step=step, kind=kind), mock.patch.dict(self.answers, {step: (0, summary(5, **{kind: 1}))}):
                    status, found, _ = self.check()
                    self.assertEqual((status, found), (1, [('shell/electron', '1', code)]), self.shown)
                    self.assertIn(f'{kind}: 1', self.shown)
            with mock.patch.dict(self.answers, {step: (0, summary(5, fail=1))}):
                self.assertEqual({code for _, _, code in self.check()[1]}, {code}, self.shown)
            # The names of tests that passed may speak of files.
            for lines, status in ((FILE_LINE, 1), ('v a.test.ts is read (1.2ms)\nv reads a.test.ts (1.2ms)\n', 0)):
                with mock.patch.dict(self.answers, {step: (0, lines + summary(5))}):
                    self.assertEqual(self.check()[0], status, self.shown)
                    self.assertEqual('files: 1' in self.shown, bool(status), self.shown)

    def test_the_control_must_show_every_kind_of_test_that_did_not_pass(self):
        every = {'fail': 1, 'cancelled': 1, 'skipped': 1, 'todo': 1, 'suites': 1}
        for kind in (*every, 'files'):
            shown = ('' if kind == 'files' else FILE_LINE) + summary(5, **{**every, kind: 0})
            with self.subTest(kind), mock.patch.dict(self.answers, {TEST_CONTROL: (1, shown)}):
                status, found, _ = self.check()
                self.assertEqual((status, [code for _, _, code in found]), (1, ['SHELL_ELECTRON_TEST_CONTROL']),
                                 self.shown)
                self.assertIn(f'kinds of tests: {kind}\n', self.shown)
