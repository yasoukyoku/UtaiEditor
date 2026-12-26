# SPDX-License-Identifier: GPL-3.0-or-later
"""Run the assembled shell B with pages that misbehave, and read in its log what it does (docs/dev/shell-electron.md).

The script assembles the shell as electron_checks.py does, puts pages of its own into the folder ui, and lets
stand-in-core answer as core. A page tells what it saw by sending a notification with a name that the shell does not know,
because the shell logs such a name. All windows open on a desktop of their own that is never shown. Every process that the
script starts ends with it. Nothing is audible: one page plays a tone, in a window that is muted.
"""
import contextlib
import ctypes
import ctypes.wintypes as w
import json
import random
import re
import socket
import subprocess
import sys
import threading
import time
import traceback
import uuid
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from electron_checks import Checks, LIMIT, end_children_with_this_process, parser

TITLE = 'UtaiEditor'
HIDDEN = '--on-hidden-desktop'
# A path of no machine, which the log must not keep. Its drive stands apart, as in the unit tests, so that the privacy
# check of the repository does not take the line for a path of this machine.
DRIVE = 'X:'
FILE = f'{DRIVE}/some folder/file'
kernel = ctypes.WinDLL('kernel32', use_last_error=True)
user = ctypes.WinDLL('user32', use_last_error=True)
ntdll = ctypes.WinDLL('ntdll')
for function in (kernel.OpenProcess, kernel.CreateToolhelp32Snapshot, user.CreateDesktopW):
    function.restype = ctypes.c_void_p

INDEX = """<!doctype html><html lang="en"><head><meta charset="utf-8"><title>a title of the page</title>%s
<link rel="stylesheet" href="style.css"></head><body><p id="text">text</p><script src="page.js"></script></body></html>
"""
CSP = ('<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; script-src \'self\'; '
       'style-src \'self\'; connect-src \'self\'">')
LIBRARY = """"use strict";
const shell = globalThis.utaiShell;
const here = new URLSearchParams(location.search);
const me = here.get("window");
const say = (text) => shell.send(JSON.stringify({ jsonrpc: "2.0", method: `${me} saw ${text}`, params: {} }));
const waiting = new Map();
let last = 0;
const ask = (method, params) => new Promise((done) => {
  waiting.set(++last, done);
  shell.send(JSON.stringify({ jsonrpc: "2.0", id: last, method, params }));
});
const clock = async () => Number.isInteger((await ask("shell.qpcSync", {})).result?.qpc);
const later = (ms) => new Promise((done) => setTimeout(done, ms));
shell.receive((text) => {
  const message = JSON.parse(text);
  if (message.id === undefined) say(`${message.method} ${message.params.state ?? ""}`);
  else waiting.get(message.id)?.(message);
});
"""


def on_hidden_desktop(command):
    """Run a command on a desktop of its own and return its exit code."""
    class Startup(ctypes.Structure):
        _fields_ = [('size', w.DWORD), ('r1', w.LPWSTR), ('desktop', w.LPWSTR), ('title', w.LPWSTR),
                    ('place', w.DWORD * 8), ('show', w.WORD), ('r2', w.WORD), ('r3', ctypes.c_void_p),
                    ('input', w.HANDLE), ('output', w.HANDLE), ('error', w.HANDLE)]

    class Process(ctypes.Structure):
        _fields_ = [('process', w.HANDLE), ('thread', w.HANDLE), ('pid', w.DWORD), ('tid', w.DWORD)]
    name = f'utai-{uuid.uuid4().hex[:8]}'
    generic_all, no_window = 0x10000000, 0x08000000
    if not user.CreateDesktopW(name, None, None, 0, generic_all, None):
        raise ctypes.WinError(ctypes.get_last_error())
    startup, process = Startup(desktop=f'winsta0\\{name}'), Process()
    startup.size = ctypes.sizeof(startup)
    line = ctypes.create_unicode_buffer(subprocess.list2cmdline(command))
    # The child has a console without a window, where nobody can read, so its report goes to a file.
    if not kernel.CreateProcessW(None, line, None, None, False, no_window, None, None, ctypes.byref(startup),
                                 ctypes.byref(process)):
        raise ctypes.WinError(ctypes.get_last_error())
    kernel.WaitForSingleObject(w.HANDLE(process.process), 0xffffffff)
    code = w.DWORD()
    kernel.GetExitCodeProcess(w.HANDLE(process.process), ctypes.byref(code))
    return code.value


def children(parent):
    """The processes that `parent` started: pid by command line."""
    class Entry(ctypes.Structure):
        _fields_ = [('size', w.DWORD), ('usage', w.DWORD), ('pid', w.DWORD), ('heap', ctypes.c_size_t),
                    ('module', w.DWORD), ('threads', w.DWORD), ('parent', w.DWORD), ('priority', w.LONG),
                    ('flags', w.DWORD), ('name', w.WCHAR * 260)]
    snapshot = w.HANDLE(kernel.CreateToolhelp32Snapshot(2, 0))
    entry, found = Entry(size=ctypes.sizeof(Entry)), {}
    more = kernel.Process32FirstW(snapshot, ctypes.byref(entry))
    while more:
        if entry.parent == parent:
            found[command_line(entry.pid)] = entry.pid
        more = kernel.Process32NextW(snapshot, ctypes.byref(entry))
    kernel.CloseHandle(snapshot)
    return found


@contextlib.contextmanager
def opened(pid, rights):
    handle = w.HANDLE(kernel.OpenProcess(rights, False, pid))
    try:
        yield handle
    finally:
        kernel.CloseHandle(handle)


