import contextlib
import io
import os
import struct
import sys
import unittest
from pathlib import Path
from support import CheckTest, ROOT
from check_crt_imports import NotImage, check, program_names, tables

sys.path.insert(0, str(ROOT / 'tools/dev'))
import app_root

# The one section lies at another place in memory than in the file, so a table is found only through the section table.
SECTION_RVA, SECTION_FILE = 0x2000, 0x400
IMAGE_BASE = {True: 0x140000000, False: 0x400000}
# Where the RVA of the import table stands in a PE32+ image: optional header, its data directories, entry 1.
PLUS_IMPORT_DIRECTORY = 0x40 + 24 + 112 + 8
RUNTIMES = ('vcruntime140.dll', 'vcruntime140_1.dll', 'vcruntime140d.dll', 'vcruntime140_1d.dll',
            'vcruntime140_threads.dll', 'msvcp140.dll', 'msvcp140_1.dll', 'msvcp140_2.dll', 'msvcp140_atomic_wait.dll',
            'msvcp140_codecvt_ids.dll', 'msvcp140d.dll', 'msvcp120.dll', 'concrt140.dll', 'concrt140d.dll',
            'vccorlib140.dll', 'vccorlib140d.dll', 'vcomp140.dll', 'vcomp140d.dll', 'vcomp120.dll', 'ucrtbased.dll',
            'msvcr120.dll', 'msvcr100d.dll', 'msvcp71.dll', 'vcamp140.dll', 'mfc140u.dll', 'mfcm140.dll', 'mfc140d.dll',
            'msvcrt40.dll', 'msvcrt20.dll', 'msvcm90.dll', 'mfcmifc80.dll', 'atl100.dll', 'ATL80.dll', 'vcomp.dll',
            'vcompd.dll', 'mfc40u.dll')
# DLLs of Windows, as found in System32 of clean Windows 10 and 11 installations, the Universal CRT among them, and
# vcompanion.dll, a made-up name that only starts like a runtime, so never a finding.
WINDOWS = ('KERNEL32.dll', 'ntdll.dll', 'ucrtbase.dll', 'msvcrt.dll', 'api-ms-win-crt-runtime-l1-1-0.dll',
           'api-ms-win-crt-heap-l1-1-0.dll', 'api-ms-win-core-synch-l1-2-0.dll', 'bcryptprimitives.dll', 'USER32.dll',
           'ws2_32.dll', 'msvcp_win.dll', 'msvcp110_win.dll', 'MSVCP_WIN.dll', 'msvcr100_clr0400.dll', 'msvcp60.dll',
           'mfc42.dll', 'mfc42u.dll', 'vcompanion.dll', 'mfcore.dll', 'atl.dll', 'atlthunk.dll')


def image(imports=(), delayed=(), *, plus=True, addresses=False):
    """A Windows program whose one section holds its import table, its delay-load import table and the DLL names.
    With addresses, the delay-load descriptors name their DLLs by address, as old linkers wrote them."""
    import_size = 20 * (len(imports) + 1) if imports else 0
    delay_size = 32 * (len(delayed) + 1) if delayed else 0
    strings = bytearray()

    def place(dll):
        rva = SECTION_RVA + import_size + delay_size + len(strings)
        strings.extend(dll.encode('ascii') + b'\0')
        return rva

    body = bytearray()
    for dll in imports:
        rva = place(dll)
        body += struct.pack('<5I', 0, 0, 0, rva, rva)
    body += bytes(20 if imports else 0)
    for dll in delayed:
        rva = place(dll)
        name = rva + IMAGE_BASE[plus] if addresses else rva
        body += struct.pack('<8I', 0 if addresses else 1, name, rva, rva, rva, 0, 0, 0)
    body += bytes(32 if delayed else 0)
    body += strings or b'\0'
    size = len(body)
    body += bytes(-size % 0x200)
    directories = [(0, 0)] * 16
    if imports:
        directories[1] = (SECTION_RVA, import_size)
    if delayed:
        directories[13] = (SECTION_RVA + import_size, delay_size)
    image_size = SECTION_RVA + size + (-size % 0x1000)
    start = struct.pack('<HBBIIIII', 0x20B if plus else 0x10B, 14, 0, 0, len(body), 0, 0, SECTION_RVA)
    if plus:
        rest = struct.pack('<QIIHHHHHHIIIIHHQQQQII', IMAGE_BASE[plus], 0x1000, 0x200, 6, 0, 0, 0, 6, 0, 0, image_size,
                           SECTION_FILE, 0, 3, 0x8160, 0x100000, 0x1000, 0x100000, 0x1000, 0, 16)
    else:
        rest = struct.pack('<IIIIHHHHHHIIIIHHIIIIII', 0, IMAGE_BASE[plus], 0x1000, 0x200, 6, 0, 0, 0, 6, 0, 0,
                           image_size, SECTION_FILE, 0, 3, 0x8140, 0x100000, 0x1000, 0x100000, 0x1000, 0, 16)
    optional = start + rest + b''.join(struct.pack('<II', *entry) for entry in directories)
    header = struct.pack('<4sHHIIIHH', b'PE\0\0', 0x8664 if plus else 0x14C, 1, 0, 0, 0, len(optional),
                         0x22 if plus else 0x102)
    section = struct.pack('<8sIIIIIIHHI', b'.idata', size, SECTION_RVA, len(body), SECTION_FILE, 0, 0, 0, 0, 0xC0000040)
    dos = b'MZ' + bytes(0x3A) + struct.pack('<I', 0x40)
    headers = dos + header + optional + section
    return headers + bytes(SECTION_FILE - len(headers)) + body


