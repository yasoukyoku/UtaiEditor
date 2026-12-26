import contextlib
import io
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time
import unittest
from unittest import mock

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

    def fixture_environment(self):
        """The environment for a build of a fixture, which goes beside the configured target folder, never into the tree."""
        base = os.environ.get('CARGO_TARGET_DIR')
        return {**os.environ, 'CARGO_TARGET_DIR': str(Path(base) / 'fixtures' if base else ROOT.parent / 'target-fixtures')}

    def cli(self, script, *args, root=None, timeout=None):
        return subprocess.run([sys.executable, '-I', '-B', str(CI / script), '--root', str(root or ROOT), *args],
                              cwd=ROOT, env=self.fixture_environment(), capture_output=True, text=True, encoding='utf-8',
                              errors='replace', timeout=timeout)

    def assert_cli_finding(self, result, code):
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn(code, result.stdout)

    def popen_until(self, path):
        """Lets subprocess.Popen return only when the program that it started has made this file or has ended. A limit of
        time then counts from there, however long a busy machine takes to start a program."""
        start = subprocess.Popen

        def started(*args, **options):
            process, until = start(*args, **options), time.monotonic() + 60
            while not path.exists() and process.poll() is None and time.monotonic() < until:
                time.sleep(0.01)
            return process
        return mock.patch.object(subprocess, 'Popen', started)

    def scratch(self):
        # Created under TMP or TEMP. Removed after the test unless
        # UTAI_KEEP_TEST_TMP=1 keeps it for inspection.
        path = Path(tempfile.mkdtemp(prefix='ci-control-'))
        if os.environ.get('UTAI_KEEP_TEST_TMP') != '1':
            # The extended form lets Windows remove literal device names such as con.
            target = Path(chr(92) * 2 + '?' + chr(92) + str(path)) if os.name == 'nt' else path
            self.addCleanup(shutil.rmtree, target, ignore_errors=True)
        return path