def command_line(pid):
    with opened(pid, 0x1000) as handle:
        buffer, size = ctypes.create_string_buffer(65536), w.ULONG()
        # ProcessCommandLineInformation: a UNICODE_STRING, whose text lies behind it.
        if ntdll.NtQueryInformationProcess(handle, 60, buffer, len(buffer), ctypes.byref(size)):
            return f'unknown {pid}'
    return ctypes.wstring_at(ctypes.addressof(buffer) + 16, int.from_bytes(buffer.raw[:2], 'little') // 2)


@contextlib.contextmanager
def one_processor():
    """What is started in here runs on one processor, with all that it starts: a machine that has no time."""
    this, mine, system = w.HANDLE(-1), ctypes.c_size_t(), ctypes.c_size_t()
    kernel.GetProcessAffinityMask(this, ctypes.byref(mine), ctypes.byref(system))
    # The last one, because the first ones serve the devices.
    if not kernel.SetProcessAffinityMask(this, ctypes.c_size_t(1 << (mine.value.bit_length() - 1))):
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        yield
    finally:
        kernel.SetProcessAffinityMask(this, mine)


def priority(pid):
    """The priority class of a process, 0 if it is gone."""
    with opened(pid, 0x1000) as handle:
        return kernel.GetPriorityClass(handle)


def private_bytes(pid):
    with opened(pid, 0x1000) as handle:
        counters = (ctypes.c_size_t * 10)(80)
        kernel.K32GetProcessMemoryInfo(handle, counters, 80)
    return counters[9]


def matches(line, event, fields):
    return line['evt'] == event and all(line['f'].get(name) == value for name, value in fields.items())


def told(text, window='main'):
    """The fields of the line that tells what a page said."""
    return {'view': f'{window}:1', 'error': {'code': 'IPC_FRAME_MALFORMED', 'params': {'component': 'ui'},
                                             'englishDetail': f'unknown notification {window} saw {text}'}}


class Run:
    """One start of the shell with the pages of one case."""
    def __init__(self, checks, root, page, csp=False, run=None, arguments=(), **variables):
        ui = root / 'app/0.0.0/ui'
        ui.mkdir(exist_ok=True)
        (ui / 'index.html').write_text(INDEX % (CSP if csp else ''), encoding='utf-8')
        (ui / 'style.css').write_text('#text { color: rgb(1, 2, 3); }\n', encoding='utf-8')
        (ui / 'page.js').write_text(LIBRARY + page, encoding='utf-8')
        self.lines, self.errors, self.changed = [], [], threading.Condition()
        self.run = uuid.uuid4().hex if run is None else run
        self.core = None
        self.process = checks.popen(root, ('--user-data-dir=webview/electron-45', *arguments),
                                    **({'UTAI_RUN_ID': self.run} if self.run else {}), **variables)
        for read in (self.read_lines, self.read_errors):
            threading.Thread(target=read, daemon=True).start()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        for process in (self.process, self.core):
            if process is not None:
                process.kill()
                process.wait()

    def read_lines(self):
        for line in self.process.stdout:
            if line.strip():
                with self.changed:
                    self.lines.append(json.loads(line))
                    self.changed.notify_all()
        with self.changed:
            self.lines.append({'evt': 'closed', 'f': {}})
            self.changed.notify_all()

    def read_errors(self):
        self.errors.extend(line.decode('utf-8', 'replace') for line in self.process.stderr)

    def start_core(self, checks, *arguments):
        self.core = subprocess.Popen([checks.args.programs / 'stand-in-core.exe', '--run-id', self.run, *arguments],
                                     stderr=subprocess.DEVNULL)

    def wait(self, event, count=1, limit=LIMIT, **fields):
        """The lines of an event with these fields, once there are so many; None if they have not come within the limit,
        also while other lines keep coming. Each line is looked at once and without the lock: the shell's writes to
        stdout wait until they are read, so a reader that is held up slows the shell down."""
        until = time.monotonic() + limit
        found, looked = [], 0
        while True:
            end = len(self.lines)
            found += [line['f'] for line in self.lines[looked:end] if matches(line, event, fields)]
            looked = end
            if len(found) >= count:
                return found
            if time.monotonic() >= until:
                return None
            with self.changed:
                if len(self.lines) == looked:
                    self.changed.wait(max(0.0, until - time.monotonic()))

    def saw(self, text, limit=LIMIT, window='main'):
        """Whether a page has said this. A page says the same words only once."""
        return self.wait('page.messageDropped', limit=limit, **told(text, window)) is not None

    def count(self, event, **fields):
        return sum(matches(line, event, fields) for line in list(self.lines))

    def helper(self, kind):
        return next((pid for line, pid in children(self.process.pid).items() if f'--type={kind}' in line), None)

    def helpers(self, kind=''):
        """The pids of the helper processes of a kind, or of all kinds."""
        return {pid for line, pid in children(self.process.pid).items() if f'--type={kind}' in line}

    def youngest_renderer(self):
        numbered = ((re.search(r'--renderer-client-id=(\d+)', line), pid) for line, pid in children(self.process.pid).items())
        return max((int(number[1]), pid) for number, pid in numbered if number)[1]

    def end_helper(self, kind, pid=None):
        # Chromium takes exit code 1 for a process that someone ended, as Task Manager does; any other is a crash.
        with opened(pid or self.helper(kind), 1) as handle:
            return bool(kernel.TerminateProcess(handle, 1))

    def windows(self, hidden=False, every=False):
        """The visible windows of the engine: class, title and handle. With `every`, the visible windows of any class in
        all processes of the shell, such as a dialog of the system. With `hidden`, all windows of the process, also
        those that the system makes in it for input methods and touch."""
        found = []
        processes = {self.process.pid, *(children(self.process.pid).values() if every else ())}

        @ctypes.WINFUNCTYPE(w.BOOL, w.HWND, w.LPARAM)
        def each(handle, _):
            pid, text = w.DWORD(), ctypes.create_unicode_buffer(256)
            user.GetWindowThreadProcessId(w.HWND(handle), ctypes.byref(pid))
            if pid.value in processes:
                user.GetClassNameW(w.HWND(handle), text, 256)
                name = text.value
                user.GetWindowTextW(w.HWND(handle), text, 256)
                if hidden or ((every or name == 'Chrome_WidgetWin_1') and user.IsWindowVisible(w.HWND(handle))):
                    found.append((name, text.value, handle))
            return True
        user.EnumWindows(each, 0)
        return found

    def dialogs(self):
        """The titles of the visible dialogs of the system, in all processes of the shell."""
        return [title for kind, title, _ in self.windows(every=True) if kind == '#32770']

    def shown(self, limit=LIMIT):
        """The visible windows, once there is one: a page can speak before its window is shown."""
        until = time.monotonic() + limit
        while not (found := self.windows()) and time.monotonic() < until:
            time.sleep(0.05)
        return found

    def close_window(self, index=0):
        """As its user does. Windows lists the youngest window first."""
        user.PostMessageW(w.HWND(self.windows()[index][2]), 0x0010, 0, 0)

    def sign_out(self):
        """What Windows sends each window when the user signs out, to the youngest one. Whether that agreed; one that does
        not answer within the limit has not. SendMessageW would wait for ever for a shell that hangs."""
        window, agreed = w.HWND(self.windows()[0][2]), ctypes.c_size_t()
        user.SendMessageTimeoutW(window, 0x0011, 0, 0, 0, LIMIT * 1000, ctypes.byref(agreed))  # WM_QUERYENDSESSION
        user.SendNotifyMessageW(window, 0x0016, 1, 0)  # WM_ENDSESSION
        return bool(agreed.value)

    def ended(self, limit=LIMIT):
        """The exit code and the events of the last lines; None for a shell that does not end."""
        try:
            code = self.process.wait(limit) & 0xffffffff
        except subprocess.TimeoutExpired:
            return None, []
        self.wait('closed')
        return code, [line['evt'] for line in self.lines[:-1]]

    def failure(self):
        """Why the shell failed, as its line says; None without such a line."""
        failed = self.wait('shell.failed', limit=0)
        return failed[0]['error']['englishDetail'] if failed else None

    def result(self):
        """For the report of a case that fails."""
        text = '\n'.join(json.dumps(line, ensure_ascii=False)[:600] for line in self.lines)
        text += f'\nwindows: {self.windows(hidden=True)}'
        return self.process.poll(), text, ''.join(self.errors)


class Listener:
    """Hears every connection and every datagram on one port of this machine."""
    def __init__(self):
        # The system finds a free port for TCP only, and gives one port after the other. Windows holds other ranges back
        # for UDP than for TCP, and one of them can have more ports than are tried here. So the ports are drawn from the
        # whole dynamic range. A port that another program has on any address of this machine is refused.
        for port in random.sample(range(49152, 65536), 100):
            tcp = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
            udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
            try:
                for listener in (tcp, udp):
                    listener.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
                    listener.bind(('127.0.0.1', port))
                tcp.listen()
                break
            except OSError:
                tcp.close()
                udp.close()
        else:
            raise OSError('no port of this machine was free for both TCP and UDP')
        self.tcp, self.udp, self.port = tcp, udp, port
        self.heard = []
        for hear in (self.connections, self.datagrams):
            threading.Thread(target=hear, daemon=True).start()

    def connections(self):
        while True:
            connection, _ = self.tcp.accept()
            connection.settimeout(1)
            with connection, contextlib.suppress(OSError):
                self.heard.append(('tcp', connection.recv(40)))

    def datagrams(self):
        while True:
            self.heard.append(('udp', self.udp.recvfrom(2048)[0][:8]))


class WindowChecks(Checks):
    def case(self, name, run, condition):
        self.expect(name, condition, run.result())

    def pages(self):
        """What a page is and what it may load."""
        page = """(async () => {
  say(`secure ${isSecureContext}, require ${typeof require}, process ${typeof process}`);
  say(`color ${getComputedStyle(document.getElementById("text")).color}`);
  const status = async (name, method) => (await fetch(name, { method })).status;
  say(`files ${await status("style.css", "GET")} ${await status("missing.css", "GET")} ${await status("../x.css", "GET")} `
    + `${await status("..%2fx.css", "GET")} ${await status("..%5cx.css", "GET")} ${await status("page.js", "POST")}`);
  say(`clock ${await clock()}`);
})();
"""
        # Beside the folder ui. The URL parser takes "../" away before the shell sees it, but not a slash in escapes.
        (self.shell / 'app/0.0.0/x.css').write_text('#text { color: rgb(4, 5, 6); }\n', encoding='utf-8')
        with Run(self, self.shell, page, csp=True, run='') as run:
            self.case('a page is a secure context without Node', run,
                      run.saw('secure true, require undefined, process undefined'))
            self.case('the policy of the pages lets our own style through', run, run.saw('color rgb(1, 2, 3)'))
            self.case('files of the UI and nothing else', run, run.saw('files 200 404 404 404 404 405'))
            self.case('without a run id the windows open all the same', run,
                      run.wait('core.disabled') and run.saw('clock true'))
            self.case('a window is visible and has our title', run,
                      [(kind, title) for kind, title, _ in run.shown()] == [('Chrome_WidgetWin_1', TITLE)])
            self.case('the first lines', run, [line['evt'] for line in run.lines[:7]]
                      == ['shell.policies', 'shell.pinCheck', 'shell.engineFeatures', 'shell.engineMade',
                          'shell.accessibility', 'core.disabled', 'window.opened'])
            run.wait('window.shown')
            steps = [(line['evt'], line['f']['sinceFirstLineMs']) for line in run.lines if 'sinceFirstLineMs' in line['f']]
            times = [time for _, time in steps]
            self.case('the steps of the start have their times', run, [event for event, _ in steps]
                      == ['shell.engineMade', 'window.opened', 'page.loaded', 'window.shown'] and times == sorted(times))
            # The features of the basic tree, as the engine reports them at the start; the platform may have turned on
            # more. Whether a page's tree is there is for a client of UI Automation or MSAA to find.
            basic = {'nativeAPIs', 'webContents'}
            started = run.wait('shell.accessibility', limit=0)
            self.case('the engine reports the features of the basic tree at the start', run,
                      started and basic <= set(started[0].get('features', [])))
            run.close_window()
            code, events = run.ended()
            # Without core nothing follows the main window's close.
            last = run.lines[len(events) - 1] if code == 0 and events else {'evt': None, 'f': {}}
            self.case("the main window's last line names the accessibility features it had", run,
                      matches(last, 'window.closed', {'window': 'main'})
                      and basic <= set(last['f'].get('features', [])))

    def guards(self):
        """What a page must not do."""
        page = """(async () => {
  addEventListener("beforeunload", (event) => event.preventDefault());
  say(`popup ${open("https://blocked.invalid/popup")}`);
  alert("a dialog");
  say(`confirm ${confirm("another")}`);
  say(`microphone ${await navigator.mediaDevices.getUserMedia({ audio: true }).catch((error) => error.name)}`);
  say(`notifications ${await Notification.requestPermission()}`);
  location.href = "https://blocked.invalid/page";
  await later(500);
  say(`clock ${await clock()}`);
})();
"""
        with Run(self, self.shell, page) as run:
            self.case('a popup is refused', run, run.saw('popup null')
                      and run.wait('window.popupBlocked', url='https://blocked.invalid/popup'))
            self.case('a dialog of a page does not open', run, run.saw('confirm false'))
            # Without a microphone the engine answers by itself and does not ask.
            asked = run.saw('microphone NotAllowedError', limit=5) and run.wait('window.permissionDenied', kind='media')
            self.case('permissions are refused', run, (asked or run.saw('microphone NotFoundError', limit=1))
                      and run.saw('notifications denied') and run.wait('window.permissionDenied', kind='notifications'))
            self.case('after a blocked navigation the page is still there', run,
                      run.wait('window.navigationBlocked', url='https://blocked.invalid/page')
                      and run.saw('clock true') and run.count('page.replaced') == 0)
            run.close_window()
            code, events = run.ended()
            self.case('a page cannot keep its window open', run, code == 0 and events[-1] == 'window.closed')
        # A download that is not cancelled opens a dialog of the system, a window of a class of its own. The system also
        # puts other visible windows into the process, for input, and at any time, so only dialogs count. A dialog can
        # come well after the click: the shell without the handler shows how long that takes on this machine now, and
        # the real one is watched for longer. The page clicks once there is a file that says so, when its window is there.
        page = """(async () => {
  while ((await fetch("go.css")).status !== 200) await later(50);
  const link = document.createElement("a");
  Object.assign(link, { href: "style.css", download: "style.css" }).click();
  say(`clock ${await clock()}`);
})();
"""
        kept = self.variant('download', change=lambda text: text.replace(
            'defaultSession.on("will-download", (event) => event.preventDefault());', ''))
        watched = LIMIT
        for root, name, opens in ((kept, 'a download without its handler opens a dialog', True),
                                  (self.shell, 'with the handler it opens none', False)):
            go = root / 'app/0.0.0/ui/go.css'
            go.unlink(missing_ok=True)
            with Run(self, root, page) as run:
                ready = run.shown() and not run.dialogs()
                go.write_text('\n', encoding='utf-8')
                clicked = time.monotonic()
                goes_on = run.saw('clock true')
                while not (found := run.dialogs()) and time.monotonic() < clicked + watched:
                    time.sleep(0.05)
                took = time.monotonic() - clicked
                print(f'  dialogs after {took:.1f} s: {found}')
                self.case(name, run, ready and goes_on and bool(found) == opens)
                watched = max(3, 3 * took)

    def blank(self):
        page = """if (!sessionStorage.getItem("been")) {
  sessionStorage.setItem("been", "1");
  say("first");
  location.href = "about:blank";
} else say("again");
"""
        with Run(self, self.shell, page) as run:
            self.case('a window that shows about:blank gets its page back', run, run.saw('again')
                      and run.wait('window.navigationBlocked', url='about:blank')
                      and run.wait('page.replaced', reason='navigation'))

    def broken_off(self):
        """Electron calls a load that was broken off a failed one, with the code -3 and mostly without a name. The shell
        must not take it for one, also when it is the first load of the main window."""
        page = """if (!sessionStorage.getItem("been")) {
  sessionStorage.setItem("been", "1");
  stop();
  location.reload();
} else say("again");
"""
        with Run(self, self.shell, page) as run:
            self.case('a page that breaks off its first load and loads itself again gets its window', run,
                      run.saw('again') and run.shown())

    def network(self):
        """No connection and no datagram, whoever the page names. The second assembly has none of our settings."""
        page = """(async () => {
  const port = %d;
  for (const host of ["127.0.0.1", "localhost"]) {
    await fetch(`http://${host}:${port}/fetch`, { mode: "no-cors" }).catch(() => {});
    new Image().src = `http://${host}:${port}/image`;
    new WebSocket(`ws://${host}:${port}/socket`);
  }
  const found = [];
  for (const url of [`stun:127.0.0.1:${port}`, `turn:127.0.0.1:${port}?transport=udp`, `turn:127.0.0.1:${port}?transport=tcp`]) {
    const connection = new RTCPeerConnection({ iceServers: [{ urls: url, username: "u", credential: "c" }] });
    connection.onicecandidate = ({ candidate }) => candidate?.candidate && found.push(candidate.candidate);
    connection.createDataChannel("data");
    await connection.setLocalDescription(await connection.createOffer());
  }
  await later(4000);
  say(`candidates ${found.length > 0}`);
})();
"""
        def open_to_the_network(text):
            return text.replace('"MAP * ^NOTFOUND"', '"MAP nobody.invalid ^NOTFOUND"') \
                .replace('"disable_non_proxied_udp"', '"default"')
        listener = Listener()
        with Run(self, self.shell, page % listener.port) as run:
            self.case('a page finds no way to the network', run, run.saw('candidates false') and not listener.heard)
        print(f'  heard: {listener.heard}')
        listener = Listener()
        with Run(self, self.variant('open-network', change=open_to_the_network), page % listener.port) as run:
            self.case('without our settings it does', run, run.saw('candidates true')
                      and {kind for kind, _ in listener.heard} >= {'tcp'})
        print(f'  heard: {sorted({(kind, data[:16]) for kind, data in listener.heard})}')

    def sound(self):
        page = """const audio = new AudioContext();
const [tone, volume] = [audio.createOscillator(), audio.createGain()];
volume.gain.value = 0.001;
tone.connect(volume).connect(audio.destination);
tone.start();
"""
        with Run(self, self.shell, page) as run:
            self.case('a page that plays a tone is reported', run, run.wait('shell.uiAudioEmitted', windowId='main'))

    def lost_processes(self):
        page = """const times = Number(sessionStorage.getItem("times")) + 1;
sessionStorage.setItem("times", times);
say(`load ${times}`);
"""
        with Run(self, self.shell, page) as run:
            run.saw('load 1')
            handle = run.shown()[0][2]
            for times in (1, 2, 3):
                run.end_helper('renderer')
                back = run.wait('shell.rendererGone', times, kind='renderProcessExited', reason='terminated',
                                exitCode='0x00000001', action='reload') and run.wait('page.replaced', times)
                # A page that loads into a new renderer has the same session.
                self.case(f'renderer ended, time {times}: the page comes back', run, back and run.saw(f'load {times + 1}'))
            self.case('in the same window', run, run.windows()[0][2] == handle)
            run.end_helper('renderer')
            gone = run.wait('shell.rendererGone', action='none')
            code, _ = run.ended()
            self.case('a fourth time the shell ends, for the guardian to start it anew', run, gone and code == 1
                      and run.failure() == 'the main window: it has lost its page again and again')
        page += 'if (me === "main") void ask("shell.openWindow", { kind: "other", params: {} });\n'
        with Run(self, self.shell, page) as run:
            gone = True
            for times in (1, 2, 3, 4):
                gone = gone and run.saw(f'load {times}', window='w2')
                # The renderer of the main window is the older one.
                run.end_helper('renderer', run.youngest_renderer())
                gone = gone and run.wait('shell.rendererGone', times, windowId='w2')
            closed = gone and run.wait('window.closed', window='w2')
            self.case('another window that loses its renderer as often is closed, and the main window stays', run,
                      closed and len(run.windows()) == 1 and run.process.poll() is None)
        # The script never ends, so the page never loads, and the window never comes on the screen.
        with Run(self, self.shell, 'for (;;);\n') as run:
            seen = set()
            for times in (1, 2, 3, 4):
                until = time.monotonic() + LIMIT
                while not run.helpers('renderer') - seen and time.monotonic() < until:
                    time.sleep(0.05)
                seen |= run.helpers('renderer')
                run.end_helper('renderer')
                run.wait('shell.rendererGone', times)
            code, _ = run.ended()
            failed = run.wait('shell.failed', limit=0, step='page')
            self.case('lost as often before the first page has loaded, it ends the shell', run, code == 1 and failed
                      and run.failure() == 'the main window: it has lost its page again and again')
        # A new word on each tick, since the shell tells each name of a page once, and at most 32 of them.
        page = """say("there");
let ticks = 0;
const ticking = setInterval(async () => {
  const tick = ++ticks;
  if (tick === 30) clearInterval(ticking);
  say(`tick ${tick} ${await clock()}`);
}, 1000);
"""
        with Run(self, self.shell, page) as run:
            run.saw('there')
            run.end_helper('gpu-process')
            gone = run.wait('shell.rendererGone', kind='gpuProcessExited', action='none')
            # The page ticks for much longer than the line of the lost process takes, so its next tick is one after that.
            # A page loaded again until then would have said its first words once more, after a page.replaced line.
            ticks = sum(run.count('page.messageDropped', **told(f'tick {tick} true')) for tick in range(1, 31))
            went_on = gone and run.saw(f'tick {ticks + 1} true')
            self.case('the GPU process ended: a line, and the page goes on', run, went_on
                      and run.count('page.replaced') == 0 and run.count('page.messageDropped', **told('there')) == 1)
            # Electron gives every helper the name of its service; main passes it on, and a name only when there is one.
            names = gone[0] if gone else {}
            print(f"  the GPU process's line: serviceName {names.get('serviceName')!r}, name {names.get('name')!r}")
            self.case("the GPU process's line names its service", run, isinstance(names.get('serviceName'), str)
                      and names['serviceName'] != '' and names.get('name', 'absent') != '')

    def windows_and_core(self):
        page = """(async () => {
  if (me === "main") {
    const { result } = await ask("shell.openWindow", { kind: "second", params: { text: "a & b" } });
    say(`opened ${result.windowId} ${typeof result.ownerToken}`);
    say(`refused ${(await ask("shell.openWindow", { kind: "no such kind!", params: {} })).error.data.code}`);
  } else {
    say(`shows ${here.get("kind")} ${here.get("params")}`);
    const first = !sessionStorage.getItem("been");
    sessionStorage.setItem("been", "1");
    if (first) return location.reload();
    const { result } = await ask("transport.command", { seq: 1, op: "play" });
    say(`accepted ${result?.accepted}`);
  }
})();
"""
        with Run(self, self.shell, page) as run:
            run.start_core(self)
            self.case('a page opens a window', run, run.saw('opened w2 string') and run.wait('window.opened', window='w2')
                      and run.saw('shows second {"text":"a & b"}', window='w2'))
            self.case('a wrong kind of window is refused', run, run.saw('refused IPC_FRAME_MALFORMED'))
            self.case('a page that loads itself again is a new one', run,
                      run.wait('page.replaced', view='w2:1', reason='navigation'))
            self.case('core answers the page that asked', run, run.saw('accepted true', window='w2'))
            self.case('a notification of core reaches both windows', run,
                      run.saw('transport.stateChanged playing') and run.saw('transport.stateChanged playing', window='w2'))
            run.core.kill()
            run.core.wait()
            lost = run.wait('core.lost')
            self.case('core ends: the counts, then the loss', run, lost and 'longestDelayMs' in lost[0]
                      and [line['evt'] for line in run.lines if line['evt'] in ('link.stats', 'core.lost')]
                      == ['link.stats', 'core.lost'])
            run.start_core(self)
            self.case('a new core is found', run, run.wait('core.connected', 2))
            with contextlib.ExitStack() as stack:
                # Opened while they run, so that a pid that the system gives again cannot stand for one of them.
                helpers = [stack.enter_context(opened(pid, 0x00100000)) for pid in run.helpers()]  # SYNCHRONIZE
                run.close_window(1)
                code, events = run.ended()
                until = time.monotonic() + 5
                left = [handle for handle in helpers if kernel.WaitForSingleObject(
                    handle, int(max(0.0, until - time.monotonic()) * 1000)) != 0]
                print(f'  helpers: {len(helpers)}, of them still there 5 s after main: {len(left)}')
            self.case('the main window closes everything', run, code == 0 and events[-4:]
                      == ['link.stats', 'core.closed', 'window.closed', 'window.closed'] and helpers and not left)

    def busy_page(self):
        """A page that sends without a pause must not stop the others. Its messages pile up in front of main."""
        page = """(async () => {
  if (me === "main") {
    await ask("shell.openWindow", { kind: "second", params: {} });
    await later(1000);
    const text = JSON.stringify({ jsonrpc: "2.0", method: "settings.changed", params: { text: "x".repeat(1000) } });
    for (let count = 0; count < 200000; count++) shell.send(text);
    say("sent");
    say(`clock ${await clock()}`);
  } else {
    let longest = 0;
    for (let count = 0; count < 100; count++) {
      const asked = performance.now();
      await clock();
      longest = Math.max(longest, performance.now() - asked);
      await later(50);
    }
    say(`longest ${Math.ceil(longest)}`);
    say("measured");
  }
})();
"""
        with Run(self, self.shell, page) as run:
            run.wait('window.opened', 2)
            sizes, done = [private_bytes(run.process.pid)], threading.Event()

            def sample():
                while not done.wait(0.1):
                    sizes.append(private_bytes(run.process.pid))
            sampler = threading.Thread(target=sample, daemon=True)
            sampler.start()
            start = time.monotonic()
            answered = run.saw('clock true', limit=60)
            took = time.monotonic() - start
            done.set()
            sampler.join()
            # The page says also which notifications it got, so its number is not the first thing that it says.
            run.saw('measured', limit=30, window='w2')
            said = [re.search(r' longest (\d+)$', line['f']['error']['englishDetail']) for line in list(run.lines)
                    if matches(line, 'page.messageDropped', {'view': 'w2:1'})]
            longest = next((int(found.group(1)) for found in said if found), None)
            grown = (max(sizes) - sizes[0]) >> 20
            # Main drops each of them with a line of its own, since a settings.changed without its key is malformed. The
            # page asks for the clock behind them, so once it is answered, main has taken them all.
            taken = run.count('page.messageDropped', view='main:1', error={
                'code': 'IPC_FRAME_MALFORMED', 'params': {'component': 'ui'},
                'englishDetail': 'missing or null required field key'})
            print(f'  private bytes of main: {sizes[0] >> 20} MiB before, {max(sizes) >> 20} MiB at most; main answered '
                  f'after {took:.1f} s and took {taken} messages; the other window waited at most {longest} ms')
            # Measured with the brake: 29 ms and 55 MiB; without it 6273 ms and 587 MiB (docs/dev/shell-electron.md).
            # Main answered after 12 s.
            self.case('200000 messages in a row: every page is answered', run, answered and longest is not None)
            self.case('main takes each of them once', run, taken == 200000)
            # About five times the 12 s measured, so that a machine busy with other work does not turn it red.
            self.case('main has taken them within 60 s', run, answered and took <= 60)
            self.case('the other window waits at most 500 ms for an answer', run, longest is not None and longest <= 500)
            self.case('main grows by at most 300 MiB', run, answered and grown <= 300)

    def hidden_page(self):
        """A window is hidden until its page has loaded. With idle priority the page would wait on a busy machine."""
        with Run(self, self.shell, 'say("there");\n') as run:
            seen, until = set(), time.monotonic() + LIMIT
            while not run.count('window.shown') and time.monotonic() < until:
                seen |= {priority(pid) for pid in run.helpers('renderer')} - {0}
            print(f'  priority classes of the renderers while the window was hidden: {sorted(map(hex, seen))}')
            self.case('a page that is not shown yet has normal priority', run, seen == {0x20})

    def second_shell(self):
        with Run(self, self.shell, 'say("there");\n') as first:
            first.saw('there')
            with Run(self, self.shell, 'say("there");\n') as second:
                tried = second.wait('shell.engineBusy', count=4)
                self.case('a second shell waits for the data folder of the first', second,
                          tried and not second.count('shell.engineMade') and second.process.poll() is None)
                first.close_window()
                self.case('the first one goes on until it is closed', first, first.ended()[0] == 0)
                self.case('then the second one opens its window', second, second.saw('there') and second.shown())
                second.close_window()
                self.case('and it is closed as any other', second, second.ended()[0] == 0)

    def signed_out(self):
        """What Windows sends each window when the user signs out."""
        with Run(self, self.shell, 'say("there");\n') as run:
            run.start_core(self)
            run.wait('core.connected')
            agreed = run.shown() and run.sign_out()
            code, events = run.ended()
            self.case('a sign-out ends the shell in order', run, agreed and code == 0
                      and events[-2:] == ['link.stats', 'core.closed'] and 'window.closed' not in events)

    def faults(self):
        def preload(condition):
            return lambda text: f'if ({condition}) throw new Error("broken at {FILE}");\n{text}'
        broken = self.variant('preload', 'preload.cjs', preload('true'))
        with Run(self, broken, '') as run:
            code, events = run.ended()
            self.case('a preload that fails ends the shell', run, code == 1 and events[-1] == 'shell.failed'
                      and run.failure() == 'preload: Error: broken at [path]')
        opens = 'if (me === "main") setTimeout(() => ask("shell.openWindow", { kind: "second", params: {} }), 1500);\n'
        broken = self.variant('preload-second', 'preload.cjs', preload('location.search.includes("window=w2")'))
        with Run(self, broken, opens) as run:
            run.start_core(self)
            lost = run.wait('window.lost', window='w2')
            self.case('in a later window it costs that window alone, and the main window hears of it', run,
                      lost and lost[0]['error']['englishDetail'] == 'window: preload: Error: broken at [path]'
                      and run.wait('window.closed', window='w2') and run.saw('shell.windowLost ')
                      and len(run.windows()) == 1 and run.process.poll() is None)
            run.close_window()
            code, events = run.ended()
            self.case('and the shell ends as usual afterwards', run, code == 0 and 'shell.failed' not in events)
        for name, fault in (('timer', f'throw new Error("late: {FILE}")'),
                            ('promise', f'Promise.reject(new Error("late: {FILE}"))')):
            changed = self.variant(f'late-{name}', change=lambda text, fault=fault:
                                   f'{text}\nsetTimeout(() => {{ {fault}; }}, 4000);\n')
            with Run(self, changed, '') as run:
                run.start_core(self)
                code, events = run.ended()
                panic = run.wait('shell.panic', limit=0)
                self.case(f'a late fault in a {name} ends the shell', run, code == 1 and 'core.connected' in events
                          and events[-2:] == ['shell.panic', 'link.stats'] and panic
                          and panic[0]['message'] == 'Error: late: [path]' and 'main.cjs:' in str(panic[0]['location']))

        # Electron hands a fault of an ipcMain.handle handler to the page; main must end all the same.
        def handler(text):
            found = 'const label = windows.labelOf(sender);'
            assert text.count(found) == 1, 'the handler of the pages is not where it was'
            return text.replace(found, f'throw new Error("in the handler: {FILE}");\n{found}')
        changed = self.variant('fault-in-handler', change=handler)
        with Run(self, changed, 'say("there");\n') as run:
            run.start_core(self)
            code, events = run.ended()
            panic = run.wait('shell.panic', limit=0)
            self.case('a fault in the handler of the pages ends the shell', run, code == 1 and panic
                      and panic[0]['message'] == 'Error: in the handler: [path]' and 'main.cjs:' in str(panic[0]['location']))

        # A fault of the link's own code, in the connection's reading once it is up: the link fails for good, and the
        # shell keeps its windows, as shell A does.
        def in_the_link(text):
            found = 'this.#events.push(...this.#endpoint.feed(chunk));'
            assert text.count(found) == 1, 'the connection does not read its chunks where it did'
            return text.replace(found, f'if (this.#state === "up") throw new Error("in the link: {FILE}");\n{found}')
        # Core's answer to the first request is the first chunk after the hello, unless core sent another before. A
        # request that the link has taken is answered with its failure; one after it is not sent.
        page = """(async () => {
  const failed = "not sent: the shell's link to core failed";
  let detail;
  for (let seq = 1; seq <= 40 && detail !== failed; seq++) {
    detail = (await ask("transport.command", { seq, op: "play" })).error?.data?.englishDetail ?? "answered";
    if (detail !== failed) await later(250);
  }
  say(`then ${detail}`);
  say(`clock ${await clock()}`);
})();
"""
        changed = self.variant('fault-in-link', change=in_the_link)
        with Run(self, changed, page) as run:
            run.start_core(self)
            failed = run.wait('core.linkFailed')
            self.case('a fault of the link fails the link and says where', run, failed
                      and failed[0]['message'] == 'Error: in the link: [path]'
                      and 'main.cjs:' in str(failed[0]['location']))
            not_sent = "then not sent: the shell's link to core failed"
            self.case("then a page's request is not sent", run, run.saw(not_sent))
            self.case('and the main window still answers', run, run.saw('clock true'))
            run.close_window()
            code, events = run.ended()
            self.case('the shell keeps its windows until the main one is closed, and ends as without a fault', run,
                      code == 0 and events[-1] == 'window.closed' and 'shell.panic' not in events
                      and 'core.closed' not in events and events.count('link.stats') == 1
                      and events.count('core.linkFailed') == 1)

        # What the relay's handler throws is no fault of the link: it ends the shell as any other fault of main.
        def in_the_relay(text):
            found = 'return this.#act(this.#relay.onLink(now, event));'
            assert text.count(found) == 1, 'the hop does not hand the events of the link to the relay where it did'
            return text.replace(found, f'if (event.kind === "up") throw new Error("in the relay: {FILE}");\n{found}')
        changed = self.variant('fault-in-relay', change=in_the_relay)
        with Run(self, changed, 'say("there");\n') as run:
            run.start_core(self)
            code, events = run.ended()
            panic = run.wait('shell.panic', limit=0)
            self.case("a fault in the relay's handler of the link ends the shell", run, code == 1
                      and events[-2:] == ['shell.panic', 'link.stats'] and 'core.linkFailed' not in events and panic
                      and panic[0]['message'] == 'Error: in the relay: [path]'
                      and 'main.cjs:' in str(panic[0]['location']))

    def ends_while_loading(self):
        """The shell ends with its own exit code also while files are on their way to a page: Electron passes their bytes on
        in native code. Buffers of JavaScript would be freed at the end while a thread of the engine still copies them
        (electron/electron#55988)."""
        # Electron makes a Node stream of each body that it does not pass on itself, and this shell writes a line then. With
        # one variable it has no preload script, and with the other it answers with a new Response.
        watch = '''{
  const { Readable } = require("node:stream");
  const { fromWeb } = Readable;
  Readable.fromWeb = (...body) => {
    process.stdout.write('{"evt":"test.bodyInJavaScript","f":{}}\\n');
    return fromWeb(...body);
  };
}
'''

        def changed(text):
            preload, answer = '"preload.cjs"', 'headers.set("cache-control", "no-store");\n\treturn found;'
            assert text.count(preload) == 1, 'the preload script is not named where it was'
            assert text.count(answer) == 1, 'the answer for a file is not given where it was'
            text = text.replace(preload, 'process.env.UTAI_NO_PRELOAD ? "absent.cjs" : "preload.cjs"')
            return watch + text.replace(answer, answer.replace(
                'found;', 'process.env.UTAI_NEW_RESPONSE ? new Response(found.body, { headers }) : found;'))
        watched, new_response = self.variant('watched', change=changed), {'UTAI_NEW_RESPONSE': '1'}
        ui = watched / 'app/0.0.0/ui'
        ui.mkdir(exist_ok=True)
        (ui / 'large.js').write_bytes(b'/*' + b'x' * (32 << 20) + b'*/')
        page = """void (async () => {
  const { length } = await (await fetch("large.js")).text();
  say(`length ${length}`);
})();
"""
        # The page itself, its style, its script and the large file.
        for name, variables, expected in (('the bytes of a file never come to JavaScript', {}, 0),
                                          ('those of a response that main makes do', new_response, 4)):
            with Run(self, watched, page, **variables) as run:
                there = run.saw(f'length {(32 << 20) + 4}')
                bodies = run.count('test.bodyInJavaScript')
                print(f'  bodies in JavaScript: {bodies}')
                self.case(name, run, there and bodies == expected)
        # Loads files again and again, keeps nothing of them, and says so once the first piece is there. They are small: with
        # the bytes in JavaScript 17 of 60 closes and sign-outs crashed so, and 3 of 60 with files of 32 MiB. Without a
        # preload script it does not come so far, and the shell ends while this script itself is on its way, so it is long.
        page = """const drain = async (name) => {
  for (;;) {
    const reader = (await fetch(name)).body.getReader();
    while (!(await reader.read()).done);
  }
};
for (let count = 0; count < 4; count++) void drain(count % 2 ? "page.js" : "style.css");
void (async () => {
  await (await fetch("page.js")).body.getReader().read();
  say("a piece");
})();
""" + f'/*{"x" * (300 << 10)}*/\n'
        # The thread that copies has to wait for its turn while main ends, so all of the shell shares one processor.
        for times in range(1, 5):
            for name, end in (('the user closes the window', Run.close_window), ('Windows signs out', Run.sign_out)):
                with one_processor():
                    run = Run(self, self.shell, page)
                with run:
                    if run.shown() and run.saw('a piece'):
                        end(run)
                        code, _ = run.ended()
                    else:
                        code = None
                    self.case(f'{name} while files load, time {times}: exit code 0', run, code == 0)
            with one_processor():
                run = Run(self, watched, page, UTAI_NO_PRELOAD='1')
            with run:
                code, _ = run.ended()
                failed = run.wait('shell.failed', limit=0)
                self.case(f'the preload script fails while files load, time {times}: the exit code of the log', run,
                          code == 1 and failed and int(failed[0]['exitCode'], 16) == code)
        # About every third one of these ends is a crash, so this many without one mean that Electron has changed.
        for times in range(1, 31):
            with one_processor():
                run = Run(self, watched, page, UTAI_NO_PRELOAD='1', **new_response)
            with run:
                code, _ = run.ended()
            if code != 1:
                break
        print(f'  with the bytes in JavaScript: end {times} had the exit code {"none" if code is None else hex(code)}')
        self.case('with the bytes in JavaScript the shell crashes at such an end', run, code == 0xc0000005)

    def sandbox(self):
        unguarded = self.variant('window-without-sandbox', change=lambda text: text.replace('sandbox: true', 'sandbox: false'))
        alone = self.variant('no-sandbox', change=lambda text: text.replace('sandbox: true', 'sandbox: false')
                             .replace('electron.app.enableSandbox();', ''))
        for root, name, sandboxed in ((unguarded, 'a window that forgets its sandbox has one', True),
                                      (alone, 'without enableSandbox it has none', False)):
            with Run(self, root, 'say("there");\n') as run:
                run.saw('there')
                line = next((line for line in children(run.process.pid) if '--type=renderer' in line), '')
                self.case(name, run, bool(line) and ('--no-sandbox' not in line) == sandboxed)


def run_parts(args):
    checks = WindowChecks(args)
    parts = [checks.pages, checks.guards, checks.blank, checks.broken_off, checks.network, checks.sound,
             checks.lost_processes, checks.windows_and_core, checks.busy_page, checks.hidden_page, checks.second_shell,
             checks.signed_out, checks.faults, checks.ends_while_loading, checks.sandbox]
    for part in parts:
        if args.only is None or part.__name__ in args.only.split(','):
            part()
    print(f'electron windows: {checks.count} cases, {checks.failed} failed')
    return 1 if checks.failed else 0


def main():
    description = parser(__doc__)
    description.add_argument('--programs', type=Path, required=True, help='a cargo build with stand-in-core.exe')
    description.add_argument('--only', help='run the parts with these names, with commas between them')
    description.add_argument('--report', type=Path, help='where the report goes (default: WORK.txt)')
    description.add_argument(HIDDEN, action='store_true', dest='hidden', help='used by the script itself')
    args = description.parse_args()
    report = args.report or args.work.with_name(f'{args.work.name}.txt')
    if not args.hidden:
        end_children_with_this_process()
        code = on_hidden_desktop([sys.executable, '-I', '-B', '-X', 'utf8', __file__, *sys.argv[1:], HIDDEN])
        print(report.read_text(encoding='utf-8'), end='')
        return code
    with open(report, 'w', encoding='utf-8', buffering=1) as file, contextlib.redirect_stdout(file), \
            contextlib.redirect_stderr(file):
        try:
            return run_parts(args)
        except (Exception, SystemExit):
            traceback.print_exc()
            return 2


if __name__ == '__main__':
    sys.exit(main())
