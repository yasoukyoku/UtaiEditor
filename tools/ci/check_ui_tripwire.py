"""Every UI window entry and worker imports the runtime tripwire first (UI lint rule 11).

Window entries are the module scripts of the HTML pages under ui/ (tests and fixtures excepted); a page may hold
no other script. Workers are found in the UI sources, every non-test source under ui/ except the Node tooling:
`new Worker(new URL("...", import.meta.url))`, the same for SharedWorker, and Vite's `?worker` and `?sharedworker`
imports. The ESLint rule utai/worker-form makes that constructor form the only way UI code may start a worker;
importScripts() is a finding here. The scan reads the raw text, comments included, so that no misread comment or
string can hide a worker; a worker named in a comment is checked too.

An entry's first statement must be the tripwire import itself, `import "<specifier of ui/src/tripwire/index.ts>";`,
with nothing but white space and comments before it; a type-only import before it is a finding too. An entry module
must not use import.meta.glob: Vite moves the imports of an eager glob above the module's own imports, so the
globbed modules would run before the tripwire.
"""
from html.parser import HTMLParser
import re
import sys
from pathlib import Path, PurePosixPath
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import Report, exempt_test, files, parser, read, run

UI = PurePosixPath('ui')
TRIPWIRE = PurePosixPath('ui/src/tripwire/index.ts')
SOURCE_SUFFIXES = ('.ts', '.tsx', '.mts', '.cts', '.js', '.jsx', '.mjs', '.cjs')
RESOLVE_SUFFIXES = ('', '.ts', '.tsx', '.mts', '.js', '.jsx', '.mjs', '/index.ts', '/index.tsx', '/index.js')
# Node tooling of the UI package (the TOOLING list of ui/eslint.config.js, tests aside): there `new Worker` would be
# node:worker_threads, not a UI worker.
TOOLING_FILES = {PurePosixPath('ui/eslint.config.js'), PurePosixPath('ui/stylelint.config.js'),
                 PurePosixPath('ui/vite.config.ts')}
TOOLING_FOLDERS = (('ui', 'lint'), ('ui', 'scripts'))

SIDE_EFFECT_IMPORT = re.compile(r'import\s*(?P<q>[\'"])(?P<spec>[^\'"\n]+)(?P=q)')
GLOB = re.compile(r'\bimport\s*\.\s*meta\s*\.\s*glob\b')
WORKER_NEW = re.compile(r'\bnew\s+(?P<kind>Shared)?Worker\s*\(')
WORKER_URL = re.compile(r'\s*new\s+URL\s*\(\s*(?P<q>[\'"])(?P<spec>[^\'"]+)(?P=q)\s*,\s*import\.meta\.url\s*\)')
WORKER_IMPORT = re.compile(r'(?P<q>[\'"])(?P<spec>[^\'"?]+)\?(?:shared)?worker\b[^\'"]*(?P=q)')
IMPORT_SCRIPTS = re.compile(r'\bimportScripts\s*\(')


def line_of(text, index):
    return text.count('\n', 0, index) + 1


def resolve(base, spec, tracked):
    """Resolve a relative or root-relative module specifier to a tracked path, or None."""
    if spec.startswith('/'):
        target = UI / spec.lstrip('/')
    elif spec.startswith(('./', '../')):
        target = base.parent / spec
    else:
        return None
    parts = []
    for part in target.parts:
        if part == '..':
            if not parts:
                return None
            parts.pop()
        elif part != '.':
            parts.append(part)
    target = PurePosixPath(*parts)
    for suffix in RESOLVE_SUFFIXES:
        candidate = PurePosixPath(str(target) + suffix)
        if candidate in tracked:
            return candidate
    return None


def first_statement(text):
    """Skip white space and comments at the start of a module. Returns (specifier, index) when the first statement
    is a side-effect import, else (None, index of the first other text)."""
    i, n = 0, len(text)
    if text.startswith('﻿'):
        i = 1
    while i < n:
        if text[i].isspace():
            i += 1
        elif text.startswith('//', i):
            j = text.find('\n', i)
            i = n if j < 0 else j + 1
        elif text.startswith('/*', i):
            j = text.find('*/', i + 2)
            if j < 0:
                return None, i
            i = j + 2
        else:
            break
    match = SIDE_EFFECT_IMPORT.match(text, i)
    return (match.group('spec'), i) if match else (None, i)


