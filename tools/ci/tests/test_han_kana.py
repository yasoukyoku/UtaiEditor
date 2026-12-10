from support import CheckTest, FIXTURES
from check_han_kana import check


class HanKanaTests(CheckTest):
    def test_kana(self):
        self.assert_cli_finding(self.cli('check_han_kana.py', root=FIXTURES / 'kana'), 'HAN_KANA')

    def test_stale_allowance(self):
        self.assert_finding(check(FIXTURES / 'stale-allow'), 'HAN_ALLOW_STALE')
