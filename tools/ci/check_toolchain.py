"""Assert pinned Rust tools and record the native Windows toolchain."""
import os
import re
import shutil
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, command, parser, read, run, toml


def native_versions(root):
    versions = {'msvc_toolset': os.environ.get('VCToolsVersion', '').strip(' /\\'),
                'windows_sdk': os.environ.get('WindowsSDKVersion', '').strip(' /\\')}
    notes = []
    if os.name != 'nt':
        return versions, ['native Windows toolchain detection is unavailable on this platform']
    if not versions['msvc_toolset']:
        executable = shutil.which('vswhere.exe')
        if not executable:
            candidate = Path(os.environ.get('ProgramFiles(x86)', '')) / 'Microsoft Visual Studio/Installer/vswhere.exe'
            if candidate.is_file():
                executable = str(candidate)
        if executable:
            try:
                result = command([executable, '-latest', '-products', '*', '-requires',
                                  'Microsoft.VisualStudio.Component.VC.Tools.x86.x64', '-property', 'installationPath'], root)
                if result.stdout.strip():
                    versions['msvc_toolset'] = read(Path(result.stdout.strip()) /
                        'VC/Auxiliary/Build/Microsoft.VCToolsVersion.default.txt').strip()
            except CouldNotRun as exc:
                notes.append(str(exc))
        else:
            notes.append('MSVC detection: vswhere.exe was not found')
    if not versions['windows_sdk']:
        import winreg
        try:
            with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r'SOFTWARE\Microsoft\Windows Kits\Installed Roots',
                                0, winreg.KEY_READ | winreg.KEY_WOW64_32KEY) as key:
                location = Path(winreg.QueryValueEx(key, 'KitsRoot10')[0])
            found = [p.name for p in (location / 'Include').iterdir()
                     if p.is_dir() and re.fullmatch(r'\d+(?:\.\d+){3}', p.name)]
            if found:
                versions['windows_sdk'] = max(found, key=lambda value: tuple(map(int, value.split('.'))))
        except OSError as exc:
            notes.append(f'Windows SDK detection: {exc.strerror} (winerror={exc.winerror})')
    return versions, notes


def check(root):
    report = Report('toolchain')
    for name in ('RUSTUP_TOOLCHAIN', 'RUSTC_BOOTSTRAP'):
        if name in os.environ:
            report.add('environment', 1, 'TOOLCHAIN_OVERRIDE', f'{name} must be unset')
    pin = toml(root / 'rust-toolchain.toml')['toolchain']['channel']
    for tool in ('rustc', 'cargo'):
        result = command([tool, '-V'], root)
        found = result.stdout.strip().split()
        if len(found) < 2 or found[1] != pin:
            report.add('rust-toolchain.toml', 1, 'TOOLCHAIN_VERSION', f'{tool} does not match the pinned channel {pin}')
        else:
            print(f'{tool}: {found[1]}')
    pins = toml(root / 'tools/ci/toolchain-pins.toml')
    versions, notes = native_versions(root)
    for note in notes:
        print('toolchain: note: ' + note)
    for key in ('msvc_toolset', 'windows_sdk'):
        detected = versions[key]
        print(f'{key}: {detected or "undetected"}; pin: {pins[key]}')
        if pins[key] == 'unpinned':
            print(f'toolchain: note: {key} is unpinned; no version comparison is enforced')
        elif not detected or detected != pins[key]:
            report.add('tools/ci/toolchain-pins.toml', 1, 'TOOLCHAIN_NATIVE', f'{key} differs from its pin or was not detected')
    return report


if __name__ == '__main__':
    def main():
        return check(parser(__doc__).parse_args().root.resolve()).finish()
    raise SystemExit(run(main))
