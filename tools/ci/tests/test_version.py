import json
from support import CheckTest, FIXTURES


class VersionTests(CheckTest):
    def test_copy(self):
        self.assert_cli_finding(self.cli('check_version.py', root=FIXTURES / 'version-copy'), 'VERSION_COPY')

    def test_inheritance(self):
        self.assert_cli_finding(self.cli('check_version.py', root=FIXTURES / 'own-version'), 'VERSION_INHERIT')

    def test_write(self):
        root = self.scratch()
        (root / 'ui').mkdir()
        (root / 'Cargo.toml').write_text('[workspace]\nmembers=[]\n[workspace.package]\nversion="1.2.3"\n')
        (root / 'ui/package.json').write_text('{"name":"fixture","version":"0.0.0"}')
        result = self.cli('check_version.py', '--write', root=root)
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual((root / 'ui/package.json').read_text(), '{\n  "name": "fixture",\n  "version": "1.2.3"\n}\n')
