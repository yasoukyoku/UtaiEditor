import contextlib
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / 'tools/ci'))
import run_storage_volumes as volumes
from _common import CouldNotRun, Report

GREEN = 'running 1 test\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 9 filtered out; finished in 0.1s\n'
NONE = GREEN.replace('1 passed', '0 passed')
RED = GREEN.replace('ok. 1 passed; 0 failed', 'FAILED. 1 passed; 1 failed')


class StorageVolumeTests(unittest.TestCase):
    def check(self, outcomes):
        """Runs one volume with made-up outcomes; gives the report, the steps and the files that are left."""
        report, steps = Report('volumes'), []

        def execute(name, command, limit, environment):
            steps.append(name)
            if name == 'exfat-attach':
                image = Path(command[2]).read_text(encoding='ascii').split('"')[1]
                Path(image).write_bytes(b'disk')
            return outcomes.get(name, (0, GREEN))
        with tempfile.TemporaryDirectory() as temporary, mock.patch.object(volumes.Path, 'mkdir'):
            volumes.check_volume(report, execute, ['tests.exe'], Path(temporary), 'exfat', 'V')
            left = sorted(path.suffix for path in Path(temporary).iterdir())
        return report, [step.removeprefix('exfat-') for step in steps], left

    def test_all_tests_then_the_special_ones_and_no_disk_is_left(self):
        report, steps, left = self.check({})
        self.assertEqual((report.findings, report.errors), ([], []))
        self.assertEqual(steps, ['attach', 'all', *(test.split('::')[-1] for test in volumes.SPECIAL), 'detach'])
        self.assertEqual(left, ['.txt', '.txt'])

    def test_a_failed_or_missing_test_is_a_finding_and_the_disk_goes(self):
        for outcome in [(101, RED), (0, NONE), (0, 'no result')]:
            report, steps, left = self.check({'exfat-all': outcome})
            self.assertEqual([finding[2] for finding in report.findings], ['STORAGE_VOLUME'])
            self.assertEqual((len(steps), steps[-1], left), (3 + len(volumes.SPECIAL), 'detach', ['.txt', '.txt']))

    def test_no_volume_means_not_run_and_the_disk_goes(self):
        report, steps, left = self.check({'exfat-attach': (1, '')})
        self.assertEqual((len(report.findings), len(report.errors)), (0, 1))
        self.assertEqual((steps, left), (['attach', 'detach'], ['.txt', '.txt']))

    def test_the_ignored_tests_exist(self):
        source = (ROOT / 'crates/utai-storage/src/tests.rs').read_text(encoding='utf-8')
        for test in volumes.SPECIAL:
            self.assertRegex(source, r'#\[ignore = "[^"]+"\]\nfn ' + test.removeprefix('tests::') + r'\(')
        self.assertEqual(source.count('#[ignore'), len(volumes.SPECIAL))

    def test_a_letter_in_use_is_not_taken(self):
        for used, free in [('CVU', 'T'), ('ABCDEFGHIJKLMNOPQRSTUVWXYZ', None)]:
            self.assertEqual(volumes.free_letter([letter + ':\\' for letter in used]), free)

    @unittest.skipUnless(sys.platform == 'win32', 'asks Windows for the rights')
    def test_without_rights_it_says_so_and_touches_nothing(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = Path(temporary) / 'work'
            with mock.patch.object(volumes.ctypes.windll, 'shell32') as shell, \
                    mock.patch.object(sys, 'argv', ['run_storage_volumes.py', '--work', str(work)]), \
                    contextlib.redirect_stdout(io.StringIO()), self.assertRaisesRegex(CouldNotRun, 'administrator'):
                shell.IsUserAnAdmin.return_value = 0
                volumes.main(None)
            self.assertFalse(work.exists())


if __name__ == '__main__':
    unittest.main()
