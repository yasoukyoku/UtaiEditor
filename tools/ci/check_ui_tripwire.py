"""Every UI window entry and worker imports the runtime tripwire first (UI lint rule 11).

Window entries are the module scripts of the HTML pages under ui/ (tests and fixtures excepted); a page may hold
no other script. Workers are found in the UI sources: `new Worker(new URL('...', import.meta.url))`, the same for
SharedWorker, and Vite's `?worker` and `?sharedworker` imports. A worker constructed in any other way cannot be
checked and is a finding, as is importScripts(). In each entry the first import or re-export that is evaluated
(type-only declarations are erased and do not count) must load ui/src/tripwire/index.ts.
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

STATIC_IMPORT = re.compile(
    r'(?m)^[ \t]*(?:'
    r'import\s*(?P<itype>type\s+)?(?:[\w$*{}\s,]+?\s*from\s*)?(?P<iq>[\'"])(?P<ispec>[^\'"]+)(?P=iq)'
    r'|export\s*(?P<etype>type\s+)?(?:\*(?:\s*as\s+[\w$]+)?|\{[^}]*\})\s*from\s*(?P<eq>[\'"])(?P<espec>[^\'"]+)(?P=eq))')
WORKER_NEW = re.compile(r'\bnew\s+(?P<kind>Shared)?Worker\s*\(')
WORKER_URL = re.compile(r'\s*new\s+URL\s*\(\s*(?P<q>[\'"])(?P<spec>[^\'"]+)(?P=q)\s*,\s*import\.meta\.url\s*\)')
WORKER_IMPORT = re.compile(r'(?P<q>[\'"])(?P<spec>[^\'"?]+)\?(?:shared)?worker\b[^\'"]*(?P=q)')
IMPORT_SCRIPTS = re.compile(r'\bimportScripts\s*\(')


def strip_comments(text):
    """Blank out comments, keeping strings, template literals and line numbers."""
    out = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c in '\'"`':
            j = i + 1
            while j < n and text[j] != c:
                j += 2 if text[j] == '\\' else 1
            out.append(text[i:j + 1])
            i = j + 1
        elif text.startswith('//', i):
            j = text.find('\n', i)
            j = n if j < 0 else j
            out.append(' ' * (j - i))
            i = j
        elif text.startswith('/*', i):
            j = text.find('*/', i + 2)
            j = n if j < 0 else j + 2
            out.append(''.join(ch if ch == '\n' else ' ' for ch in text[i:j]))
            i = j
        else:
            out.append(c)
            i += 1
    return ''.join(out)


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


def first_import(text):
    for match in STATIC_IMPORT.finditer(text):
        if match.group('itype') or match.group('etype'):
            continue
        return match.group('ispec') or match.group('espec'), match.start()
    return None, None


def check_entry(report, root, path, tracked, kind):
    text = strip_comments(read(root / path))
    spec, position = first_import(text)
    if spec is None:
        report.add(path, 1, 'TRIPWIRE_NOT_FIRST', f'{kind} imports nothing; its first import must be the tripwire')
    elif resolve(path, spec, tracked) != TRIPWIRE:
        report.add(path, line_of(text, position), 'TRIPWIRE_NOT_FIRST',
                   f'{kind}: the first import is {spec}, not the tripwire module ({TRIPWIRE})')


class ScriptParser(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.scripts = []

    def handle_starttag(self, tag, attrs):
        if tag == 'script':
            self.scripts.append((self.getpos()[0], {name.lower(): (value or '') for name, value in attrs}))


def check(root):
    report = Report('ui-tripwire')
    tracked = {PurePosixPath(p.as_posix()) for p in files(root)}
    ui_files = sorted(p for p in tracked if p.parts[:1] == ('ui',) and not exempt_test(Path(p)))
    if TRIPWIRE not in tracked and any(p.suffix in ('.html', *SOURCE_SUFFIXES) for p in ui_files):
        report.add(TRIPWIRE.as_posix(), 1, 'TRIPWIRE_MISSING', 'the tripwire module is missing')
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
            check_entry(report, root, target, tracked, 'window entry')
            entries += 1
    workers = 0
    for path in ui_files:
        if path.suffix not in SOURCE_SUFFIXES or path.parts[:2] != ('ui', 'src'):
            continue
        text = strip_comments(read(root / path))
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
            check_entry(report, root, target, tracked, kind)
            workers += 1
        for match in WORKER_IMPORT.finditer(text):
            target = resolve(path, match.group('spec'), tracked)
            if target is None:
                report.add(path, line_of(text, match.start()), 'TRIPWIRE_UNRESOLVED', f'cannot find the worker module {match.group("spec")}')
                continue
            check_entry(report, root, target, tracked, 'worker')
            workers += 1
    print(f'ui-tripwire: checked {entries} window entries and {workers} workers')
    return report


def main():
    return check(parser(__doc__).parse_args().root.resolve()).finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
