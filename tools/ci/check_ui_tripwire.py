"""Every UI window entry and worker imports the runtime tripwire first (UI lint rule 11).

Window entries are the module scripts of the HTML pages under ui/ (the top-level ui/tests excepted); a page may hold
no other script. The standard library parser does not model every rule of HTML (svg and math content, CDATA
sections), so a page fails when its raw text holds more script tags than the parser saw (a comment that mentions one
included; a tag name ends at white space, / or >, so a custom element such as <script-view> is not one), and when it
holds a CDATA section or a processing instruction.

Workers are found in every source under ui/ except ui/tests and the Node tooling: `new Worker(new URL("...",
import.meta.url))`, the same for SharedWorker, and every quoted module specifier (quotes or backticks) whose query
holds a worker or sharedworker parameter, which Vite turns into a worker. A specifier that cannot be resolved to a
tracked file, a template with a substitution among them, is a finding. The ESLint rule utai/worker-form allows only
the constructor form above and plain `?worker` and `?sharedworker` imports; importScripts() is a finding here. The
scan reads the raw text, comments included, so that no misread comment or string can hide a worker; a worker named in
a comment is checked too. A specifier does not span lines, as in Vite, and a quote that closes one string may open
the next, so that a string compared just before a worker import cannot hide it.

Specifiers resolve in Vite's order (the file itself, then the extensions .mjs .js .mts .ts .jsx .tsx .json, then the
same as index files of a folder); a specifier that more than one tracked file could satisfy is a finding.

An entry's first statement must be the tripwire import itself, `import "<specifier of ui/src/tripwire/index.ts>";`,
with nothing but white space and comments before it; a type-only import before it is a finding too. An entry module
must not use import.meta at all: Vite moves the imports of an eager import.meta.glob above the module's own imports,
so the globbed modules would run before the tripwire, and it accepts the glob call in spellings that no simple pattern
catches (comments, parentheses, escapes). The check looks for import . meta across white space and comments; meta
cannot be written with escapes. Each comment in that gap is matched once and never split again, so that a long run of
slashes or empty comments cannot make the search take exponential time.
"""
from html.parser import HTMLParser
import re
import sys
from pathlib import Path, PurePosixPath
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import Report, files, parser, read, run

UI = PurePosixPath('ui')
TRIPWIRE = PurePosixPath('ui/src/tripwire/index.ts')
SOURCE_SUFFIXES = ('.ts', '.tsx', '.mts', '.cts', '.js', '.jsx', '.mjs', '.cjs')
# Vite's default resolve.extensions, tried after the exact file, then as index files of a folder.
EXTENSIONS = ('.mjs', '.js', '.mts', '.ts', '.jsx', '.tsx', '.json')
RESOLVE_SUFFIXES = ('', *EXTENSIONS, *(f'/index{extension}' for extension in EXTENSIONS))
# Node tooling of the UI package (the TOOLING list of ui/eslint.config.js, tests aside): there `new Worker` would be
# node:worker_threads, not a UI worker.
TOOLING_FILES = {PurePosixPath('ui/eslint.config.js'), PurePosixPath('ui/stylelint.config.js'),
                 PurePosixPath('ui/vite.config.ts')}
TOOLING_FOLDERS = (('ui', 'lint'), ('ui', 'scripts'))

SIDE_EFFECT_IMPORT = re.compile(r'import\s*(?P<q>[\'"])(?P<spec>[^\'"\n]+)(?P=q)')
# White space and comments; atomic and possessive (Python 3.11+), so that a failed match never splits a comment again.
GAP = r'(?>\s|/\*[\s\S]*?\*/|//[^\n]*+)*+'
IMPORT_META = re.compile(rf'\bimport{GAP}\.{GAP}meta\b')
WORKER_NEW = re.compile(r'\bnew\s+(?P<kind>Shared)?Worker\s*\(')
WORKER_URL = re.compile(r'\s*new\s+URL\s*\(\s*(?P<q>[\'"])(?P<spec>[^\'"]+)(?P=q)\s*,\s*import\.meta\.url\s*\)')
# A quoted specifier with a query, on one line; Vite makes a worker of it when a query parameter is exactly worker or
# sharedworker (its test is (?:\?|&)(worker|sharedworker)(?:&|$)). The closing quote is not consumed: a quote that
# closes one string (`mode === "on" ? import("./w.ts?worker")`) can still open the next.
QUOTED_QUERY = re.compile(r'(?P<q>[\'"`])(?P<spec>[^\'"`?\n]*)\?(?P<query>[^\'"`\n]*)(?=(?P=q))')
WORKER_PARAMETERS = {'worker', 'sharedworker'}
IMPORT_SCRIPTS = re.compile(r'\bimportScripts\s*\(')
# A tag name ends at white space, / or >; <script-view> is a custom element.
RAW_SCRIPT = re.compile(r'<script(?=[\t\n\f\r />])', re.IGNORECASE)


