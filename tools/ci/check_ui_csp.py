"""Check the Content Security Policy of every UI window page (UI lint rule 9; ADR-0015 items 12, 13).

Each HTML page under ui/ and shell/ (their top-level tests folders excepted) and of the drill kit, or every HTML file of
a build output folder given with --tree, must carry a Content-Security-Policy meta element before any script, style sheet
or style element. Browsers apply that meta element only as a child of <head>, so the parser follows the head phase of the HTML
parsing algorithm: an explicit <head> start tag must come before any other element or text, and the head ends at
</head>, at any element that does not belong in head (an <img> or a <p>, for example), at an end tag </body>, </html>
or </br> (in the head or before it), or at text other than ASCII white space outside title, script, style, noscript
and template. A policy meta seen after that, or inside noscript or
template, is a finding. A policy meta right after </head>, which browsers move back into the head, is a finding too.
Of repeated attributes the first counts, as in browsers.

The standard library parser does not model every rule of HTML (svg and math content, CDATA sections), so a page fails
when the raw text holds more meta, link, style or script tags than the parser saw, and when it holds a CDATA section
or a processing instruction. A comment that mentions such a tag therefore fails too. A tag name ends at white space,
/ or >, so a custom element such as <link-card> is not such a tag.

The policy may use only the directives in ALLOWED. Any other directive is a finding: script-src-elem, for example,
would override script-src for scripts and worklets, and report-uri, sandbox and frame-ancestors have no effect in a
meta element. Adding a directive to the list is a reviewed change. The policy must set default-src 'self',
media-src 'none', worker-src 'self', frame-src 'none', and a script-src with 'self' and without blob: or data:. No
directive may list a wildcard, an http:, https:, ws: or wss: source, or a host. connect-src may list only 'self',
'none', the shell IPC endpoint and the tile scheme, and img-src only 'self', 'none' and the tile scheme. The exact
policy, with that endpoint and that scheme, is fixed in the shell prototype (ADR-0015, open questions); until then
both lists below are empty. The policy text is split on ASCII white space only, as browsers split it.
"""
from html.parser import HTMLParser
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, files, parser, read, run

# Set together with the shell prototype; each entry is a reviewed change.
SHELL_IPC_SOURCES = ()
TILE_SCHEMES = ()

ALLOWED = ('default-src', 'script-src', 'style-src', 'img-src', 'font-src', 'connect-src', 'media-src', 'worker-src',
           'frame-src', 'object-src', 'base-uri', 'form-action')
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
ASCII_WHITESPACE = re.compile(r'[\t\n\f\r ]+')
ROOTS = ('ui/', 'shell/', 'tools/drill-kit/pages/')
# Elements without an end tag; they never enclose anything.
VOID = {'area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input', 'link', 'meta', 'param', 'source', 'track', 'wbr'}
# Elements that the "in head" insertion mode keeps in the head; any other start tag ends the head.
HEAD_TAGS = {'base', 'basefont', 'bgsound', 'link', 'meta', 'noframes', 'noscript', 'script', 'style', 'template',
             'title'}
# Elements whose content does not end the head: raw text, and the contents of template and noscript.
HEAD_CONTENT = {'title', 'script', 'style', 'noscript', 'template'}
COUNTED = ('meta', 'link', 'style', 'script')
# A tag name ends at white space, / or >; <link-card> is a custom element.
RAW_TAG = {tag: re.compile(rf'<{tag}(?=[\t\n\f\r />])', re.IGNORECASE) for tag in COUNTED}
# End tags that the "before head" and "in head" modes treat like content: the head ends and the body begins.
HEAD_ENDING_END_TAGS = ('body', 'html', 'br')


