# SPDX-License-Identifier: GPL-3.0-or-later
"""Start the assembled shell B in ways that it must refuse, and see why it ends (docs/dev/shell-electron.md).

The script assembles the shell from the same input as electron_package.py into WORK, and a few variants of it: with
changed code, with one fuse turned over, with a changed or missing archive, with a changed pipe module. For each guard
there is a start that the guard must stop, and for most of them one without the guard that shows the difference. The
fuses of the program are also read and compared with values of the script's own, and a second assembly of the same
input must give the same bytes. No start here opens a window. Every process that the script starts ends with it.
"""
import argparse
import ctypes
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from electron_package import MODULE, assemble, module_fault

PROGRAM = 'utai-ui.exe'
REFUSED = 0x20550001
# In the order of Electron's fuse wire, which lies behind this text in the program: version, length, a digit for each.
SENTINEL = b'dL7pKGdnNz796PbbjQWNKmHXBZaB9tsX'
RUN_AS_NODE, _, NODE_OPTIONS, INSPECT, INTEGRITY, ONLY_ASAR = range(6)
# All nine in that order, as docs/dev/shell-electron.md gives them, and not taken from the table of pack.js, which this
# checks: off RunAsNode, EnableCookieEncryption, EnableNodeOptionsEnvironmentVariable, EnableNodeCliInspectArguments; on
# EnableEmbeddedAsarIntegrityValidation, OnlyLoadAppFromAsar; off LoadBrowserProcessSpecificV8Snapshot,
# GrantFileProtocolExtraPrivileges; on WasmTrapHandlers.
FUSES = b'000011001'
# Seconds. A refused start takes less than one, but on a busy machine a window needed 53.
LIMIT = 120
# The drive of a path of no machine, which the log must not keep. It stands apart, as in the unit tests, so that the
# privacy check of the repository does not take the line for a path of this machine.
DRIVE = 'X:'


def end_children_with_this_process():
    """Put this process into a job that ends everything in it when its last handle closes, however the script ends."""
    class Limits(ctypes.Structure):
        # JOBOBJECT_EXTENDED_LIMIT_INFORMATION, of which only LimitFlags is used.
        _fields_ = [('times', ctypes.c_int64 * 2), ('flags', ctypes.c_uint32), ('rest', ctypes.c_byte * 124)]
    kernel = ctypes.WinDLL('kernel32', use_last_error=True)
    kernel.CreateJobObjectW.restype = kernel.GetCurrentProcess.restype = ctypes.c_void_p
    job = ctypes.c_void_p(kernel.CreateJobObjectW(None, None))
    # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, and JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION: a process that crashes ends
    # with its code instead of waiting behind a box of Windows Error Reporting, on whatever desktop that box would be.
    limits = Limits(flags=0x2000 | 0x400)
    if not (kernel.SetInformationJobObject(job, 9, ctypes.byref(limits), ctypes.sizeof(limits))
            and kernel.AssignProcessToJobObject(job, ctypes.c_void_p(kernel.GetCurrentProcess()))):
        raise ctypes.WinError(ctypes.get_last_error())


def electron(root):
    """The folder of the web engine in an app root."""
    return root / 'app/0.0.0/electron'


def fuse_wire(data):
    """Where the fuses of a program begin: behind the only sentinel, the version and the length."""
    wire, = (match.end() + 2 for match in re.finditer(re.escape(SENTINEL), data))
    return wire


def roaming():
    """The user's roaming application data, found as Chromium finds it: through the shell, not the variable APPDATA."""
    found = ctypes.create_unicode_buffer(260)
    if ctypes.WinDLL('shell32').SHGetFolderPathW(None, 0x1a, None, 0, found):  # CSIDL_APPDATA
        raise OSError('the folder of roaming application data is unknown')
    return Path(found.value)


def refused_variables(package):
    """The prefixes and the names of the variables that src/plain/pins.ts refuses, read from its two lists."""
    text = (package / 'src/plain/pins.ts').read_text(encoding='utf-8')
    lists = [re.search(rf'^const {name} = \[(.*?)\];', text, re.MULTILINE | re.DOTALL)
             for name in ('VARIABLE_PREFIXES', 'VARIABLES')]
    if not all(lists):
        raise SystemExit('electron checks: src/plain/pins.ts has no VARIABLE_PREFIXES or no VARIABLES')
    return [tuple(re.findall(r'"(\w+)"', found[1])) for found in lists]


