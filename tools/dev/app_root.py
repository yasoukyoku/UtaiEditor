# SPDX-License-Identifier: GPL-3.0-or-later
"""Assemble an app root for a development run of shell A (docs/dev/shell.md).

OUT gets app/<version>/{utai-ui.exe, webview2/, ui/}. The runtime is hard-linked when OUT is on its volume and copied
otherwise; the program and the pages are copied. Everything under OUT/app/<version> is replaced, the rest of OUT (the
user data of the runtime among it) is kept.
"""
import argparse
import os
import shutil
import sys
import tomllib
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]


def link_or_copy(source, target):
    try:
        os.link(source, target)
    except OSError:
        shutil.copy2(source, target)


def assemble(out, program, runtime, ui):
    for needed in (program, runtime / 'msedgewebview2.exe', ui / 'index.html'):
        if not needed.is_file():
            raise SystemExit(f'app root: {needed} is missing')
    version = tomllib.loads((REPO / 'Cargo.toml').read_text(encoding='utf-8'))['workspace']['package']['version']
    folder = out / 'app' / version
    if folder.exists():
        shutil.rmtree(folder)
    folder.mkdir(parents=True)
    shutil.copy2(program, folder / 'utai-ui.exe')
    shutil.copytree(ui, folder / 'ui')
    shutil.copytree(runtime, folder / 'webview2', copy_function=link_or_copy)
    return folder


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--out', type=Path, required=True, help='the app root to write')
    parser.add_argument('--program', type=Path, required=True, help='utai-ui.exe of a cargo build')
    parser.add_argument('--runtime', type=Path, required=True, help='the unpacked WebView2 Fixed Version folder')
    parser.add_argument('--ui', type=Path, required=True, help='a build of the UI or of the slice test page')
    args = parser.parse_args()
    folder = assemble(args.out.resolve(), args.program.resolve(), args.runtime.resolve(), args.ui.resolve())
    files = sum(1 for path in folder.rglob('*') if path.is_file())
    print(f'app root: {files} files in app/{folder.name}')
    return 0


if __name__ == '__main__':
    sys.exit(main())
