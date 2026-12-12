import contextlib
import io
import os
import subprocess
from support import CheckTest, FIXTURES, ROOT
from run_tests import assess, parse_results


class TestRunnerTests(CheckTest):
    def test_real_zero_tests(self):
        env = os.environ.copy()
        env['CARGO_TARGET_DIR'] = str(ROOT.parent / 'target-fixtures')
        result = subprocess.run(['cargo', 'test', '--locked', '--offline', '--workspace'], cwd=FIXTURES / 'zero-tests',
                                env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
        self.assertEqual(result.returncode, 0, result.stdout)
        counts = parse_results(result.stdout, {'fixture-empty'})
        self.assertEqual(counts['fixture-empty'], 0, result.stdout)
        self.assert_finding(assess(counts, set()), 'TEST_ZERO')

    def test_missing_results(self):
        self.assert_finding(assess({'fixture-empty': None}, set()), 'TEST_NOT_RUN')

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