class CrtImportTests(CheckTest):
    def report(self, *images):
        folder = self.scratch()
        programs = []
        for number, data in enumerate(images):
            (folder / f'program{number}.exe').write_bytes(data)
            programs.append((f'program{number}.exe', folder / f'program{number}.exe'))
        with contextlib.redirect_stdout(io.StringIO()):
            return check(programs)

    def findings(self, *images):
        report = self.report(*images)
        self.assertEqual(report.errors, [])
        return [(path, code, message.split(',')[0]) for path, _, code, message in report.findings]

    def test_an_imported_runtime_is_a_finding_in_both_formats(self):
        for plus, kind in ((True, 'PE32+'), (False, 'PE32')):
            with self.subTest(kind):
                data = image(('KERNEL32.dll', 'VCRUNTIME140.dll', 'ntdll.dll'), plus=plus)
                self.assertEqual(tables(data), (kind, ['KERNEL32.dll', 'VCRUNTIME140.dll', 'ntdll.dll'], []))
                self.assertEqual(self.findings(data), [('program0.exe', 'CRT_IMPORT', 'imports VCRUNTIME140.dll')])

    def test_a_delay_loaded_runtime_is_a_finding_in_both_formats(self):
        for plus, kind in ((True, 'PE32+'), (False, 'PE32')):
            with self.subTest(kind):
                data = image(('KERNEL32.dll',), ('USER32.dll', 'MSVCP140.dll'), plus=plus)
                self.assertEqual(tables(data), (kind, ['KERNEL32.dll'], ['USER32.dll', 'MSVCP140.dll']))
                self.assertEqual(self.findings(data),
                                 [('program0.exe', 'CRT_DELAY_IMPORT', 'delay-loads MSVCP140.dll')])

    def test_old_delay_descriptors_name_the_dll_by_its_address(self):
        data = image(delayed=('vcomp140.dll',), plus=False, addresses=True)
        self.assertEqual(tables(data), ('PE32', [], ['vcomp140.dll']))
        self.assertEqual(self.findings(data), [('program0.exe', 'CRT_DELAY_IMPORT', 'delay-loads vcomp140.dll')])

    def test_every_family_in_any_version_and_with_any_debug_suffix(self):
        found = self.findings(image(('KERNEL32.dll', *RUNTIMES)), image(delayed=RUNTIMES))
        self.assertEqual(found, [*(('program0.exe', 'CRT_IMPORT', 'imports ' + dll) for dll in RUNTIMES),
                                 *(('program1.exe', 'CRT_DELAY_IMPORT', 'delay-loads ' + dll) for dll in RUNTIMES)])

    def test_case_does_not_matter(self):
        mixed = ('VCRUNTIME140.DLL', 'MsVcP140.Dll', 'ConCRT140.dll', 'VCCORLIB140.DLL', 'VComp140.dll', 'UCRTBASED.DLL')
        found = self.findings(image(mixed, ('Vcruntime140_1.dll',)))
        self.assertEqual(found, [*(('program0.exe', 'CRT_IMPORT', 'imports ' + dll) for dll in mixed),
                                 ('program0.exe', 'CRT_DELAY_IMPORT', 'delay-loads Vcruntime140_1.dll')])

    def test_the_libraries_of_windows_pass(self):
        report = self.report(image(WINDOWS, WINDOWS), image(WINDOWS, WINDOWS, plus=False))
        self.assertEqual((report.findings, report.errors), ([], []))
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(report.finish(), 0)

    def test_a_program_without_imports_passes(self):
        for plus, kind in ((True, 'PE32+'), (False, 'PE32')):
            with self.subTest(kind):
                self.assertEqual(tables(image(plus=plus)), (kind, [], []))
                self.assertEqual(self.findings(image(plus=plus)), [])

    def test_a_file_that_is_not_a_whole_program_cannot_be_checked(self):
        whole = image(('KERNEL32.dll', 'VCRUNTIME140.dll'))
        outside = bytearray(whole)
        struct.pack_into('<I', outside, PLUS_IMPORT_DIRECTORY, 0x9000)
        magic = bytearray(whole)
        struct.pack_into('<H', magic, 0x40 + 24, 0x107)
        cases = {'text': b'not a program\n', 'empty': b'', 'no PE signature': b'MZ' + bytes(0x40),
                 'cut in the headers': whole[:0x60], 'cut in the import table': whole[:SECTION_FILE + 30],
                 'cut in a DLL name': whole[:whole.index(b'VCRUNTIME140') + 6],
                 'unknown magic': bytes(magic), 'table in no section': bytes(outside)}
        for case, data in cases.items():
            with self.subTest(case):
                with self.assertRaises(NotImage):
                    tables(data)
                report = self.report(data)
                self.assertEqual((report.findings, len(report.errors)), ([], 1))
                self.assertIn('program0.exe is not a whole Windows program', report.errors[0])
                with contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(report.finish(), 2)

    def test_a_missing_program_is_not_a_pass(self):
        folder = self.scratch()
        (folder / 'clean.exe').write_bytes(image(WINDOWS))
        with contextlib.redirect_stdout(io.StringIO()):
            report = check([('clean.exe', folder / 'clean.exe'), ('absent.exe', folder / 'absent.exe')])
            self.assertEqual((report.findings, report.errors), ([], ['absent.exe is missing']))
            self.assertEqual(report.finish(), 2)

    def test_the_command_line_reports_each_outcome(self):
        folder = self.scratch()
        (folder / 'clean.exe').write_bytes(image(WINDOWS))
        (folder / 'runtime.exe').write_bytes(image(('KERNEL32.dll', 'VCRUNTIME140.dll')))
        (folder / 'text.exe').write_bytes(b'not a program\n')
        for files, code, expected in (
                (['clean.exe'], 0, 'crt-imports: 0 findings, 0 operational errors; PASS'),
                (['clean.exe', 'runtime.exe'], 1, 'crt-imports: 1 findings, 0 operational errors; FAIL'),
                (['runtime.exe', 'text.exe'], 2, 'crt-imports: 1 findings, 1 operational errors; NOT RUN'),
                (['absent.exe'], 2, 'crt-imports: 0 findings, 1 operational errors; NOT RUN')):
            with self.subTest(files):
                result = self.cli('check_crt_imports.py', *(str(folder / name) for name in files))
                self.assertEqual(result.returncode, code, result.stdout + result.stderr)
                self.assertEqual(result.stdout.splitlines()[-1], expected)
        result = self.cli('check_crt_imports.py', str(folder / 'runtime.exe'))
        self.assertIn('runtime.exe:1: CRT_IMPORT imports VCRUNTIME140.dll', result.stdout)
        self.assertEqual(self.cli('check_crt_imports.py').returncode, 2)

    def test_programs_are_the_ones_that_app_root_names(self):
        names = [app_root.GUARDIAN, app_root.CORE, app_root.AUDIO, app_root.SHELL]
        self.assertEqual(program_names(ROOT), names)
        folder = self.scratch()
        for name in names:
            (folder / name).write_bytes(image(WINDOWS))
        # The guardian is the one that has no window until it needs one.
        window = ('Shell32.dll', 'USER32.dll')
        result = self.cli('check_crt_imports.py', '--programs', str(folder))
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual([line.split(', a library')[0] for line in result.stdout.splitlines() if 'WINDOW_IMPORT' in line],
                         [f'{app_root.GUARDIAN}:1: WINDOW_IMPORT imports USER32.dll'])
        (folder / app_root.GUARDIAN).write_bytes(image(('KERNEL32.dll',), window))
        result = self.cli('check_crt_imports.py', '--programs', str(folder))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual([line.split(':')[0] for line in result.stdout.splitlines()[:-1]], names)
        (folder / app_root.SHELL).unlink()
        result = self.cli('check_crt_imports.py', '--programs', str(folder))
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn(f'NOT_RUN {app_root.SHELL} is missing', result.stdout)

    def test_the_names_are_read_from_app_root_of_the_tree(self):
        root, folder = self.scratch(), self.scratch()
        (root / 'tools/dev').mkdir(parents=True)
        lines = ["GUARDIAN = 'g.exe'", "CORE = 'c.exe'", "AUDIO = 'a.exe'", "SHELL = 's.exe'"]
        (root / 'tools/dev/app_root.py').write_text('\n'.join(lines) + '\n', encoding='utf-8')
        for name in ('g.exe', 'c.exe', 'a.exe'):
            (folder / name).write_bytes(image(('KERNEL32.dll',)))
        (folder / 's.exe').write_bytes(image(('vcruntime140.dll',)))
        result = self.cli('check_crt_imports.py', '--programs', str(folder), root=root)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn('s.exe:1: CRT_IMPORT imports vcruntime140.dll', result.stdout)
        (root / 'tools/dev/app_root.py').write_text('\n'.join(lines[:3]) + '\n', encoding='utf-8')
        result = self.cli('check_crt_imports.py', '--programs', str(folder), root=root)
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn('NOT_RUN tools/dev/app_root.py assigns no file name to SHELL', result.stdout)

    @unittest.skipUnless(os.name == 'nt', 'the running Python is a Windows program only on Windows')
    def test_a_program_that_a_linker_made_can_be_read(self):
        kind, imported, _ = tables(Path(sys.executable).read_bytes())
        self.assertIn(kind, ('PE32', 'PE32+'))
        self.assertIn('kernel32.dll', [dll.lower() for dll in imported])
