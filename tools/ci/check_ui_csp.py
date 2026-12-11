"""Check the Content Security Policy of every UI window page (UI lint rule 9; ADR-0015 items 12, 13).

Each HTML page under ui/ and shell/ (tests and fixtures excepted), or every HTML file of a build output folder given
with --tree, must carry a Content-Security-Policy meta element before any script, style sheet or style element.
The policy must set default-src 'self', media-src 'none', worker-src 'self', frame-src 'none', and a script-src with
'self' and without blob: or data:. No directive may list a wildcard, an http:, https:, ws: or wss: source, or a
host. connect-src may list only 'self', 'none', the shell IPC endpoint and the tile scheme, and img-src only 'self',
'none' and the tile scheme. The exact policy, with that endpoint and that scheme, is fixed in the shell prototype
(ADR-0015, open questions); until then both lists below are empty.
"""
from html.parser import HTMLParser
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, exempt_test, files, parser, read, run

# Set together with the shell prototype; each entry is a reviewed change.
SHELL_IPC_SOURCES = ()
TILE_SCHEMES = ()

EXACT = {
    'default-src': {"'self'"},
    'media-src': {"'none'"},
    'worker-src': {"'self'"},
    'frame-src': {"'none'"},
}
ONLY = {
    'connect-src': {"'self'", "'none'", *SHELL_IPC_SOURCES, *TILE_SCHEMES},
    'img-src': {"'self'", "'none'", *TILE_SCHEMES},
}
SCHEME = re.compile(r'^[a-z][a-z0-9+.-]*:$')
REMOTE_SCHEMES = {'http:', 'https:', 'ws:', 'wss:'}
KEYWORD = re.compile(r"^'[^']*'$")
ROOTS = ('ui/', 'shell/')


class PageParser(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.policies = []
        self.before_policy = []

    def handle_starttag(self, tag, attrs):
        values = {name.lower(): (value or '') for name, value in attrs}
        if tag == 'meta' and values.get('http-equiv', '').strip().lower() == 'content-security-policy':
            self.policies.append((self.getpos()[0], values.get('content', '')))
        elif tag in ('script', 'link', 'style') and not self.policies:
            self.before_policy.append((self.getpos()[0], tag))


def parse_policy(text):
    directives = {}
    duplicates = []
    for part in text.split(';'):
        tokens = part.split()
        if not tokens:
            continue
        name = tokens[0].lower()
        if name in directives:
            duplicates.append(name)
            continue
        # Keywords and schemes are case-insensitive; nonces and hashes are not.
        directives[name] = [token if token.lower().startswith(("'nonce-", "'sha")) else token.lower()
                            for token in tokens[1:]]
    return directives, duplicates


def check_page(report, label, text):
    page = PageParser()
    page.feed(text)
    page.close()
    if not page.policies:
        report.add(label, 1, 'CSP_MISSING', 'no Content-Security-Policy meta element')
        return
    for line, tag in page.before_policy:
        report.add(label, line, 'CSP_LATE', f'<{tag}> comes before the Content-Security-Policy meta element')
    for line, content in page.policies:
        directives, duplicates = parse_policy(content)
        for name in duplicates:
            report.add(label, line, 'CSP_DUPLICATE', f'{name} is listed twice; browsers use only the first')
        for name, expected in EXACT.items():
            if name not in directives:
                report.add(label, line, 'CSP_DIRECTIVE', f'{name} is missing')
            elif set(directives[name]) != expected:
                report.add(label, line, 'CSP_DIRECTIVE', f'{name} must be {" ".join(sorted(expected))}')
        script = directives.get('script-src')
        if script is None:
            report.add(label, line, 'CSP_DIRECTIVE', 'script-src is missing')
        else:
            if "'self'" not in script:
                report.add(label, line, 'CSP_DIRECTIVE', "script-src must include 'self'")
            for source in ('blob:', 'data:'):
                if source in script:
                    report.add(label, line, 'CSP_SCRIPT_SOURCE', f'script-src lists {source}')
        for name, sources in directives.items():
            for source in sources:
                if KEYWORD.match(source):
                    continue
                if '*' in source:
                    report.add(label, line, 'CSP_WILDCARD', f'{name} lists the wildcard {source}')
                elif source in REMOTE_SCHEMES or any(source.startswith(s + '//') for s in REMOTE_SCHEMES):
                    if not (name == 'connect-src' and source in SHELL_IPC_SOURCES):
                        report.add(label, line, 'CSP_REMOTE', f'{name} lists the network source {source}')
                elif not SCHEME.match(source):
                    report.add(label, line, 'CSP_REMOTE', f'{name} lists the host source {source}')
            if name in ONLY:
                for source in sources:
                    if source not in ONLY[name]:
                        report.add(label, line, 'CSP_SOURCE', f'{name} may not list {source}')


def check(root, tree=None):
    report = Report('ui-csp')
    if tree is not None:
        pages = sorted(p for p in tree.rglob('*') if p.is_file() and p.suffix.lower() in ('.html', '.htm'))
        if not pages:
            report.error(f'no HTML page in the build output {tree.name}')
        for path in pages:
            check_page(report, path.relative_to(tree).as_posix(), read(path))
        print(f'ui-csp: checked {len(pages)} pages in the build output')
        return report
    checked = 0
    for path in files(root):
        if path.suffix.lower() in ('.html', '.htm') and path.as_posix().startswith(ROOTS) and not exempt_test(path):
            check_page(report, path.as_posix(), read(root / path))
            checked += 1
    print(f'ui-csp: checked {checked} pages')
    return report


def main():
    ap = parser(__doc__)
    ap.add_argument('--tree', type=Path, help='check every HTML file in this build output folder instead')
    args = ap.parse_args()
    if args.tree is not None and not args.tree.is_dir():
        raise CouldNotRun('the --tree folder does not exist')
    return check(args.root.resolve(), args.tree.resolve() if args.tree else None).finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