def check_entry(report, root, path, tracked, kind):
    text = read(root / path)
    spec, position = first_statement(text)
    if spec is None:
        report.add(path, line_of(text, position), 'TRIPWIRE_NOT_FIRST',
                   f'{kind}: the first statement must be `import "<specifier>";` of the tripwire module ({TRIPWIRE}), '
                   'with only white space and comments before it')
    elif resolve(path, spec, tracked) != TRIPWIRE:
        report.add(path, line_of(text, position), 'TRIPWIRE_NOT_FIRST',
                   f'{kind}: the first import is {spec}, not the tripwire module ({TRIPWIRE})')
    for match in GLOB.finditer(text):
        report.add(path, line_of(text, match.start()), 'TRIPWIRE_GLOB',
                   f'{kind} uses import.meta.glob; Vite moves the imports of an eager glob above the tripwire import, '
                   'so a glob belongs in a module that the entry imports')


class ScriptParser(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.scripts = []

    def handle_starttag(self, tag, attrs):
        if tag == 'script':
            # Browsers keep the first of repeated attributes.
            values = {}
            for name, value in attrs:
                values.setdefault(name.lower(), value or '')
            self.scripts.append((self.getpos()[0], values))


def worker_source(path):
    if path.suffix not in SOURCE_SUFFIXES or path in TOOLING_FILES:
        return False
    return not any(path.parts[:len(folder)] == folder for folder in TOOLING_FOLDERS)


def check(root):
    report = Report('ui-tripwire')
    tracked = {PurePosixPath(p.as_posix()) for p in files(root)}
    ui_files = sorted(p for p in tracked if p.parts[:1] == ('ui',) and not exempt_test(Path(p)))
    if TRIPWIRE not in tracked and any(p.suffix in ('.html', *SOURCE_SUFFIXES) for p in ui_files):
        report.add(TRIPWIRE.as_posix(), 1, 'TRIPWIRE_MISSING', 'the tripwire module is missing')
    checked = set()

    def entry(target, kind):
        if target not in checked:
            checked.add(target)
            check_entry(report, root, target, tracked, kind)

    entries = 0
    for path in ui_files:
        if path.suffix.lower() not in ('.html', '.htm'):
            continue
        page = ScriptParser()
        page.feed(read(root / path))
        page.close()
        for line, attrs in page.scripts:
            src = attrs.get('src', '')
            if attrs.get('type', '').lower() != 'module' or not src:
                report.add(path, line, 'TRIPWIRE_SCRIPT', 'every script of a window page is a module entry with src')
                continue
            target = resolve(path, src, tracked)
            if target is None:
                report.add(path, line, 'TRIPWIRE_UNRESOLVED', f'cannot find the entry module {src}')
                continue
            entry(target, 'window entry')
            entries += 1
    workers = 0
    for path in ui_files:
        if not worker_source(path):
            continue
        text = read(root / path)
        for match in IMPORT_SCRIPTS.finditer(text):
            report.add(path, line_of(text, match.start()), 'TRIPWIRE_IMPORT_SCRIPTS', 'importScripts() bypasses the tripwire check')
        for match in WORKER_NEW.finditer(text):
            kind = 'shared worker' if match.group('kind') else 'worker'
            url = WORKER_URL.match(text, match.end())
            target = resolve(path, url.group('spec'), tracked) if url else None
            if target is None:
                report.add(path, line_of(text, match.start()), 'TRIPWIRE_UNRESOLVED',
                           f'{kind} source must be new URL("./relative-path", import.meta.url) naming a file of this tree')
                continue
            entry(target, kind)
            workers += 1
        for match in WORKER_IMPORT.finditer(text):
            target = resolve(path, match.group('spec'), tracked)
            if target is None:
                report.add(path, line_of(text, match.start()), 'TRIPWIRE_UNRESOLVED', f'cannot find the worker module {match.group("spec")}')
                continue
            entry(target, 'worker')
            workers += 1
    print(f'ui-tripwire: checked {entries} window entries and {workers} workers')
    return report


def main():
    return check(parser(__doc__).parse_args().root.resolve()).finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
