import json
import re

from support import CheckTest, FIXTURES
from gen_error_codes import codes, generate
from _common import ROOT, read


class ErrorCodeTests(CheckTest):
    def test_generated_copy(self):
        self.assertEqual(self.cli('gen_error_codes.py', '--check').returncode, 0)

    def test_stale_generated_copy(self):
        self.assert_cli_finding(self.cli('gen_error_codes.py', '--check', root=FIXTURES / 'missing-error-text'), 'ERROR_CODES_STALE')

    def test_contains_shared_codes(self):
        self.assertIn('PROTOCOL_VERSION_MISMATCH', generate(ROOT))
        self.assertIn('STORAGE_CANNOT_READ', generate(ROOT))

    def test_the_hold_reasons_of_the_clock_record_are_error_codes(self):
        layout = json.loads(read(ROOT / 'protocol/schema/protocol.json'))['layouts'][0]
        reasons = {re.sub('([A-Z])', r'_\1', name).upper() for name in layout['holdReasons']} - {'NONE'}
        self.assertIn('AUDIO_CORE_AWAY', reasons)
        self.assertLessEqual(reasons, {code for code, _, _ in codes(ROOT)})
