from support import CheckTest
from build_id import build_id
from _common import ROOT


class BuildIdTests(CheckTest):
    def test_hash_label(self):
        self.assert_cli_finding(self.cli('build_id.py', '--label', 'a1b2c3d'), 'BUILD_LABEL')

    def test_public_label(self):
        self.assertEqual(build_id(ROOT, 'local.1'), '0.0.0+local.1')
