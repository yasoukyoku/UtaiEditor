import os
import re
import subprocess
import sys
import unittest
import zipfile
from support import CheckTest, ROOT

DEV = ROOT / 'tools/dev'
sys.path.insert(0, str(DEV))
from electron_checks import refused_variables
from electron_package import unpack

# The drive of a path of no machine. It stands apart so that the privacy check does not take the text for a path.
DRIVE = 'X:'
# Puts its own process into the job of electron_checks.py and prints the limits of that job. The job's flags do not show
# in GetErrorMode of its processes, so they are read from the job itself.
IN_THE_JOB = '''
import ctypes, sys
sys.path.insert(0, sys.argv[1])
from electron_checks import end_children_with_this_process
end_children_with_this_process()
kernel = ctypes.WinDLL('kernel32', use_last_error=True)
# JOBOBJECT_EXTENDED_LIMIT_INFORMATION of the job that holds this process; LimitFlags follows two 64-bit times.
limits = (ctypes.c_byte * 144)()
if not kernel.QueryInformationJobObject(None, 9, limits, ctypes.sizeof(limits), None):
    raise ctypes.WinError(ctypes.get_last_error())
print(int.from_bytes(bytes(limits)[16:20], 'little'))
'''
KILL_ON_JOB_CLOSE, DIE_ON_UNHANDLED_EXCEPTION = 0x2000, 0x400


class UnpackTests(CheckTest):
    """electron_package.py unpacks Electron's archive only if no name in it leaves the folder."""

    def archive(self, *names):
        base = self.scratch()
        with zipfile.ZipFile(base / 'electron.zip', 'w') as file:
            for name in ('electron.exe', *names):
                file.writestr(zipfile.ZipInfo(name), name)
        return base

    def test_a_name_that_leaves_the_folder_stops_it_before_anything_is_written(self):
        for name in ('../x.dll', 'locales/../../x.dll', 'locales\\..\\..\\x.dll', '/x.dll', '\\x.dll', f'{DRIVE}/x.dll',
                     f'{DRIVE}x.dll', '//server/share/x.dll', '.. /x.dll', 'locales/.../x.dll'):
            with self.subTest(name=name):
                base = self.archive(name)
                with self.assertRaises(SystemExit) as raised:
                    unpack(base / 'electron.zip', base / 'out')
                self.assertIn('which leaves the folder', str(raised.exception))
                self.assertFalse((base / 'out').exists())

    def test_names_inside_the_folder_are_unpacked(self):
        names = ('locales/en-US.pak', 'resources/default_app.asar', 'x..y.dll', '.x')
        base = self.archive(*names)
        unpack(base / 'electron.zip', base / 'out')
        for name in ('electron.exe', *names):
            self.assertEqual((base / 'out' / name).read_text(encoding='utf-8'), name)


class VariablesTests(unittest.TestCase):
    def test_the_guardian_removes_every_variable_that_shell_b_refuses(self):
        # Shell B ends at once when it finds one of them, so under the guardian it must never find one.
        text = (ROOT / 'crates/utai-guardian/src/plan.rs').read_text(encoding='utf-8')
        removed = [re.search(rf'^pub const {name}: \[&str; \d+\] = \[(.*?)\];', text, re.MULTILINE | re.DOTALL)
                   for name in ('REMOVED_PREFIXES', 'REMOVED_NAMES')]
        self.assertTrue(all(removed), 'plan.rs has no REMOVED_PREFIXES or no REMOVED_NAMES')
        prefixes, names = (re.findall(r'"(\w+)"', found[1]) for found in removed)
        refused_prefixes, refused_names = refused_variables(ROOT / 'shell/electron')
        self.assertTrue(refused_prefixes and refused_names)
        for name in (*refused_prefixes, *refused_names):
            self.assertTrue(name in names or name.startswith(tuple(prefixes)), name)


@unittest.skipUnless(os.name == 'nt', 'a job object is a part of Windows')
class JobTests(CheckTest):
    """The job of electron_checks.py and electron_windows.py."""

    def test_everything_in_it_ends_with_the_script_and_a_crash_ends_without_a_box(self):
        result = subprocess.run([sys.executable, '-I', '-B', '-c', IN_THE_JOB, str(DEV)], capture_output=True,
                                text=True, encoding='utf-8', errors='replace', timeout=60)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        flags = int(result.stdout)
        self.assertEqual(flags & (KILL_ON_JOB_CLOSE | DIE_ON_UNHANDLED_EXCEPTION),
                         KILL_ON_JOB_CLOSE | DIE_ON_UNHANDLED_EXCEPTION, hex(flags))
