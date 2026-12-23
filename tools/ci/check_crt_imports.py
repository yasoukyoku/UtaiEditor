"""Find imports of Visual C++ runtime DLLs, which a clean Windows lacks, in Windows programs (docs/dev/building.md).

The shipped Rust programs link the C startup files and the VC runtime statically and the Universal CRT, a part of
Windows, dynamically (ADR-0025). This check reads the import table and the delay-load import table of each program
(PE32 or PE32+) and reports there, in any case, the debug Universal CRT ucrtbased.dll and every DLL of a Visual C++
runtime: a family name (vcruntime, msvcp, msvcr, msvcrt, msvcm, concrt, vccorlib, vcamp, mfc, mfcm, mfcmifc or atl)
followed by a version and any suffix, or vcomp followed by a version and any suffix, and vcomp.dll and vcompd.dll,
which have no version. DLLs of that form that belong to Windows are not reported: names ending in _win (its own C++
library) or _clr0400 (the runtimes of the .NET Framework), and msvcp60.dll, mfc42.dll and mfc42u.dll, as found in
System32 of clean Windows 10 and 11 installations. --programs names the folder of a cargo build and checks the
programs that tools/dev/app_root.py calls GUARDIAN, CORE, AUDIO and SHELL (in a cargo build, SHELL is shell A);
further files can be named after it. The one called GUARDIAN may also have no library of a window in its import table,
only in its delay-load import table (docs/dev/report-window.md). A missing file or one that is not a whole PE image is
an operational error. It reads the tables only, so it does not see a DLL that a program loads by name at run time.
"""
import ast
import itertools
import re
import struct
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, parser, read, run

APP_ROOT = 'tools/dev/app_root.py'
# The names that APP_ROOT gives the shipped programs. The check reads their values there, so it keeps no list of its own.
PROGRAMS = ('GUARDIAN', 'CORE', 'AUDIO', 'SHELL')
# A DLL of a Visual C++ runtime, of the Redistributable or older: a family name, a version and any suffix. The OpenMP
# runtime of Visual C++ 2005 has no version (vcomp.dll, vcompd.dll).
RUNTIME = re.compile(r'(vcruntime|msvcp|msvcrt?|msvcm|concrt|vccorlib|vcamp|mfcm?|mfcmifc|atl)\d+[a-z0-9_]*\.dll'
                     r'|vcomp(\d+[a-z0-9_]*|d)?\.dll')
# DLLs of the same form that belong to Windows, as found in System32 of clean Windows 10 and 11 installations: its own
# C++ library (msvcp_win.dll has no version and passes anyway), the runtimes of the .NET Framework, and the Visual
# C++ 6 runtimes that Windows still carries. msvcrt20.dll, msvcrt40.dll, mfc40.dll and mfc40u.dll are only in
# SysWOW64, which a 64-bit program does not load from, so they are reported.
WINDOWS_OWN = re.compile(r'.*_(win|clr0400)\.dll|msvcp60\.dll|mfc42u?\.dll')
DEBUG_UCRT = 'ucrtbased.dll'
# The libraries of a window. The guardian may only load them late, so that it runs without them until it shows its report
# window, and says in its log that one is missing (docs/dev/report-window.md).
OF_A_WINDOW = {'user32.dll', 'gdi32.dll', 'comctl32.dll', 'shell32.dll', 'dwmapi.dll', 'uxtheme.dll', 'ole32.dll',
               'oleacc.dll'}
# Indexes of the two tables in the data directories of the optional header.
IMPORT, DELAY_IMPORT = 1, 13


class NotImage(Exception):
    """The bytes are not a whole PE image."""


def visual_cpp_runtime(name):
    name = name.lower()
    return name == DEBUG_UCRT or bool(RUNTIME.fullmatch(name)) and not WINDOWS_OWN.fullmatch(name)


def field(data, offset, form, part):
    if offset < 0 or offset + struct.calcsize(form) > len(data):
        raise NotImage(f'the file ends inside its {part}')
    return struct.unpack_from(form, data, offset)


