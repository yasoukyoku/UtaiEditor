"""Check catalogue structure and variable parity (ADR-0016 item 15)."""
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import Report, parser, run
from _fluent import parse


def check(root):
    report = Report('fluent')
    folders = [root / 'locales' / lang for lang in ('en', 'ja', 'zh')]
    names = set().union(*(set(p.relative_to(folder) for p in folder.rglob('*.ftl')) for folder in folders))
    for name in sorted(names):
        catalogues = []
        for folder in folders:
            path = folder / name
            if not path.is_file():
                report.add(path.relative_to(root), 1, 'FLUENT_MISSING', 'catalogue is missing')
                continue
            messages, problems = parse(path)
            for line, problem in problems:
                report.add(path.relative_to(root), line, 'FLUENT_SYNTAX', problem)
            catalogues.append((path.relative_to(root), messages))
        if catalogues:
            reference = catalogues[0][1]
            for path, messages in catalogues[1:]:
                for key in sorted(set(reference) | set(messages)):
                    if key not in reference or key not in messages:
                        report.add(path, 1, 'FLUENT_IDS', f'message set differs: {key}')
                    elif reference[key] != messages[key]:
                        report.add(path, 1, 'FLUENT_PARITY', f'attributes or variables differ: {key}')
    return report


if __name__ == '__main__':
    def main():
        return check(parser(__doc__).parse_args().root.resolve()).finish()
    raise SystemExit(run(main))
