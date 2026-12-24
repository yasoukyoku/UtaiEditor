import contextlib
import io
import os
import re
import subprocess
import sys
import unittest
import zipfile
from pathlib import Path
from support import CheckTest, ROOT

DEV = ROOT / 'tools/dev'
sys.path.insert(0, str(DEV))
from app_root import UNMUTED
from electron_checks import parser, refused_variables
from electron_package import assemble, module_fault, unpack
from electron_unmuted import CHANGES, unmuted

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


class AssembleTests(CheckTest):
    """electron_package.py looks for the Node-API module before anything else."""

    def test_a_missing_module_stops_it_before_the_archive_is_looked_at(self):
        base = self.scratch()
        module = base / 'utai_pipe_node.dll'
        # Neither the archive nor the package is there: a look at either would end in another error.
        for what, make in (('missing', lambda: None), ('a folder', module.mkdir)):
            with self.subTest(what):
                make()
                with self.assertRaises(SystemExit) as raised:
                    assemble(base / 'electron.zip', base / 'package', base / 'build', base / 'out', module)
                self.assertEqual(str(raised.exception), f'electron package: the module {module} is not a file')
                self.assertFalse((base / 'out').exists())

    def test_a_file_that_is_no_dll_for_x64_is_not_taken_for_the_module(self):
        base = self.scratch()
        system = Path(os.environ['SystemRoot']) / 'System32'
        pe = (system / 'kernel32.dll').read_bytes()
        header = int.from_bytes(pe[0x3C:0x40], 'little')
        # The same DLL marked as a program, and as one for 32-bit x86.
        program = pe[:header + 22] + (int.from_bytes(pe[header + 22:header + 24], 'little') & ~0x2000).to_bytes(
            2, 'little') + pe[header + 24:]
        x86 = pe[:header + 4] + (0x14C).to_bytes(2, 'little') + pe[header + 6:]
        no_dll, no_x64 = 'is not a Windows DLL', 'is not a Windows DLL for x64'
        for name, data, fault in (('empty', b'', no_dll), ('text', b'MZ' + b' ' * 100, no_dll),
                                  ('program', program, no_x64), ('x86', x86, no_x64), ('dll', pe, None)):
            with self.subTest(name):
                module = base / f'{name}.dll'
                module.write_bytes(data)
                self.assertEqual(module_fault(module), fault)
                if fault:
                    with self.assertRaises(SystemExit) as raised:
                        assemble(base / 'electron.zip', base / 'package', base / 'build', base / 'out', module)
                    self.assertEqual(str(raised.exception), f'electron package: the module {module} {fault}')
                    self.assertFalse((base / 'out').exists())

    def test_the_check_scripts_refuse_a_wrong_module_before_they_write(self):
        base = self.scratch()
        options = ['--electron', 'e.zip', '--package', 'p', '--build', 'b', '--work', str(base / 'work'), '--module']
        for module in (base / 'missing.dll', base):
            with self.subTest(module.name), contextlib.redirect_stderr(io.StringIO()) as errors:
                with self.assertRaises(SystemExit) as raised:
                    parser('checks').parse_args([*options, str(module)])
                self.assertEqual(raised.exception.code, 2)
                self.assertIn(f'the module {module} is not a file', errors.getvalue())
                self.assertFalse((base / 'work').exists())


class UnmutedTests(CheckTest):
    """electron_unmuted.py changes only a script whose every place it knows."""

    SCRIPT = 'a.setAudioMuted(true);new B({show:!1,title: "UtaiEditor",width:1})'

    def test_the_mute_and_the_title_are_changed(self):
        self.assertEqual(unmuted(self.SCRIPT),
                         f'a.setAudioMuted(false);new B({{show:!1,title: "{UNMUTED}",width:1}})')

    def test_a_place_that_is_not_there_exactly_once_stops_it_before_anything_is_written(self):
        base = self.scratch()
        build = base / 'build'
        build.mkdir()
        module = Path(os.environ['SystemRoot']) / 'System32/kernel32.dll'
        for old in CHANGES:
            for count, script in ((0, self.SCRIPT.replace(old, 'x')), (2, self.SCRIPT + old)):
                with self.subTest(old=old, count=count):
                    (build / 'main.cjs').write_text(script, encoding='utf-8')
                    result = subprocess.run(
                        [sys.executable, '-I', '-B', DEV / 'electron_unmuted.py', '--electron', base / 'electron.zip',
                         '--package', base, '--build', build, '--module', module, '--work', base / 'work'],
                        capture_output=True, text=True, encoding='utf-8', errors='replace', timeout=60)
                    self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                    self.assertIn(f'main.cjs holds {old} {count} times and not once', result.stderr)
                    self.assertFalse((base / 'work').exists())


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


# The ports that the system would give next are taken for UDP, as in a range that Windows holds back.
LISTEN_BESIDE_TAKEN_PORTS = '''
import socket, sys, time
sys.path.insert(0, sys.argv[1])
from electron_windows import Listener
with socket.create_server(("127.0.0.1", 0)) as last:
    port = last.getsockname()[1]
taken = []
for number in range(port, min(port + 300, 65536)):
    other = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        other.bind(("127.0.0.1", number))
    except OSError:
        pass
    taken.append(other)
listener = Listener()
with socket.create_connection(("127.0.0.1", listener.port)) as client:
    client.sendall(b"over tcp")
with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
    client.sendto(b"over udp", ("127.0.0.1", listener.port))
until = time.monotonic() + 20
while len(listener.heard) < 2 and time.monotonic() < until:
    time.sleep(0.01)
print(sorted(listener.heard))
'''


@unittest.skipUnless(os.name == 'nt', 'electron_windows.py runs on Windows only')
class ListenerTests(CheckTest):
    def test_it_hears_both_ways_when_udp_refuses_the_next_ports_of_the_system(self):
        result = subprocess.run([sys.executable, '-I', '-B', '-c', LISTEN_BESIDE_TAKEN_PORTS, str(DEV)],
                                capture_output=True, text=True, encoding='utf-8', errors='replace', timeout=60)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(result.stdout.strip(), "[('tcp', b'over tcp'), ('udp', b'over udp')]")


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
