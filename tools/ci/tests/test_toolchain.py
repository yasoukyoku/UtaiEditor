import os
from unittest.mock import patch
from support import CheckTest, ROOT
from check_toolchain import check


class ToolchainTests(CheckTest):
    def test_override(self):
        with patch.dict(os.environ, {'RUSTUP_TOOLCHAIN': '1.100.1'}):
            self.assert_finding(check(ROOT), 'TOOLCHAIN_OVERRIDE')
