from support import CheckTest, ROOT


class NoticeTests(CheckTest):
    def test_output_inside_repository(self):
        self.assert_cli_finding(self.cli('gen_notices.py', '--out', str(ROOT / 'build')), 'NOTICES_LOCATION')
