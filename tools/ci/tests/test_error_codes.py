from support import CheckTest, FIXTURES
from gen_error_codes import generate
from _common import ROOT


class ErrorCodeTests(CheckTest):
    def test_generated_copy(self):
        self.assertEqual(self.cli('gen_error_codes.py', '--check').returncode, 0)

    def test_stale_generated_copy(self):
        self.assert_cli_finding(self.cli('gen_error_codes.py', '--check', root=FIXTURES / 'missing-error-text'), 'ERROR_CODES_STALE')

    def test_contains_shared_codes(self):
        self.assertIn('PROTOCOL_VERSION_MISMATCH', generate(ROOT))
        self.assertIn('STORAGE_CANNOT_READ', generate(ROOT))
