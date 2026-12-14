import os
import subprocess
from support import CheckTest, FIXTURES, ROOT


class CrateGraphTests(CheckTest):
    def test_core_cpal(self):
        self.assert_cli_finding(self.cli('check_crate_graph.py', root=FIXTURES / 'graph-audio'), 'GRAPH_AUDIO')

    def test_core_ort(self):
        self.assert_cli_finding(self.cli('check_crate_graph.py', root=FIXTURES / 'graph-ml'), 'GRAPH_ML')

    def test_guardian(self):
        self.assert_cli_finding(self.cli('check_crate_graph.py', root=FIXTURES / 'graph-guardian'), 'GRAPH_GUARDIAN')

    def test_license_direction(self):
        self.assert_cli_finding(self.cli('check_crate_graph.py', root=FIXTURES / 'graph-license'), 'GRAPH_LICENSE')

    def test_cargo_deny_updater(self):
        result = subprocess.run(['cargo', 'deny', '--config', str(ROOT / 'deny.toml'), '--locked', '--offline',
                                 'check', 'bans', 'licenses', 'sources'], cwd=FIXTURES / 'graph-updater',
                                capture_output=True, text=True, encoding='utf-8', errors='replace')
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn('banned', result.stderr + result.stdout)
