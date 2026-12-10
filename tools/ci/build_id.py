"""Print a version with an optional public, hash-free build label."""
import os
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import Report, parser, run
from check_version import version


def build_id(root, label=None):
    result = version(root)
    if label is not None:
        if not label or not re.fullmatch(r'[0-9A-Za-z.-]+', label) or re.search(r'[0-9a-fA-F]{7,}', label):
            raise ValueError('build label must use letters, digits, periods and hyphens and contain no long hexadecimal run')
        result += '+' + label
    return result


def main():
    ap = parser(__doc__)
    ap.add_argument('--label', default=os.environ.get('UTAI_BUILD_LABEL'))
    args = ap.parse_args()
    try:
        print(build_id(args.root.resolve(), args.label))
        return 0
    except ValueError as exc:
        report = Report('build-id')
        report.add('build-label', 1, 'BUILD_LABEL', str(exc))
        return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
