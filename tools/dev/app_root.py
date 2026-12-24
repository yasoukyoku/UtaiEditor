# SPDX-License-Identifier: GPL-3.0-or-later
"""Assemble an app root for a development run of the guardian, core, audio and a shell (docs/dev/shell.md).

OUT gets UtaiEditor.exe, the guardian, and app/<version>/ with utai-core.exe, audio.exe, the shell, ui/ and plan.json,
the launch plan that starts the three in this order. The shell is utai-ui.exe with the runtime in webview2/ (shell A,
Tauri), or electron/ with utai-ui.exe in it, the folder that electron_package.py makes (shell B). This folder of the web
engine is hard-linked when OUT is on its volume and copied otherwise; the programs and the pages are copied. Everything
under OUT/app/<version> is replaced, the rest of OUT (logs and the user data of the web engine among it) is kept.
OUT/app/current.json names this version to the guardian (ADR-0018 item 15a). It is written last, so there is none while
the folder is not whole.
Hard-linked files share one access list with the unpacked runtime and with every other root linked to it, so to see the
guardian give shell A's runtime access, use another volume.

A shell that does not mute its windows is refused without --unmuted-control, and with it goes only into a folder OUT that
does not exist yet, so that no such shell lies where somebody expects another one. UNMUTED_FILE in OUT/app/<version> says
that it is one. Only a control of the drill kit needs it (docs/dev/drill-kit.md).

The drill kit reads the shell entry of plan.json. Its exe, args and stdout fields are an interface shared with the kit.
"""
import argparse
import json
import os
import shutil
import sys
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
GUARDIAN = 'UtaiEditor.exe'
CORE = 'utai-core.exe'
AUDIO = 'audio.exe'
SHELL = 'utai-ui.exe'
# The folder of the web engine in the program folder, and the files that show that it is the right one.
ENGINES = {'tauri': ('webview2', ('msedgewebview2.exe',)), 'electron': ('electron', (SHELL, 'resources/app.asar'))}
# The title of the windows that are not muted, which their program holds as it stands here, and the file that names them.
UNMUTED = 'UtaiEditor (unmuted control)'
UNMUTED_FILE = 'unmuted-control.txt'


def link_or_copy(source, target):
    try:
        os.link(source, target)
    except OSError:
        shutil.copy2(source, target)


def electron_major():
    package = json.loads((REPO / 'shell/electron/package.json').read_text(encoding='utf-8'))
    return package['devDependencies']['electron'].split('.')[0]


def launch_plan(folder, shell):
    def child(role, program, **more):
        return {'role': role, 'instance': role, 'exe': f'{folder}/{program}', 'connects': True, **more}
    # The sound and the interface come back by themselves.
    children = [child('core', CORE), child('audio', AUDIO, restart='onFailure')]
    # From a slow drive its window can take minutes without a fault (ADR-0030).
    comes_back = {'restart': 'onFailure', 'readyTimeoutMs': 300000}
    if shell == 'tauri':
        children.append(child('shell', SHELL, **comes_back))
    else:
        # Electron makes its data folder before any script of ours runs, so it has to be an argument. It is relative to
        # the app root, where the guardian starts every child. The shell has no access to files, so the guardian writes
        # its log.
        children.append(child('shell', f'electron/{SHELL}', **comes_back, stdout='jsonLines',
                              args=[f'--user-data-dir=webview/electron-{electron_major()}']))
    return {'children': children}


def assemble(out, programs, shell, runtime, ui, unmuted=False):
    copied = [CORE, AUDIO, *([SHELL] if shell == 'tauri' else [])]
    engine, parts = ENGINES[shell]
    for needed in (*(programs / name for name in (GUARDIAN, *copied)), *(runtime / part for part in parts),
                   ui / 'index.html'):
        if not needed.is_file():
            raise SystemExit(f'app root: {needed} is missing')
    code = programs / SHELL if shell == 'tauri' else runtime / 'resources/app.asar'
    if (UNMUTED.encode() in code.read_bytes()) != unmuted:
        raise SystemExit('app root: this shell mutes its windows, so it is not for --unmuted-control' if unmuted else
                         'app root: this shell does not mute its windows; only --unmuted-control takes it')
    if unmuted and out.exists():
        raise SystemExit(f'app root: {out} exists already; a shell that is not muted needs a folder of its own')
    version = tomllib.loads((REPO / 'Cargo.toml').read_text(encoding='utf-8'))['workspace']['package']['version']
    folder = out / 'app' / version
    out.mkdir(parents=True, exist_ok=True)
    # First, because it fails while the guardian of this root still runs; nothing has been removed then.
    shutil.copy2(programs / GUARDIAN, out / GUARDIAN)
    current = folder.with_name('current.json')
    current.unlink(missing_ok=True)
    if folder.exists():
        shutil.rmtree(folder)
    folder.mkdir(parents=True)
    if unmuted:
        # Before the shell, so that it never lies here without it, not even if this script ends early.
        (folder / UNMUTED_FILE).write_text('The windows of this shell can be heard.\n', encoding='utf-8', newline='\n')
    for program in copied:
        shutil.copy2(programs / program, folder / program)
    shutil.copytree(ui, folder / 'ui')
    shutil.copytree(runtime, folder / engine, copy_function=link_or_copy)
    plan = json.dumps(launch_plan(f'app/{version}', shell), indent=2) + '\n'
    (folder / 'plan.json').write_text(plan, encoding='utf-8', newline='\n')
    partial = current.with_name(f'{current.name}.utai-partial')
    partial.write_text(json.dumps({'version': version}) + '\n', encoding='utf-8', newline='\n')
    partial.replace(current)
    return folder


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--out', type=Path, required=True, help='the app root to write')
    parser.add_argument('--programs', type=Path, required=True, help='a cargo build with the programs')
    parser.add_argument('--shell', choices=ENGINES, default='tauri', help='which shell to lay down (default: tauri)')
    parser.add_argument('--runtime', type=Path, required=True,
                        help='the unpacked WebView2 Fixed Version folder, or the folder that electron_package.py made')
    parser.add_argument('--ui', type=Path, required=True, help='a build of the UI or of a test page')
    parser.add_argument('--unmuted-control', action='store_true',
                        help='take a shell that does not mute its windows, and nothing else')
    args = parser.parse_args()
    folder = assemble(args.out.resolve(), args.programs.resolve(), args.shell, args.runtime.resolve(), args.ui.resolve(),
                      args.unmuted_control)
    files = sum(1 for path in folder.rglob('*') if path.is_file())
    print(f'app root: {GUARDIAN} and {files} files in app/{folder.name}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
