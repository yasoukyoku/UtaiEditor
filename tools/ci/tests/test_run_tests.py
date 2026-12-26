import contextlib
import io
import os
from pathlib import Path
import re
import subprocess
from unittest import mock
from support import CI, CheckTest, FIXTURES
import run_tests
from run_tests import assess, parse_results
from _common import Report

# A Python test file with one test.
ONE_TEST = '''
import atexit, os, subprocess, sys, tempfile, time, unittest
from pathlib import Path

here = Path(__file__).parent

def wait_for(name):
    until = time.monotonic() + 60
    while not (here / name).exists():
        if time.monotonic() > until:
            raise TimeoutError(name)
        time.sleep(0.01)

class Tests(unittest.TestCase):
    def test_it(self):
'''


class TestRunnerTests(CheckTest):
    def assess(self, counts):
        with contextlib.redirect_stdout(io.StringIO()):
            return assess(counts, set())

    def test_real_zero_tests(self):
        result = subprocess.run(['cargo', 'test', '--locked', '--offline', '--workspace'], cwd=FIXTURES / 'zero-tests',
                                env=self.fixture_environment(), stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        self.assertEqual(result.returncode, 0, result.stdout)
        counts = parse_results(result.stdout, {'fixture-empty'})
        self.assertEqual(counts['fixture-empty'], 0, result.stdout)
        self.assert_finding(self.assess(counts), 'TEST_ZERO')

    def test_missing_results(self):
        self.assert_finding(self.assess({'fixture-empty': None}), 'TEST_NOT_RUN')

    def test_result_counts(self):
        text = ('Running unittests src/lib.rs (target/debug/deps/example-aabbcc.exe)\n'
                'test result: ok. 3 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0s\n'
                'Doc-tests example\ntest result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0s\n')
        self.assertEqual(parse_results(text, {'example'}), {'example': 5})

    def test_binary_target_alias(self):
        text = ('Running unittests src/main.rs (target/debug/deps/launcher-aabbcc.exe)\n'
                'test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0s\n')
        self.assertEqual(parse_results(text, {'package'}, {'launcher': 'package'}), {'package': 1})

    def test_integration_test_paths(self):
        for path in ('tests/conformance.rs', 'tests\\conformance.rs'):
            with self.subTest(path=path):
                text = (f'Running {path} (target/debug/deps/conformance-aabbcc.exe)\n'
                        'test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0s\n')
                self.assertEqual(parse_results(text, {'package'}, {'conformance': 'package'}), {'package': 7})


class PythonTestFilesTests(CheckTest):
    """The Python part of run_tests.py on trees with a few small test files."""

    def tree(self, **files):
        """A tree whose test files have these texts, or one test with these lines."""
        root = self.scratch()
        suite = root / run_tests.PYTHON_TESTS
        suite.mkdir(parents=True)
        for name, text in files.items():
            if isinstance(text, tuple):
                text = ONE_TEST + ''.join(f'        {line}\n' for line in text)
            (suite / f'test_{name}.py').write_text(text, encoding='utf-8')
        return root

    def run_python(self, root):
        """The exit code of run_tests.py --python, its findings as (path, code), and its output."""
        with mock.patch.dict(os.environ, {'UTAI_KEEP_TEST_TMP': ''}):
            result = self.cli('run_tests.py', '--python', root=root)
        found = re.findall(r'^(\S+?):\d+: ([A-Z_]+) ', result.stdout, re.MULTILINE)
        return result.returncode, found, result.stdout + result.stderr

    def run_here(self, root):
        """The Python part in this process: its report and its output."""
        report = Report('tests')
        with (mock.patch.dict(os.environ, {'UTAI_KEEP_TEST_TMP': ''}), contextlib.redirect_stdout(io.StringIO()) as shown):
            run_tests.python_tests(root, report)
        return report, shown.getvalue()

    def test_files_run_side_by_side_and_are_shown_one_after_the_other(self):
        # The first file ends only after the second, which starts only after the first.
        temporary = "print('temporary', tempfile.gettempdir(), os.environ['TEMP'], sep='|')"
        root = self.tree(first=("print('first begins')", temporary, "(here / 'first').touch()", "wait_for('second')",
                                "print('first ends')"),
                         second=("wait_for('first')", "print('second begins')", temporary, "print('second ends')",
                                 "(here / 'second').touch()"))
        status, found, shown = self.run_python(root)
        self.assertEqual((status, found), (0, []), shown)
        self.assertEqual(re.findall(r'^== (\S+): 1 tests; 0 failures; 0 errors; 0 skipped; ', shown, re.MULTILINE),
                         ['test_first.py', 'test_second.py'], shown)
        self.assertEqual(re.findall(r'\b(?:first|second) (?:begins|ends)$', shown, re.MULTILINE),
                         ['first begins', 'first ends', 'second begins', 'second ends'], shown)
        self.assertIn('Python: 2 tests; 0 failures; 0 errors; 0 skipped\n', shown)
        folders = [line.split('|')[1:] for line in shown.splitlines() if 'temporary|' in line]
        self.assertEqual([len(set(folder)) for folder in folders], [1, 1], shown)
        self.assertNotEqual(*folders)
        self.assertFalse(any(Path(folder[0]).exists() for folder in folders), shown)

    def test_every_file_that_did_not_pass_is_a_finding_with_its_name_and_its_output(self):
        root = self.tree(crashes=("print('shown before the crash')", 'os._exit(3)'), ends_early=('os._exit(0)',),
                         fails=("self.fail('the reason')",), has_none='', has_no_module='import module_of_no_file\n',
                         passes=('pass',), passes_and_crashes=('atexit.register(os._exit, 5)',),
                         skips=("self.skipTest('no need')",))
        status, found, shown = self.run_python(root)
        self.assertEqual(status, 1, shown)
        self.assertEqual(found, [(f'{run_tests.PYTHON_TESTS}/test_{name}.py', code) for name, code in (
            ('crashes', 'TEST_PYTHON_CRASH'), ('ends_early', 'TEST_PYTHON_CRASH'), ('fails', 'TEST_PYTHON'),
            ('has_no_module', 'TEST_PYTHON'), ('has_none', 'TEST_PYTHON_ZERO'),
            ('passes_and_crashes', 'TEST_PYTHON_CRASH'))], shown)
        for text in ('shown before the crash', 'exit code 0x3 before', 'AssertionError: the reason', "'module_of_no_file'",
                     'exit code 0x5\n', '== test_skips.py: 1 tests; 0 failures; 0 errors; 1 skipped; ',
                     'Python: 5 tests; 1 failures; 1 errors; 1 skipped\n'):
            self.assertIn(text, shown)

    def test_a_file_that_cannot_be_started_is_named_and_the_others_are_shown(self):
        start = subprocess.Popen

        def refuse(args, **options):
            if args[-2].endswith('test_is_refused.py'):
                raise OSError(12, 'no memory left')
            return start(args, **options)
        with mock.patch.object(subprocess, 'Popen', refuse):
            report, shown = self.run_here(self.tree(fails=("self.fail('the reason')",), is_refused=('pass',), passes=('pass',)))
        self.assertEqual(report.errors, [f'cannot run {run_tests.PYTHON_TESTS}/test_is_refused.py: no memory left'], shown)
        self.assertEqual([(path, code) for path, _, code, _ in report.findings],
                         [(f'{run_tests.PYTHON_TESTS}/test_fails.py', 'TEST_PYTHON')], shown)
        self.assertIn('AssertionError: the reason', shown)
        self.assertIn('Python: 2 tests; 1 failures; ', shown)

    def test_output_is_shown_whatever_a_file_writes(self):
        report, shown = self.run_here(self.tree(writes=(
            "for stream in (sys.stdout, sys.stderr): print('\\u266a', file=stream)", "os.write(1, b'\\xff\\n')")))
        self.assertEqual(report.findings, [], shown)
        self.assertIn('\u266a\n\u266a\n\ufffd\n', shown)

    def test_a_file_loads_nothing_from_the_tree_of_the_runner(self):
        # With --root, a test would otherwise judge the scripts of another tree than its own.
        report, shown = self.run_here(self.tree(looks=(
            "loaded = [str(getattr(module, '__file__', '')) for name, module in sys.modules.items() if name != '__main__']",
            f'self.assertEqual([path for path in sys.path + loaded if path.startswith({str(CI.parent)!r})], [])')))
        self.assertEqual(report.findings, [], shown)

    def test_a_run_without_an_executed_test_is_not_a_pass(self):
        skipped_class = ONE_TEST + ("        pass\n\n    @classmethod\n    def setUpClass(cls):\n"
                                    "        raise unittest.SkipTest('no need')\n")
        for files in ({}, {'skips': ("self.skipTest('no need')",)}, {'skips_its_class': skipped_class}):
            with self.subTest(files=[*files]):
                status, found, shown = self.run_python(self.tree(**files))
                self.assertEqual((status, found), (1, [(run_tests.PYTHON_TESTS, 'TEST_PYTHON_ZERO')]), shown)
        status, _, shown = self.run_python(self.scratch())
        self.assertEqual(status, 2, shown)
        self.assertIn('NOT_RUN Python test folder is missing', shown)

    def test_a_file_over_its_limit_is_ended_with_its_programs_and_named(self):
        # The program holds the output open, so the run would wait until it is over if only the file were ended.
        # Its working folder is not in the tree, which could otherwise not be removed until the program is wholly gone.
        child = ("import sys, time; open(sys.argv[1] + '/started', 'w').close(); time.sleep(60); "
                 "open(sys.argv[1] + '/over', 'w').close()")
        root = self.tree(hangs=("print('shown before the end')",
                                f'subprocess.run([sys.executable, "-c", {child!r}, str(here)], cwd=sys.prefix)'))
        suite, temporary = root / run_tests.PYTHON_TESTS, self.scratch()
        with (mock.patch.object(run_tests, 'FILE_LIMIT', 1), mock.patch.object(run_tests.tempfile, 'tempdir', str(temporary)),
              self.popen_until(suite / 'started')):
            report, shown = self.run_here(root)
        self.assertFalse((suite / 'over').exists())
        self.assertEqual(list(temporary.iterdir()), [])
        self.assertEqual([(path, code) for path, _, code, _ in report.findings],
                         [(f'{run_tests.PYTHON_TESTS}/test_hangs.py', 'TEST_PYTHON_LIMIT'),
                          (run_tests.PYTHON_TESTS, 'TEST_PYTHON_ZERO')], shown)
        self.assertIn('shown before the end', shown)
