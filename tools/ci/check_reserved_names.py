"""Check repository and packaged file names for Windows portability."""
import os
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, files, parser, run

DEVICE = re.compile(r'(?:CON|PRN|AUX|NUL|COM[0-9\u00b9\u00b2\u00b3]|LPT[0-9\u00b9\u00b2\u00b3])(?:\..*)?', re.IGNORECASE)
INVALID = re.compile(r'[<>:"/\\|?*\x00-\x1f]')


def invalid_name(name):
    return bool(DEVICE.fullmatch(name) or name.endswith((' ', '.')) or INVALID.search(name))


def check(root, tree=False):
    report = Report('reserved-names')
    paths = set()
    if tree:
        if not root.is_dir():
            raise CouldNotRun('packaged tree does not exist')
        def fail(exc):
            raise CouldNotRun(f'cannot list packaged tree: {exc.strerror}')
        for directory, dirs, names in os.walk(root, onerror=fail):
            base = Path(directory).relative_to(root)
            paths.update(base / name for name in dirs + names)
    else:
        paths.update(files(root))
    bad = set()
    for path in paths:
        for number, part in enumerate(path.parts):
            if invalid_name(part):
                bad.add(Path(*path.parts[:number + 1]))
    for path in sorted(bad):
        report.add(path, 1, 'RESERVED_NAME', 'path segment is not a portable Windows name')
    return report


def main():
    ap = parser(__doc__)
    ap.add_argument('--tree', type=Path)
    args = ap.parse_args()
    if args.tree and '--root' in sys.argv:
        ap.error('--tree and --root are mutually exclusive')
    return check((args.tree or args.root).resolve(), bool(args.tree)).finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