def line_of(text, index):
    return text.count('\n', 0, index) + 1


def resolve(base, spec, tracked):
    """Resolve a relative or root-relative module specifier to the tracked paths it could name, in Vite's order."""
    if spec.startswith('/'):
        target = UI / spec.lstrip('/')
    elif spec.startswith(('./', '../')):
        target = base.parent / spec
    else:
        return []
    parts = []
    for part in target.parts:
        if part == '..':
            if not parts:
                return []
            parts.pop()
        elif part != '.':
            parts.append(part)
    if not parts:
        return []
    target = PurePosixPath(*parts)
    if target in tracked:
        return [target]
    return [PurePosixPath(str(target) + suffix) for suffix in RESOLVE_SUFFIXES[1:]
            if PurePosixPath(str(target) + suffix) in tracked]


def resolve_one(report, base, line, spec, tracked, what):
    """The one tracked file a specifier names, or None after reporting why not."""
    found = resolve(base, spec, tracked) if '${' not in spec else []
    if not found:
        report.add(base, line, 'TRIPWIRE_UNRESOLVED', f'cannot find the {what} {spec}')
        return None
    if len(found) > 1:
        report.add(base, line, 'TRIPWIRE_AMBIGUOUS', f'the {what} {spec} could be any of '
                   f'{", ".join(p.as_posix() for p in found)}; name the file')
        return None
    return found[0]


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
    else:
        found = resolve(path, spec, tracked)
        if found != [TRIPWIRE]:
            named = ', '.join(p.as_posix() for p in found) or 'no tracked file'
            report.add(path, line_of(text, position), 'TRIPWIRE_NOT_FIRST',
                       f'{kind}: the first import is {spec} ({named}), not the tripwire module ({TRIPWIRE}) alone')
    for match in IMPORT_META.finditer(text):
        report.add(path, line_of(text, match.start()), 'TRIPWIRE_IMPORT_META',
                   f'{kind} uses import.meta; Vite moves the imports of an eager import.meta.glob above the tripwire '
                   'import, so import.meta belongs in a module that the entry imports')


class ScriptParser(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.scripts = []
        self.unparsed = []

    def handle_starttag(self, tag, attrs):
        if tag == 'script':
            # Browsers keep the first of repeated attributes.
            values = {}
            for name, value in attrs:
                values.setdefault(name.lower(), value or '')
            self.scripts.append((self.getpos()[0], values))

    def unknown_decl(self, data):
        self.unparsed.append((self.getpos()[0], 'a CDATA section or another declaration'))

    def handle_pi(self, data):
        self.unparsed.append((self.getpos()[0], 'a processing instruction'))


def worker_source(path):
    if path.suffix not in SOURCE_SUFFIXES or path in TOOLING_FILES:
        return False
    return not any(path.parts[:len(folder)] == folder for folder in TOOLING_FOLDERS)


def check(root):
    report = Report('ui-tripwire')
    tracked = {PurePosixPath(p.as_posix()) for p in files(root)}
    ui_files = sorted(p for p in tracked if p.parts[:1] == ('ui',) and p.parts[1:2] != ('tests',))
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
        text = read(root / path)
        page = ScriptParser()
        page.feed(text)
        page.close()
        for line, what in page.unparsed:
            report.add(path, line, 'TRIPWIRE_PARSE', f'the page holds {what}, which this check cannot read as browsers do')
        raw = len(RAW_SCRIPT.findall(text))
        if raw != len(page.scripts):
            report.add(path, 1, 'TRIPWIRE_PARSE', f'the page holds {raw} <script> tags but the parser saw '
                       f'{len(page.scripts)} (inside svg or math content, or in a comment); browsers may run them')
        for line, attrs in page.scripts:
            src = attrs.get('src', '')
            if attrs.get('type', '').lower() != 'module' or not src:
                report.add(path, line, 'TRIPWIRE_SCRIPT', 'every script of a window page is a module entry with src')
                continue
            target = resolve_one(report, path, line, src, tracked, 'entry module')
            if target is None:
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
            if url is None:
                report.add(path, line_of(text, match.start()), 'TRIPWIRE_UNRESOLVED',
                           f'{kind} source must be new URL("./relative-path", import.meta.url) naming a file of this tree')
                continue
            target = resolve_one(report, path, line_of(text, match.start()), url.group('spec'), tracked, f'{kind} module')
            if target is None:
                continue
            entry(target, kind)
            workers += 1
        for match in QUOTED_QUERY.finditer(text):
            if not WORKER_PARAMETERS & set(match.group('query').split('&')):
                continue
            target = resolve_one(report, path, line_of(text, match.start()), match.group('spec'), tracked, 'worker module')
            if target is None:
                continue
            entry(target, 'worker')
            workers += 1
    print(f'ui-tripwire: checked {entries} window entries and {workers} workers')
    return report


def main():
    return check(parser(__doc__).parse_args().root.resolve()).finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
