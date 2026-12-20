# SPDX-License-Identifier: GPL-3.0-or-later
"""Assemble shell B: Electron with our code, name, icon and fuses (docs/dev/shell-electron.md).

OUT, a folder that does not exist yet, gets the files of Electron's release archive with utai-ui.exe in place of
electron.exe, our scripts in resources/app.asar, and the Node-API module of crates/utai-pipe-node (MODULE, the
utai_pipe_node.dll that cargo builds) as resources/utai-pipe.node, whose SHA-256 the archive holds in native.json. The
archive must be the one whose SHA-256 the installed package "electron" names; the lock file of shell/electron pins that
package. Nothing is downloaded. The same input gives the same bytes.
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
# Where the module lies in OUT; scripts/pack.js hashes it there, and main loads it from there.
MODULE = 'resources/utai-pipe.node'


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


def module_fault(module):
    """Why MODULE cannot be the pipe module, or None. Only its form is looked at: a Windows DLL for x64. Another DLL
    of that form passes here and is refused at the shell's start, which finds the functions of ours missing."""
    if not module.is_file():
        return 'is not a file'
    data = module.read_bytes()
    header = int.from_bytes(data[0x3C:0x40], 'little') if data[:2] == b'MZ' and len(data) >= 0x40 else -1
    if header < 0 or data[header:header + 4] != b'PE\0\0' or len(data) < header + 24:
        return 'is not a Windows DLL'
    machine = int.from_bytes(data[header + 4:header + 6], 'little')
    characteristics = int.from_bytes(data[header + 22:header + 24], 'little')
    if machine != 0x8664 or not characteristics & 0x2000:  # IMAGE_FILE_MACHINE_AMD64, IMAGE_FILE_DLL
        return 'is not a Windows DLL for x64'
    return None


def assemble(archive, package, build, out, module):
    # First: a program without its module could not open core's pipe.
    fault = module_fault(module)
    if fault:
        raise SystemExit(f'electron package: the module {module} {fault}')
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
    shutil.copyfile(module, out / MODULE)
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
    parser.add_argument('--module', type=Path, required=True,
                        help='utai_pipe_node.dll, the Node-API module that cargo builds from crates/utai-pipe-node')
    parser.add_argument('--out', type=Path, required=True, help='the folder to write; it must not exist')
    args = parser.parse_args()
    assemble(args.electron.resolve(), args.package.resolve(), args.build.resolve(), args.out.resolve(),
             args.module.resolve())
    return 0


if __name__ == '__main__':
    sys.exit(main())
