"""Generate third-party notices outside the working tree (ADR-0017 item 6)."""
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import Report, command, parser, run


def main():
    ap = parser(__doc__)
    ap.add_argument('--out', required=True, type=Path)
    args = ap.parse_args()
    root, destination = args.root.resolve(), args.out.resolve()
    report = Report('notices')
    if destination.is_relative_to(root):
        report.add('output', 1, 'NOTICES_LOCATION', 'notice output must be outside the repository')
        return report.finish()
    destination.mkdir(parents=True, exist_ok=True)
    result = command(['cargo', 'about', 'generate', '--locked', '--offline', '--workspace', '--fail',
                      '--config', str(root / 'about.toml'), '--output-file', str(destination / 'third-party.html'),
                      str(root / 'about.hbs')], root, ok=(0, 1, 2, 101))
    if result.returncode:
        report.error('cargo-about could not generate offline notices: ' + result.stderr.strip())
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
