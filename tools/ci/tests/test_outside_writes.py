"""check_outside_writes.py on folders and a registry file of the test's own; it never looks at the user's profile or registry."""
import contextlib
import ctypes
import io
import itertools
import os
import re
import subprocess
import sys
import time
import unittest
from ctypes import wintypes
from pathlib import Path
from unittest import mock

from support import CheckTest

if os.name != 'nt':
    raise unittest.SkipTest('the tool looks at places that only Windows has')
import _winapi
import winreg
import check_outside_writes as outside

FAR = '\\'.join(letter * 100 for letter in 'def')
# What the command of a test can do, in a process of its own and in the stand-in for the profile.
ACTS = {
    'new': "write('new.txt')",
    'same size': "write('old.txt', 'bbbb')",
    'gone': "os.remove('gone.txt')",
    'file came and went': "write('files/x'); os.remove('files/x')",
    'folder came and went': "os.mkdir('folders/x'); os.rmdir('folders/x')",
    'behind 260 characters': f"write({outside.LONG!r} + os.path.join(os.getcwd(), {FAR!r}, 'far.txt'))",
    'beside the app root': "write('../apps/next.txt')",
    'user name': "write('about SOMEBODY.txt')",
    'temp': "write(os.path.join(os.environ['TEMP'], 'left.tmp'))",
    'inside': "write('../apps/root/new.txt'); write('../apps/other/new.txt')",
    'time and size put back': "facts = os.stat('old.txt'); write('old.txt', 'cccc'); os.utime('old.txt', ns=(facts.st_atime_ns, facts.st_mtime_ns))",
    'failure': "sys.exit(3)",
    'too long': "time.sleep(60)",
}
HEAD = ("import os, sys, time\nos.chdir(os.environ['USERPROFILE'])\n"
        "def write(path, text=''):\n    with open(path, 'w') as file: file.write(text)\n")


