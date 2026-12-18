# SPDX-License-Identifier: GPL-3.0-or-later
"""Assemble shell B: Electron with our code, name, icon and fuses (docs/dev/shell-electron.md).

OUT, a folder that does not exist yet, gets the files of Electron's release archive with utai-ui.exe in place of
electron.exe and our scripts in resources/app.asar. The archive must be the one whose SHA-256 the installed package
"electron" names; the lock file of shell/electron pins that package. Nothing is downloaded. The same input gives the same
bytes.
"""
import argparse
import hashlib
import json
import shutil
import subprocess
import sys
import zipfile
from pathlib import Path, PureWindowsPath

# The page that Electron shows without an app, and the module that lists itself in the registry of the user to write
# dumps of crashes that the crash handler misses. Electron runs without both.
LEFT_OUT = ('resources/default_app.asar', 'electron_wer.dll')
# Shell A's icon, from the repository of this script: the copy of shell/electron that run_shell_electron.py installs has
# nothing beside it.
ICON = Path(__file__).resolve().parents[2] / 'shell/tauri/icons/icon.ico'


def check_archive(archive, package):
    version = json.loads((package / 'package.json').read_text(encoding='utf-8'))['devDependencies']['electron']
    checksums = json.loads((package / 'node_modules/electron/checksums.json').read_text(encoding='utf-8'))
    name = f'electron-v{version}-win32-x64.zip'
    with open(archive, 'rb') as file:
        found = hashlib.file_digest(file, 'sha256').hexdigest()
    if found != checksums[name]:
        raise SystemExit(f'electron package: {archive.name} is not {name}; its SHA-256 is {found}')


def unpack(archive, out):
    """Refuse every name that would leave OUT before anything is written; zipfile would only drop such parts."""
    with zipfile.ZipFile(archive) as file:
        for name in file.namelist():
            path = PureWindowsPath(name)
            # A drive, a root, or a part that Windows reads as the folder above: it drops trailing dots and spaces.
            if path.anchor or any(not part.rstrip('. ') for part in path.parts):
                raise SystemExit(f'electron package: {archive.name} holds {name!r}, which leaves the folder')
        file.extractall(out)


def assemble(archive, package, build, out):
    check_archive(archive, package)
    if out.exists():
        raise SystemExit(f'electron package: {out} exists already')
    node = shutil.which('node')
    if node is None:
        raise SystemExit('electron package: node is not on PATH')
    unpack(archive, out)
    for name in LEFT_OUT:
        # An archive without one of them is not laid out as this script knows it.
        (out / name).unlink()
    packed = subprocess.run([node, package / 'scripts/pack.js', build, out, ICON], stdin=subprocess.DEVNULL,
                            capture_output=True, text=True, encoding='utf-8', errors='replace')
    print(packed.stdout + packed.stderr, end='', flush=True)
    if packed.returncode:
        raise SystemExit('electron package: the program could not be packed; see the output above')


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--electron', type=Path, required=True, help="Electron's release archive for win32-x64")
    parser.add_argument('--package', type=Path, required=True, help='shell/electron with its packages installed')
    parser.add_argument('--build', type=Path, required=True, help='the folder with main.cjs and preload.cjs')
    parser.add_argument('--out', type=Path, required=True, help='the folder to write; it must not exist')
    args = parser.parse_args()
    assemble(args.electron.resolve(), args.package.resolve(), args.build.resolve(), args.out.resolve())
    return 0


if __name__ == '__main__':
    sys.exit(main())