class PageParser(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.open = []
        self.policies = []
        self.before_policy = []
        self.phase = 'before'  # before the <head> start tag, in the head, or after it
        self.seen = dict.fromkeys(COUNTED, 0)
        self.unparsed = []

    def nested(self):
        return bool(HEAD_CONTENT & set(self.open))

    def handle_starttag(self, tag, attrs):
        values = {}
        for name, value in attrs:
            values.setdefault(name.lower(), value or '')
        if tag in self.seen:
            self.seen[tag] += 1
        if tag == 'head':
            if self.phase != 'before':
                return  # browsers ignore a second or late <head>
            self.phase = 'head'
        elif tag != 'html' and not self.nested():
            if self.phase == 'before' or (self.phase == 'head' and tag not in HEAD_TAGS):
                self.phase = 'after'
        if tag == 'meta' and values.get('http-equiv', '').lower() == 'content-security-policy':
            placed = self.phase == 'head' and self.open[-1:] == ['head'] and not self.nested()
            self.policies.append((self.getpos()[0], values.get('content', ''), placed))
        elif tag in ('script', 'link', 'style') and not self.policies:
            self.before_policy.append((self.getpos()[0], tag))
        if tag not in VOID:
            self.open.append(tag)

    def handle_data(self, data):
        if self.phase != 'after' and not self.nested() and ASCII_WHITESPACE.sub('', data):
            self.phase = 'after'

    def unknown_decl(self, data):
        self.unparsed.append((self.getpos()[0], 'a CDATA section or another declaration'))

    def handle_pi(self, data):
        self.unparsed.append((self.getpos()[0], 'a processing instruction'))

    def handle_startendtag(self, tag, attrs):
        # HTML ignores the slash of <div/>: the element stays open, as a start tag.
        self.handle_starttag(tag, attrs)

    def handle_endtag(self, tag):
        if tag == 'head' and self.phase == 'head' and self.open[-1:] == ['head']:
            self.phase = 'after'
        elif tag in HEAD_ENDING_END_TAGS and self.phase != 'after' and not self.nested():
            self.phase = 'after'
        if tag in self.open:
            while self.open.pop() != tag:
                pass


def parse_policy(text):
    directives = {}
    duplicates = []
    for part in text.split(';'):
        tokens = [token for token in ASCII_WHITESPACE.split(part) if token]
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
    for line, what in page.unparsed:
        report.add(label, line, 'CSP_PARSE', f'the page holds {what}, which this check cannot read as browsers do')
    for tag in COUNTED:
        raw = len(RAW_TAG[tag].findall(text))
        if raw != page.seen[tag]:
            report.add(label, 1, 'CSP_PARSE', f'the page holds {raw} <{tag}> tags but the parser saw {page.seen[tag]} '
                       '(inside svg or math content, or in a comment); browsers may read them differently')
    if not page.policies:
        report.add(label, 1, 'CSP_MISSING', 'no Content-Security-Policy meta element')
        return
    for line, tag in page.before_policy:
        report.add(label, line, 'CSP_LATE', f'<{tag}> comes before the Content-Security-Policy meta element')
    for line, content, placed in page.policies:
        if not placed:
            report.add(label, line, 'CSP_PLACEMENT', 'the Content-Security-Policy meta element must be a direct child '
                       'of an explicit <head>, before anything that ends the head, outside noscript and template; '
                       'browsers ignore it elsewhere')
        directives, duplicates = parse_policy(content)
        for name in duplicates:
            report.add(label, line, 'CSP_DUPLICATE', f'{name} is listed twice; browsers use only the first')
        for name in directives:
            if name not in ALLOWED:
                report.add(label, line, 'CSP_DIRECTIVE', f'{name!r} is not a directive of the rule 9 policy')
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
            if name not in ALLOWED:
                continue
            for source in sources:
                if KEYWORD.match(source):
                    continue
                if '*' in source:
                    report.add(label, line, 'CSP_WILDCARD', f'{name} lists the wildcard {source}')
                elif source in REMOTE_SCHEMES or any(source.startswith(s + '//') for s in REMOTE_SCHEMES):
                    if not (name == 'connect-src' and source in SHELL_IPC_SOURCES):
                        report.add(label, line, 'CSP_REMOTE', f'{name} lists the network source {source}')
                elif not SCHEME.match(source):
                    report.add(label, line, 'CSP_REMOTE', f'{name} lists the host source {source!r}')
            if name in ONLY:
                for source in sources:
                    if source not in ONLY[name]:
                        report.add(label, line, 'CSP_SOURCE', f'{name} may not list {source!r}')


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
        if path.suffix.lower() in ('.html', '.htm') and path.as_posix().startswith(ROOTS) and path.parts[1:2] != ('tests',):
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