def last_event(out):
    """The last line of stdout that is an object; an empty one if there is none, or if that line is not JSON."""
    lines = [line for line in out.splitlines() if line.startswith('{')]
    try:
        return json.loads(lines[-1]) if lines else {}
    except ValueError:
        return {}


class Checks:
    def __init__(self, args):
        self.args, self.work, self.failed, self.count = args, args.work.resolve(), 0, 0
        self.prefixes, self.names = refused_variables(args.package.resolve())
        self.work.mkdir(parents=True)
        self.shell = self.variant('shell')

    def variant(self, name, script='main.cjs', change=None):
        """An app root with an assembly of its own; `change` maps the text of a script to another one."""
        build = self.args.build.resolve()
        if change:
            build = self.work / f'{name}-build'
            shutil.copytree(self.args.build, build)
            before = (build / script).read_text(encoding='utf-8')
            after = change(before)
            assert after != before, name
            (build / script).write_text(after, encoding='utf-8', newline='\n')
        root = self.work / name
        assemble(self.args.electron.resolve(), self.args.package.resolve(), build, electron(root),
                 self.args.module.resolve())
        return root

    def copy(self, name):
        """An app root like the first one. Its files are links, except the three that a check may change."""
        root = self.work / name
        shutil.copytree(self.shell / 'app', root / 'app', copy_function=os.link)
        for changed in (PROGRAM, 'resources/app.asar', MODULE):
            file = electron(root) / changed
            file.unlink()
            shutil.copyfile(electron(self.shell) / changed, file)
        return root

    def turned(self, name, fuse):
        """The shell with one fuse turned over."""
        root = self.copy(name)
        program = electron(root) / PROGRAM
        data = bytearray(program.read_bytes())
        data[fuse_wire(data) + fuse] ^= 1
        program.write_bytes(data)
        return root

    def popen(self, root, arguments=('--user-data-dir=webview/electron-45',), cwd=None, **variables):
        # As the guardian starts it: without what belongs to another engine or host, in the app root. Any variable that
        # the shell refuses, left in, would end every start with the check 'environment'.
        foreign = (*self.prefixes, 'UTAI_')
        env = {name: value for name, value in os.environ.items()
               if not name.upper().startswith(foreign) and name.upper() not in self.names}
        env.update({'UTAI_APP_ROOT': str(root), **variables})
        return subprocess.Popen([electron(root) / PROGRAM, *arguments], cwd=cwd or root, env=env,
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE)

    def start(self, root, *arguments, **options):
        """Exit code, stdout and stderr of a start that ends by itself."""
        with self.popen(root, *arguments, **options) as process:
            try:
                out, err = process.communicate(timeout=LIMIT)
            except subprocess.TimeoutExpired:
                subprocess.run(['taskkill', '/F', '/T', '/PID', str(process.pid)], capture_output=True)
                out, err = process.communicate()
                return None, out.decode('utf-8', 'replace'), err.decode('utf-8', 'replace')
        return process.returncode & 0xffffffff, out.decode('utf-8'), err.decode('utf-8', 'replace')

    def expect(self, name, condition, result):
        """`result` is that of a start, or a text that says what was found instead."""
        self.count += 1
        if condition:
            print(f'ok: {name}', flush=True)
            return
        self.failed += 1
        if isinstance(result, str):
            print(f'FAILED: {name}; {result}', flush=True)
            return
        code, out, err = result
        print(f'FAILED: {name}; exit code {"none" if code is None else f"{code:#010x}"}\n{out}{err}', flush=True)

    def refused(self, name, check, result, detail=''):
        """The last line must name the check, and nothing may come after it; its detail must contain `detail`."""
        code, out, _ = result
        last = last_event(out)
        found = (last.get('evt') == 'shell.refused' and last['f']['error']['params'] == {'check': check}
                 and detail in last['f']['error']['englishDetail'])
        self.expect(name, code == REFUSED and found, result)

    def same_bytes(self):
        # First, before any start has written into the app root.
        def files(root):
            folder = electron(root)
            return {path.relative_to(folder).as_posix(): path for path in folder.rglob('*') if path.is_file()}
        first, second = files(self.shell), files(self.variant('again'))
        differ = sorted(set(first) ^ set(second)) + sorted(
            name for name in first.keys() & second.keys() if first[name].read_bytes() != second[name].read_bytes())
        self.expect(f'a second assembly of the same input gives the same {len(first)} files', not differ,
                    f'these differ: {", ".join(differ[:5])}')

    def variables(self):
        for name in ('ELECTRON_RUN_AS_NODE', 'CHROME_CRASHPAD_PIPE_NAME', 'SSLKEYLOGFILE', 'TZ'):
            # The detail names the variable, which tells this one from any that the environment of the script has.
            self.refused(f'variable {name}', 'environment', self.start(self.shell, **{name: '1'}), detail=name)
        result = self.start(self.shell, NODE_REPL_EXTERNAL_MODULE='x')
        self.expect('variable NODE_REPL_EXTERNAL_MODULE: Node refuses it', result[0] == 9, result)

    def arguments(self):
        folder = '--user-data-dir=webview/electron-45'
        for more in ('--no-sandbox', '--remote-debugging-port=0', '--inspect=0'):
            result = self.start(self.shell, (folder, more))
            self.refused(f'argument {more}', 'arguments', result)
        self.expect('argument --inspect=0: no debugger', 'Debugger listening' not in result[2], result)
        self.refused('another data folder', 'arguments', self.start(self.shell, ('--user-data-dir=webview/other',)))
        # Without an argument Electron would use the folder named after the app in the user's profile, which no start
        # may make. One that is there already would hide that, so the start is then left out, and the case fails.
        default = roaming() / 'UtaiEditor'
        if default.exists():
            self.expect('no argument at all', False, f'not started, because {default} exists already')
        else:
            self.refused('no argument at all', 'arguments', self.start(self.shell, ()))
            self.expect('no argument at all: no data folder in the profile', not default.exists(),
                        f'{default} was made')

    def engine(self):
        elsewhere = self.work / 'elsewhere'
        elsewhere.mkdir()
        self.refused('started in another folder', 'userDataFolder', self.start(self.shell, cwd=elsewhere))
        other = self.variant('other-version', change=lambda text: text.replace('45.6.1', '45.6.0'))
        self.refused('another version', 'version', self.start(other))

    def module(self):
        """The pipe module loads only with the hash that the archive holds for it, before the pages are looked for."""
        root = self.copy('module')
        file = electron(root) / MODULE
        data = bytearray(file.read_bytes())
        # One byte in the middle; the program has its own copy, so the others keep theirs.
        data[len(data) // 2] ^= 1
        file.write_bytes(data)
        # The detail of the hash comparison (src/plain/pins.ts), not that of any other refusal of the module.
        changed = self.start(root)
        self.refused('a changed module is not loaded', 'module', changed, detail=f'{MODULE}: its SHA-256 is ')
        # The engine's accessibility is turned on only after the check (src/main/main.ts).
        self.expect('a changed module is refused before the accessibility is turned on',
                    '"shell.accessibility"' not in changed[1], changed)
        # Without the damage the start goes past the check, to the accessibility and the pages, which an app root here
        # does not have.
        result = code, out, _ = self.start(self.shell)
        last = last_event(out)
        error = last.get('f', {}).get('error', {})
        self.expect('the module that the archive names is loaded, and the start goes on to the pages',
                    code == 1 and last.get('evt') == 'shell.failed' and error.get('code') == 'SHELL_WINDOW_FAILED'
                    and error.get('englishDetail') == 'the pages of the UI are missing'
                    and 'shell.refused' not in out and '"shell.accessibility"' in out, result)

    def faults(self):
        thrown = f'\nthrow new Error("cannot open {DRIVE}/folder/song");\n'
        broken = self.variant('broken', change=lambda text: text + thrown)
        result = code, out, _ = self.start(broken)
        last = last_event(out)
        self.expect('an error while the scripts load', code == 1 and last.get('evt') == 'shell.panic'
                    and last['f']['message'] == 'Error: cannot open [path]' and last['f']['location'], result)

    def fuses(self):
        data = (electron(self.shell) / PROGRAM).read_bytes()
        wire = fuse_wire(data)
        # Version 1 and the length come first.
        found = data[wire - 2:wire + len(FUSES)]
        self.expect(f'the fuses read from the program are {FUSES.decode()}', found == bytes([1, len(FUSES)]) + FUSES,
                    f'the fuse wire is {found!r}')
        result = self.start(self.turned('run-as-node', RUN_AS_NODE), ('-p', '6*7'), ELECTRON_RUN_AS_NODE='1')
        self.expect('without the fuse RunAsNode the program is a Node', result[:2] == (0, '42\n'), result)
        turned = self.turned('node-options', NODE_OPTIONS)
        self.refused('without the fuse for NODE_ variables our check is reached', 'environment',
                     self.start(turned, NODE_REPL_EXTERNAL_MODULE='x'))
        result = self.start(self.turned('inspect', INSPECT), ('--user-data-dir=webview/electron-45', '--inspect=0'))
        self.expect('without the fuse for --inspect there is a debugger', 'Debugger listening' in result[2], result)

    def archive(self):
        def spoil(root):
            # A byte of the header that keeps its meaning as JSON: the first digit of a hash.
            file = electron(root) / 'resources/app.asar'
            data = bytearray(file.read_bytes())
            place = data.index(b'"hash":"') + 8
            data[place] = ord('0') if data[place] != ord('0') else ord('1')
            file.write_bytes(data)
            return root
        silent = lambda result: result[0] not in (None, 0) and '{' not in result[1]
        # An argument that is refused: these starts go no further even when the guard is missing.
        refused = ('--user-data-dir=webview/electron-45', '--no-sandbox')
        result = self.start(spoil(self.copy('spoiled')), refused)
        self.expect('a changed archive does not run', silent(result), result)
        self.refused('without its fuse it does', 'arguments',
                     self.start(spoil(self.turned('no-integrity', INTEGRITY)), refused))

        def unpacked(root):
            resources = electron(root) / 'resources'
            (resources / 'app.asar').unlink()
            shutil.copytree(self.args.build, resources / 'app')
            (resources / 'app/package.json').write_text('{"name": "x", "main": "main.cjs"}', encoding='utf-8')
            return root
        result = self.start(unpacked(self.copy('loose')), refused)
        self.expect('a folder instead of the archive does not run', silent(result), result)
        self.refused('without its fuse it does', 'arguments',
                     self.start(unpacked(self.turned('any', ONLY_ASAR)), refused))


def module_file(text):
    """--module as argparse takes it: refused before WORK, or the copy of the script on a hidden desktop, exists.
    assemble() looks at it again, for electron_package.py."""
    fault = module_fault(Path(text))
    if fault:
        raise argparse.ArgumentTypeError(f'the module {text} {fault}')
    return Path(text)


def parser(description):
    parser = argparse.ArgumentParser(description=description, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--electron', type=Path, required=True, help="Electron's release archive for win32-x64")
    parser.add_argument('--package', type=Path, required=True, help='shell/electron with its packages installed')
    parser.add_argument('--build', type=Path, required=True, help='the folder with main.cjs and preload.cjs')
    parser.add_argument('--module', type=module_file, required=True,
                        help='utai_pipe_node.dll, the Node-API module that cargo builds from crates/utai-pipe-node')
    parser.add_argument('--work', type=Path, required=True, help='a folder to write; it must not exist')
    return parser


def main():
    args = parser(__doc__).parse_args()
    end_children_with_this_process()
    checks = Checks(args)
    for part in (checks.same_bytes, checks.variables, checks.arguments, checks.engine, checks.module, checks.faults,
                 checks.fuses, checks.archive):
        part()
    print(f'electron checks: {checks.count} cases, {checks.failed} failed')
    return 1 if checks.failed else 0


if __name__ == '__main__':
    sys.exit(main())
