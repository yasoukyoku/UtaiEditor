"""Generate the UI error catalogue from the two authoritative TSV tables."""
import json
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, parser, read, run

TABLES = ('protocol/schema/error-codes.tsv', 'crates/utai-errors/codes.tsv')


def codes(root):
    output = []
    seen = set()
    for table in TABLES:
        rows = [(n, line) for n, line in enumerate(read(root / table).splitlines(), 1)
                if line and not line.startswith('#')]
        if not rows or rows[0][1] != 'code\tstatus\tparams\tsummary':
            raise CouldNotRun(f'{table}: invalid header')
        for number, line in rows[1:]:
            fields = line.split('\t')
            if len(fields) != 4:
                raise CouldNotRun(f'{table}:{number}: expected four columns')
            code, status, params, _ = fields
            parameters = [] if params == '-' else params.split(',')
            if (not re.fullmatch(r'[A-Z]+(?:_[A-Z]+)*', code) or code in seen
                    or status not in ('candidate', 'settled') or any(
                        not re.fullmatch(r'[a-z][a-z0-9]*(?:_[a-z0-9]+)*', p) for p in parameters)):
                raise CouldNotRun(f'{table}:{number}: invalid or duplicate code, status or parameters')
            seen.add(code)
            output.append((code, parameters, 'error-' + code.lower().replace('_', '-')))
    return output


def generate(root):
    data = {code: {'params': params, 'fluentId': fluent} for code, params, fluent in codes(root)}
    return ('// Generated from protocol/schema/error-codes.tsv and crates/utai-errors/codes.tsv.\n'
            '// Run tools/ci/gen_error_codes.py; do not edit.\n'
            'export const errorCodes = ' + json.dumps(data, indent=2) + ' as const;\n'
            'export type ErrorCode = keyof typeof errorCodes;\n')


def main():
    args_parser = parser(__doc__)
    args_parser.add_argument('--check', action='store_true')
    args = args_parser.parse_args()
    path = args.root / 'ui/src/generated/error-codes.ts'
    expected = generate(args.root)
    report = Report('error-codes')
    if args.check:
        if not path.exists() or path.read_bytes() != expected.encode('utf-8'):
            report.add('ui/src/generated/error-codes.ts', 1, 'ERROR_CODES_STALE', 'regenerate the UI error codes')
    else:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(expected, encoding='utf-8', newline='\n')
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