class OutsideWriteTests(CheckTest):
    def setUp(self):
        self.base = self.scratch()
        self.app = self.base / 'apps/root'
        self.user('Somebody')
        for path in (self.app, self.base / 'apps/other', self.base / 'PROGRAMDATA', self.base / 'SystemDrive/below'):
            path.mkdir(parents=True)
        self.allow('')
        # Its keys stand in for HKEY_CURRENT_USER.
        key = wintypes.HKEY()
        self.assertEqual(ctypes.WinDLL('advapi32').RegLoadAppKeyW(str(self.base / 'keys'), ctypes.byref(key), winreg.KEY_ALL_ACCESS, 0, 0), 0)
        self.keys = key.value
        self.addCleanup(winreg.CloseKey, self.keys)
        winreg.CreateKey(self.keys, 'Software\\Old\\Below').Close()

    def user(self, name):
        """Makes the stand-in for the profile of this user."""
        self.profile = self.base / name
        for path in ('temp', 'files', 'folders', 'AppData/Local'):
            (self.profile / path).mkdir(parents=True)
        os.makedirs(f'{outside.LONG}{self.profile}\\{FAR}')
        for path in ('old.txt', 'gone.txt'):
            (self.profile / path).write_text('aaaa', encoding='utf-8')
            os.utime(self.profile / path, (1e9, 1e9))
        # If the tool entered it, it would find everything again and again.
        _winapi.CreateJunction(str(self.profile), str(self.profile / 'loop'))
        self.places = {'USERNAME': name, 'USERPROFILE': str(self.profile), 'TEMP': str(self.profile / 'temp'), 'TMP': str(self.profile / 'temp'),
                       'PROGRAMDATA': str(self.base / 'PROGRAMDATA'), 'SystemDrive': str(self.base / 'SystemDrive')}

    def allow(self, text):
        path = self.base / 'repository' / outside.ALLOW
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text('# A comment\n' + text, encoding='utf-8')

    def tool(self, *acts, command=None, meanwhile=None, options=()):
        """The exit code, the findings and the output of a run. The command does the acts or, in this process, is a function of
        the test; so is what happens in the quiet time."""
        sleep, act = time.sleep, self.app / 'act.py'
        act.write_text(HEAD + '\n'.join(ACTS[name] for name in acts), encoding='utf-8')

        def wait(seconds):
            if seconds > 1:
                sleep(outside.TICK)
                if meanwhile:
                    meanwhile()
            else:
                sleep(seconds)

        def done(*_, **__):
            sleep(outside.TICK)
            command()
            return subprocess.CompletedProcess([], 0)
        printed = io.StringIO()
        arguments = ['tool', '--root', str(self.base / 'repository'), '--inside', str(self.app), *options, '--', sys.executable, '-I', '-B', str(act)]
        with (mock.patch.object(outside, 'KEYS', self.keys), mock.patch.dict(os.environ, self.places), mock.patch.object(sys, 'argv', arguments),
              mock.patch.object(outside, 'PAUSE', outside.TICK), mock.patch.object(outside.time, 'sleep', wait), mock.patch.object(outside.subprocess, 'run', done if command else subprocess.run),
              contextlib.redirect_stdout(printed)):
            code = outside.run(outside.main)
        return code, dict(re.findall(r'^(.*):0: OUTSIDE_WRITE (.*)$', printed.getvalue(), re.M)), printed.getvalue()

    @contextlib.contextmanager
    def unreadable(self, end, tries):
        """Folders whose path ends like this cannot be listed at these tries, of which each look has at most three."""
        real, count = os.scandir, 0

        def scandir(path):
            nonlocal count
            if str(path).endswith(end):
                count += 1
                if count in tries:
                    raise PermissionError(13, 'no')
            return real(path)
        with mock.patch.object(outside.os, 'scandir', scandir):
            yield

    def left(self):
        """What there is in the profile and below Software."""
        with winreg.OpenKey(self.keys, 'Software') as software:
            keys = [winreg.EnumKey(software, index) for index in range(winreg.QueryInfoKey(software)[0])]
        return sorted(os.listdir(self.profile)) + sorted(os.listdir(self.profile / 'temp')) + keys

    def test_every_kind_of_write_is_found_and_named_without_the_user(self):
        code, found, output = self.tool('new', 'same size', 'gone', 'file came and went', 'folder came and went', 'behind 260 characters',
                                        'beside the app root', 'user name', 'temp')
        self.assertEqual((code, found), (1, {
            '%USERPROFILE%/new.txt': 'new file',
            '%USERPROFILE%/old.txt': 'changed file',
            '%USERPROFILE%/gone.txt': 'gone file',
            '%USERPROFILE%/files': 'changed folder',
            '%USERPROFILE%/folders': 'changed folder',
            f'%USERPROFILE%/{FAR}/far.txt'.replace('\\', '/'): 'new file',
            '<beside root>/next.txt': 'new file',
            '%USERPROFILE%/about %USERNAME%.txt': 'new file',
            '%TEMP%/left.tmp': 'new file',
        }), output)
        self.assertNotIn('somebody', output.lower())

    def test_nothing_and_writes_inside_pass_and_the_control_leaves_nothing(self):
        before = self.left()
        for acts in [(), ('inside',)]:
            code, found, output = self.tool(*acts)
            self.assertEqual((code, found), (0, {}), output)
        self.assertEqual(self.left(), before)

    def test_a_write_that_puts_time_and_size_back_is_missed(self):
        # Known, and the price of a look without rights (docs/dev/ci.md).
        code, found, output = self.tool('time and size put back')
        self.assertEqual((code, found, (self.profile / 'old.txt').read_text(encoding='utf-8')), (0, {}, 'cccc'), output)

    def test_an_allowed_write_passes_and_a_line_without_a_reason_does_not(self):
        cache = self.profile / 'AppData/Local/new'
        self.allow('%userprofile%/AppData/*\tnobody can stop it\n')
        code, found, output = self.tool(command=cache.touch)
        self.assertEqual((code, found), (0, {}), output)
        self.assertIn('allowed: %USERPROFILE%/AppData/Local/new (new)', output)
        self.assertEqual(self.tool('new')[:2], (1, {'%USERPROFILE%/new.txt': 'new file'}))
        self.allow('%USERPROFILE%/AppData/*\n')
        code, _, output = self.tool()
        self.assertEqual(code, 1)
        self.assertIn('OUTSIDE_ALLOW_FORMAT', output)

    def test_one_list_serves_users_whose_names_are_parts_of_the_usual_paths(self):
        self.allow('%USERPROFILE%/AppData/Local/cache*\tshown by a run\n%USERPROFILE%/about %USERNAME%.txt\tshown by a run\n')
        for name in ('User', 'local', 'cu'):
            self.user(name)
            code, found, output = self.tool(command=lambda: [(self.profile / path).touch() for path in ('AppData/Local/cache', f'about {name}.txt')])
            self.assertEqual((code, found), (0, {}), output)
            self.assertIn('allowed: %USERPROFILE%/about %USERNAME%.txt (new)', output)
            winreg.CreateKey(self.keys, f'Software\\{name}').Close()
            _, found, output = self.tool(command=lambda: winreg.CreateKey(self.keys, f'Software\\of {name}').Close())
            self.assertEqual(found, {'HKCU/Software/of %USERNAME%': 'new key'}, output)

    def test_a_run_whose_control_is_not_seen_proves_nothing(self):
        code, _, output = self.tool(options=('--inside', str(self.profile / 'temp')))
        self.assertEqual(code, 2, output)
        self.assertIn('the control was not seen: a file that came and went', output)
        # A list that allows this much would let everything pass.
        self.allow('%USERPROFILE%/*\ttoo much\nHKCU/*\ttoo much\n')
        code, _, output = self.tool()
        self.assertEqual(code, 2, output)
        self.assertIn('the control was not seen: a file that stayed', output)
        self.assertIn('the control was not seen: a key', output)

    def test_the_control_takes_back_each_of_its_traces_and_no_finding_is_lost(self):
        real, before, held = os.remove, self.left(), []

        def remove(path, tries):
            if len(held) < tries:
                # Python opens without the sharing that a deletion needs, as a scanner may.
                with open(path, 'rb') as handle:
                    held.append(handle)
                    return real(path)
            return real(path)
        # The tool tries for a second and asks the clock at each try. This clock counts the tries, however long they take.
        clock = itertools.count(step=0.05)
        with (mock.patch.object(outside.os, 'remove', lambda path: remove(path, 5)),
              mock.patch.object(outside.time, 'monotonic', lambda: next(clock))):
            code, found, output = self.tool()
        self.assertEqual((code, found, self.left(), len(held)), (0, {}, before, 5), output)

        with mock.patch.object(outside.os, 'remove', lambda path: remove(path, 10000)):
            code, found, output = self.tool(command=(self.profile / 'new.txt').touch)
        self.assertEqual((code, found), (2, {'%USERPROFILE%/new.txt': 'new file'}), output)
        stays = sorted(re.findall(r'remove it by hand: (\S+/)utai-outside-writes-', output))
        self.assertEqual(stays, ['%TEMP%/', '%USERPROFILE%/'])
        self.assertEqual(len(self.left()), len(before) + 3, 'the new file and the two held ones; the key is gone')

    def test_a_command_that_failed_or_did_not_end_proves_nothing_but_its_writes_count(self):
        for act, options, reason in [('failure', (), 'exited 3'), ('too long', ('--limit', '1'), 'did not end within 1 s')]:
            with self.popen_until(self.profile / 'new.txt'):
                code, found, output = self.tool('new', act, options=options)
            self.assertEqual((code, found), (2, {'%USERPROFILE%/new.txt': 'new file'}), output)
            self.assertIn(reason, output)
            (self.profile / 'new.txt').unlink()

    def test_what_moves_by_itself_is_not_judged(self):
        old = self.profile / 'old.txt'
        code, found, output = self.tool(meanwhile=lambda: old.write_text('b'), command=lambda: old.write_text('cc'))
        self.assertEqual((code, found), (0, {}), output)
        self.assertIn('noise, not judged: %USERPROFILE%/old.txt (changed)', output)

    def test_a_temp_folder_that_moves_with_something_not_judged_proves_nothing(self):
        def passing():
            (self.profile / 'temp/x').touch()
            (self.profile / 'temp/x').unlink()

        def known_and_passing():
            (self.profile / 'temp/known').touch()
            passing()
        self.allow('%TEMP%/known\tshown by a run\n')
        for what in ({'meanwhile': passing}, {'command': known_and_passing}):
            code, _, output = self.tool(**what)
            self.assertEqual(code, 2, output)
            self.assertIn('the temp folder moved', output)

    def test_what_no_look_can_read_is_named_and_not_judged(self):
        (self.profile / 'files/kept').touch()
        with self.unreadable('\\files', range(100)):
            code, found, output = self.tool(command=(self.profile / 'files/kept').unlink)
            self.assertEqual((code, found), (1, {'%USERPROFILE%/files': 'changed folder'}), output)
            code, found, output = self.tool()
        self.assertEqual((code, found), (0, {}), output)
        self.assertIn('cannot be read, not judged: %USERPROFILE%/files\n', output)
        with self.unreadable('\\shut', range(100)):
            code, found, output = self.tool(command=(self.profile / 'files/shut').mkdir)
        self.assertEqual((code, found), (1, {'%USERPROFILE%/files/shut': 'new folder'}), output)

    def test_what_only_some_looks_can_read_proves_nothing(self):
        leak = self.profile / 'AppData/Local/leak.bin'
        # The tries of the first look, of the look after the quiet time, and of the look after the command.
        for tries in [(1, 2, 3), (2, 3, 4), (3, 4, 5)]:
            with self.unreadable('\\AppData', tries):
                code, found, output = self.tool(command=leak.touch)
            self.assertEqual((code, found), (2, {}), output)
            self.assertIn('could not, so it was not judged: %USERPROFILE%/AppData\n', output)
            self.assertNotIn('Local', output)
            leak.unlink()

    def test_what_cannot_be_read_for_a_moment_is_read_again(self):
        with self.unreadable('\\AppData', (2, 3)):
            code, found, output = self.tool(command=(self.profile / 'AppData/Local/leak.bin').touch)
        self.assertEqual((code, found), (1, {'%USERPROFILE%/AppData/Local/leak.bin': 'new file'}), output)

    def test_a_key_that_goes_while_the_keys_are_read_hides_nothing(self):
        real, names, armed = winreg.EnumKey, ['A', 'B', 'C'], []
        for name in names:
            winreg.CreateKey(self.keys, f'Software\\{name}').Close()

        def enum(key, index):
            name = real(key, index)
            if armed and name == 'A':
                armed.clear()
                winreg.DeleteKey(self.keys, 'Software\\A')
            return name

        def command():
            winreg.CreateKey(self.keys, 'Software\\Another leak').Close()
            winreg.CreateKey(self.keys, 'Software\\Old\\Leak').Close()
        with mock.patch.object(outside.winreg, 'EnumKey', enum):
            code, found, output = self.tool(meanwhile=lambda: armed.append(1), command=command)
        self.assertEqual((code, found), (1, {'HKCU/Software/Another leak': 'new key', 'HKCU/Software/Old/Leak': 'new key'}), output)
        self.assertEqual(re.findall(r'^noise, not judged: (.*)$', output, re.M), ['HKCU/Software (changed)', 'HKCU/Software/A (gone)'])

    def test_a_key_that_always_changes_while_it_is_read_proves_nothing(self):
        real, armed = winreg.EnumKey, []

        def enum(key, index):
            name = real(key, index)
            if armed and name == 'Old':
                time.sleep(outside.TICK)
                # The same text again would change nothing.
                winreg.SetValue(self.keys, 'Software', winreg.REG_SZ, str(time.monotonic_ns()))
            return name

        def command():
            armed.clear()
            winreg.CreateKey(self.keys, 'Software\\Leak').Close()
        with mock.patch.object(outside.winreg, 'EnumKey', enum):
            code, found, output = self.tool(meanwhile=lambda: armed.append(1), command=command)
        self.assertEqual((code, found), (2, {}), output)
        self.assertIn('could not, so it was not judged: HKCU/Software\n', output)

    def test_a_link_out_of_the_places_is_named(self):
        (self.base / 'elsewhere').mkdir()
        _winapi.CreateJunction(str(self.base / 'elsewhere'), str(self.profile / 'moved'))
        code, found, output = self.tool(command=(self.base / 'elsewhere/leak').touch)
        self.assertEqual((code, found), (0, {}), output)
        self.assertEqual(re.findall('^a link .*: (.*)$', output, re.M), ['%USERPROFILE%/moved'])

    def test_all_places_are_looked_at(self):
        for name in ('PROGRAMDATA', 'TEMP', 'TMP'):
            (self.base / name / 'below').mkdir(parents=True)
            self.places[name] = str(self.base / name)

        def command():
            for name in ('PROGRAMDATA', 'TEMP', 'TMP', 'SystemDrive'):
                (self.base / name / 'below/new.txt').touch()
            (self.base / 'SystemDrive/new.txt').touch()
            winreg.CreateKey(self.keys, 'Software\\New').Close()
            winreg.SetValue(self.keys, 'Software\\Old', winreg.REG_SZ, 'x')
        code, found, output = self.tool(command=command)
        self.assertEqual((code, found), (1, {
            '%PROGRAMDATA%/below/new.txt': 'new file',
            '%TEMP%/below/new.txt': 'new file',
            '%TMP%/below/new.txt': 'new file',
            '%SystemDrive%/new.txt': 'new file',
            'HKCU/Software/New': 'new key',
            'HKCU/Software/Old': 'changed key',
        }), output)


if __name__ == '__main__':
    unittest.main()