def tables(data):
    """The format and the DLL names of the import table and of the delay-load import table, in their order."""
    if data[:2] != b'MZ':
        raise NotImage('it has no MZ header')
    (header,) = field(data, 0x3C, '<I', 'DOS header')
    if field(data, header, '<4s', 'PE signature') != (b'PE\0\0',):
        raise NotImage('it has no PE signature')
    _, count, _, _, _, optional_size, _ = field(data, header + 4, '<HHIIIHH', 'file header')
    optional = header + 24
    (magic,) = field(data, optional, '<H', 'optional header')
    if magic == 0x10B:
        kind, (image_base,), directories = 'PE32', field(data, optional + 28, '<I', 'optional header'), 92
    elif magic == 0x20B:
        kind, (image_base,), directories = 'PE32+', field(data, optional + 24, '<Q', 'optional header'), 108
    else:
        raise NotImage(f'its optional header has the unknown magic 0x{magic:X}')
    (headers_size,) = field(data, optional + 60, '<I', 'optional header')
    (entries,) = field(data, optional + directories, '<I', 'optional header')
    entries = min(entries, 16)
    if directories + 4 + 8 * entries > optional_size:
        raise NotImage('its optional header is shorter than its data directories')
    # VirtualSize, VirtualAddress, SizeOfRawData and PointerToRawData of each section.
    sections = [field(data, optional + optional_size + 40 * number + 8, '<IIII', 'section table')
                for number in range(count)]

    def offset(rva, what):
        for virtual_size, address, raw_size, raw in sections:
            if address <= rva < address + max(virtual_size, raw_size):
                if rva - address >= raw_size:
                    raise NotImage(f'{what} lies outside the file data of its section')
                return raw + rva - address
        if 0 <= rva < headers_size:
            return rva
        raise NotImage(f'{what} lies in no section')

    def name(rva, part):
        start = offset(rva, f'a DLL name of its {part}')
        end = data.find(b'\0', start)
        if end < 0:
            raise NotImage(f'the file ends inside a DLL name of its {part}')
        return data[start:end].decode('ascii', 'backslashreplace')

    def descriptors(index, form, name_field, part):
        if index >= entries:
            return
        (table,) = field(data, optional + directories + 4 + 8 * index, '<I', 'optional header')
        if not table:
            return
        size = struct.calcsize(form)
        # The table ends with a descriptor that names no DLL.
        for number in itertools.count():
            descriptor = field(data, offset(table + size * number, f'its {part}'), form, part)
            if not descriptor[name_field]:
                return
            yield descriptor

    imported = [name(entry[3], 'import table') for entry in descriptors(IMPORT, '<5I', 3, 'import table')]
    # Bit 0 of the attributes of a delay-load descriptor marks a name given by its RVA; old linkers wrote its address.
    delayed = [name(entry[1] if entry[0] & 1 else entry[1] - image_base, 'delay-load import table')
               for entry in descriptors(DELAY_IMPORT, '<8I', 1, 'delay-load import table')]
    return kind, imported, delayed


def program_names(root):
    """The file names of the shipped programs, as tools/dev/app_root.py assigns them."""
    try:
        module = ast.parse(read(root / APP_ROOT))
    except SyntaxError as exc:
        raise CouldNotRun(f'cannot parse {APP_ROOT}: {exc.msg}') from exc
    assigned = {target.id: node.value.value for node in module.body if isinstance(node, ast.Assign)
                and isinstance(node.value, ast.Constant) and isinstance(node.value.value, str)
                for target in node.targets if isinstance(target, ast.Name)}
    missing = [name for name in PROGRAMS if name not in assigned]
    if missing:
        raise CouldNotRun(f'{APP_ROOT} assigns no file name to {", ".join(missing)}')
    return [assigned[name] for name in PROGRAMS]


def check(programs, guardian=None):
    """Check each (shown name, path) pair. The program with the shown name guardian may import no library of a window."""
    report = Report('crt-imports')
    for shown, path in programs:
        try:
            data = Path(path).read_bytes()
        except FileNotFoundError:
            report.error(f'{shown} is missing')
            continue
        except OSError as exc:
            report.error(f'cannot read {shown}: {exc.strerror}')
            continue
        try:
            kind, imported, delayed = tables(data)
        except NotImage as exc:
            report.error(f'{shown} is not a whole Windows program: {exc}')
            continue
        print(f'{shown}: {kind}; imports {", ".join(imported) or "nothing"}; '
              f'delay-loads {", ".join(delayed) or "nothing"}')
        for code, verb, dlls in (('CRT_IMPORT', 'imports', imported), ('CRT_DELAY_IMPORT', 'delay-loads', delayed)):
            for dll in dlls:
                if visual_cpp_runtime(dll):
                    report.add(shown, 1, code, f'{verb} {dll}, a Visual C++ runtime DLL that a clean Windows lacks; '
                                               'link the C runtime as docs/dev/building.md says')
        for dll in imported if shown == guardian else ():
            if dll.lower() in OF_A_WINDOW:
                report.add(shown, 1, 'WINDOW_IMPORT', f'imports {dll}, a library of its report window that it has to '
                                                      'load late; name it in crates/utai-guardian/build.rs')
    return report


def main():
    ap = parser(__doc__.splitlines()[0])
    ap.add_argument('--programs', type=Path,
                    help='the folder of a cargo build; checks the programs that tools/dev/app_root.py names')
    ap.add_argument('files', nargs='*', type=Path, help='further programs or DLLs to check')
    args = ap.parse_args()
    if args.programs is None and not args.files:
        ap.error('name a --programs folder, files, or both')
    names = program_names(args.root.resolve()) if args.programs else []
    programs = [(name, args.programs / name) for name in names] + [(str(path), path) for path in args.files]
    return check(programs, names[0] if names else None).finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
