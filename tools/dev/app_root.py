# SPDX-License-Identifier: GPL-3.0-or-later
"""Assemble an app root for a development run of the guardian, core, audio and shell A (docs/dev/shell.md).

OUT gets UtaiEditor.exe, the guardian, and app/<version>/ with utai-core.exe, audio.exe, utai-ui.exe, webview2/, ui/ and
plan.json, the launch plan that starts the three in this order. The runtime is hard-linked when OUT is on its volume and
copied otherwise; the programs and the pages are copied. Everything under OUT/app/<version> is replaced, the rest of OUT
(logs and the user data of the runtime among it) is kept. Hard-linked files share one access list with the unpacked
runtime and with every other root linked to it, so to see the guardian give a new runtime access, use another volume.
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
# Role, program, and whether it connects to the guardian's pipe: the shell connects only to core so far.
CHILDREN = (('core', 'utai-core.exe', True), ('audio', 'audio.exe', True), ('shell', 'utai-ui.exe', False))


def link_or_copy(source, target):
    try:
        os.link(source, target)
    except OSError:
        shutil.copy2(source, target)


def launch_plan(folder):
    return {'children': [{'role': role, 'instance': role, 'exe': f'{folder}/{program}', 'connects': connects}
                         for role, program, connects in CHILDREN]}


def assemble(out, programs, runtime, ui):
    names = [GUARDIAN, *(program for _, program, _ in CHILDREN)]
    for needed in (*(programs / name for name in names), runtime / 'msedgewebview2.exe', ui / 'index.html'):
        if not needed.is_file():
            raise SystemExit(f'app root: {needed} is missing')
    version = tomllib.loads((REPO / 'Cargo.toml').read_text(encoding='utf-8'))['workspace']['package']['version']
    folder = out / 'app' / version
    out.mkdir(parents=True, exist_ok=True)
    # First, because it fails while the guardian of this root still runs; nothing has been removed then.
    shutil.copy2(programs / GUARDIAN, out / GUARDIAN)
    if folder.exists():
        shutil.rmtree(folder)
    folder.mkdir(parents=True)
    for _, program, _ in CHILDREN:
        shutil.copy2(programs / program, folder / program)
    shutil.copytree(ui, folder / 'ui')
    shutil.copytree(runtime, folder / 'webview2', copy_function=link_or_copy)
    plan = json.dumps(launch_plan(f'app/{version}'), indent=2) + '\n'
    (folder / 'plan.json').write_text(plan, encoding='utf-8', newline='\n')
    return folder


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--out', type=Path, required=True, help='the app root to write')
    parser.add_argument('--programs', type=Path, required=True, help='a cargo build with the four programs')
    parser.add_argument('--runtime', type=Path, required=True, help='the unpacked WebView2 Fixed Version folder')
    parser.add_argument('--ui', type=Path, required=True, help='a build of the UI or of the slice test page')
    args = parser.parse_args()
    folder = assemble(args.out.resolve(), args.programs.resolve(), args.runtime.resolve(), args.ui.resolve())
    files = sum(1 for path in folder.rglob('*') if path.is_file())
    print(f'app root: {GUARDIAN} and {files} files in app/{folder.name}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
