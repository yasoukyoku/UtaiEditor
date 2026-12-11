import contextlib
import io
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

CI = Path(__file__).resolve().parents[1]
ROOT = CI.parents[1]
FIXTURES = Path(__file__).resolve().parent / 'fixtures'
sys.path.insert(0, str(CI))


class CheckTest(unittest.TestCase):
    def assert_finding(self, report, code):
        with contextlib.redirect_stdout(io.StringIO()):
            status = report.finish()
        self.assertEqual(status, 1)
        self.assertIn(code, [item[2] for item in report.findings])

    def cli(self, script, *args, root=None, timeout=None):
        env = os.environ.copy()
        # Fixture builds go beside the configured target folder, never into the tree.
        base = os.environ.get('CARGO_TARGET_DIR')
        env['CARGO_TARGET_DIR'] = str(Path(base) / 'fixtures') if base else str(ROOT.parent / 'target-fixtures')
        return subprocess.run([sys.executable, '-I', '-B', str(CI / script), '--root', str(root or ROOT), *args],
                              cwd=ROOT, env=env, capture_output=True, text=True, encoding='utf-8', errors='replace',
                              timeout=timeout)

    def assert_cli_finding(self, result, code):
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn(code, result.stdout)

    def scratch(self):
        # Created under TMP or TEMP. Removed after the test unless
        # UTAI_KEEP_TEST_TMP=1 keeps it for inspection.
        path = Path(tempfile.mkdtemp(prefix='ci-control-'))
        if os.environ.get('UTAI_KEEP_TEST_TMP') != '1':
            # The extended form lets Windows remove literal device names such as con.
            target = Path(chr(92) * 2 + '?' + chr(92) + str(path)) if os.name == 'nt' else path
            self.addCleanup(shutil.rmtree, target, ignore_errors=True)
        return path
