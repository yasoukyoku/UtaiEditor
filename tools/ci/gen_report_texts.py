"""Generate the texts of the launcher's report window from the message catalogues (ADR-0013 item 14a)."""
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import Report, parser, run
from _fluent import texts

LANGUAGES = ('en', 'ja', 'zh')
TARGET = 'crates/utai-guardian/src/report/texts.tsv'
# The error messages that the window can show: what a start of the launcher or of the interface can meet.
ERRORS = tuple('error-' + name for name in (
    'shell-pin-check-failed', 'shell-runtime-missing', 'shell-runtime-acl-failed', 'shell-window-failed',
    'proc-start-failed', 'storage-corrupt', 'storage-cannot-read', 'storage-cannot-write'))
VARIABLE = re.compile(r'\{\s*\$([a-zA-Z][a-zA-Z0-9_]*)\s*\}')


def plain(raw):
    """The text with each variable as {name}, or None if it needs more than the window can show."""
    parts = VARIABLE.split(raw.removeprefix('\n').strip())
    if parts == [''] or any(re.search(r'[{}\t\n]', part) for part in parts[::2]):
        return None
    return ''.join(part if index % 2 == 0 else '{' + part + '}' for index, part in enumerate(parts))


def rows(root, report):
    """One row for each text: its id and the text in each language."""
    columns = []
    for language in LANGUAGES:
        column = {}
        for name in ('report', 'errors'):
            path = Path('locales') / language / f'{name}.ftl'
            messages, begins, problems = texts(root / path)
            for line, problem in problems:
                report.add(path, line, 'FLUENT_SYNTAX', problem)
            for key in messages if name == 'report' else ERRORS:
                for attribute, raw in messages.get(key, {}).items():
                    identifier = f'{key}.{attribute}' if attribute else key
                    column[identifier] = plain(raw)
                    if column[identifier] is None:
                        report.add(path, begins[key, attribute], 'REPORT_TEXT_FORM',
                                   f'{identifier}: the window takes one line of text with plain variables')
        columns.append(column)
    identifiers = dict.fromkeys([*columns[0], *columns[1], *columns[2], *ERRORS, *(key + '.action' for key in ERRORS)])
    for language, column in zip(LANGUAGES, columns):
        for identifier in identifiers:
            if identifier not in column:
                report.add(Path('locales') / language, 1, 'REPORT_TEXT_MISSING', f'no text for {identifier}')
    return [(identifier, *(column.get(identifier) for column in columns)) for identifier in identifiers]


def main():
    args_parser = parser(__doc__)
    args_parser.add_argument('--check', action='store_true')
    args = args_parser.parse_args()
    report = Report('report-texts')
    found = rows(args.root, report)
    if report.findings:
        return report.finish()
    expected = ('# Generated from report.ftl and errors.ftl in locales/. Run tools/ci/gen_report_texts.py; do not edit.\n'
                + ''.join('\t'.join(row) + '\n' for row in [('id', *LANGUAGES), *found])).encode('utf-8')
    path = args.root / TARGET
    if args.check:
        if not path.exists() or path.read_bytes() != expected:
            report.add(TARGET, 1, 'REPORT_TEXTS_STALE', 'regenerate the texts of the report window')
    else:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(expected)
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
