import os
import subprocess
import shutil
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

    def test_transitive_harness_dependency_is_rejected_for_copyleft_members(self):
        result = self.cli('check_crate_graph.py', root=FIXTURES / 'graph-harness')
        self.assert_cli_finding(result, 'GRAPH_HARNESS')
        self.assertIn('fixture-app reaches the test-only harness', result.stdout)

    def test_only_a_development_harness_dependency_passes(self):
        result = self.cli('check_crate_graph.py', root=FIXTURES / 'graph-harness-dev')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_a_transitive_build_dependency_on_the_harness_is_rejected(self):
        root = self.scratch() / 'graph'
        shutil.copytree(FIXTURES / 'graph-harness', root)
        manifest = root / 'fixture-middle' / 'Cargo.toml'
        manifest.write_text(manifest.read_text(encoding='utf-8').replace('[dependencies]', '[build-dependencies]'), encoding='utf-8', newline='\n')
        self.assert_cli_finding(self.cli('check_crate_graph.py', root=root), 'GRAPH_HARNESS')

    def test_resolved_default_diagnostic_features_are_rejected(self):
        result = self.cli('check_crate_graph.py', root=FIXTURES / 'graph-default-diagnostics')
        self.assert_cli_finding(result, 'GRAPH_DEFAULT_DIAGNOSTICS')
        self.assertIn('diag, leak-samples, unmuted-control', result.stdout)

    def test_a_diagnostic_feature_enabled_only_by_a_development_dependency_is_rejected(self):
        root = self.scratch() / 'graph'
        shutil.copytree(FIXTURES / 'graph-harness-dev', root)
        harness = root / 'utai-harness' / 'Cargo.toml'
        harness.write_text(harness.read_text(encoding='utf-8') + '[features]\ndiag = []\n', encoding='utf-8', newline='\n')
        app = root / 'fixture-app' / 'Cargo.toml'
        app.write_text(app.read_text(encoding='utf-8').replace('path = "../utai-harness"', 'path = "../utai-harness", features = ["diag"]'),
                       encoding='utf-8', newline='\n')
        result = self.cli('check_crate_graph.py', root=root)
        self.assert_cli_finding(result, 'GRAPH_DEFAULT_DIAGNOSTICS')
        self.assertIn('utai-harness has diagnostic features enabled by default or through a dependency: diag', result.stdout)

    def test_cargo_deny_updater(self):
        result = subprocess.run(['cargo', 'deny', '--config', str(ROOT / 'deny.toml'), '--locked', '--offline',
                                 'check', 'bans', 'licenses', 'sources'], cwd=FIXTURES / 'graph-updater',
                                capture_output=True, text=True, encoding='utf-8', errors='replace')
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn('banned', result.stderr + result.stdout)
