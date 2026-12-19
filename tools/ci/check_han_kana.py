"""Scan source text including comments (ADR-0023 item 3, ADR-0018 item 4)."""
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import Report, entries, exempt_test, files, parser, read, run
from _policy import HAN_KANA

EXTENSIONS = set('.rs .ts .tsx .mts .cts .js .jsx .mjs .cjs .py .ps1 .html .css .json .toml'.split())


def check(root, use_allow=True):
    report = Report('han-kana')
    allowed = {}
    for number, fields in entries(root / 'tools/ci/allow/han-kana.txt', optional=True):
        if len(fields) != 2 or not fields[1].strip() or '*' in fields[0]:
            report.add('tools/ci/allow/han-kana.txt', number, 'HAN_ALLOW_FORMAT', 'expected an exact path and reason')
        allowed[fields[0]] = number
    hits = set()
    for path in files(root):
        if path.suffix not in EXTENSIONS or exempt_test(path) or path.as_posix().startswith(('locales/ja/', 'locales/zh/')):
            continue
        for number, line in enumerate(read(root / path).splitlines(), 1):
            if HAN_KANA.search(line):
                hits.add(path.as_posix())
                if not use_allow or path.as_posix() not in allowed:
                    report.add(path, number, 'HAN_KANA', 'source text contains Han or kana')
    if use_allow:
        for path, number in allowed.items():
            if path not in hits:
                report.add('tools/ci/allow/han-kana.txt', number, 'HAN_ALLOW_STALE', 'allowed path is missing or has no source-text hit: ' + path)
    return report


def main():
    ap = parser(__doc__)
    ap.add_argument('--no-allow', action='store_true', help='audit standing hits before allowances')
    args = ap.parse_args()
    return check(args.root.resolve(), not args.no_allow).finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
