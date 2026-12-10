"""Enforce publishable English Conventional Commits (ADR-0018 items 7, 8, 11)."""
from pathlib import Path
import re
import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, command, parser, read, run
from _policy import NON_ENGLISH, extra_patterns, internal_hits

SUBJECT = re.compile(r'(feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)(?:\([a-z0-9./-]+\))?!?: \S.*')


def check_message(text, path='message', patterns=()):
    report = Report('commit-msg')
    lines = [line.rstrip('\r') for line in text.splitlines() if not line.startswith('#')]
    while lines and not lines[-1].strip():
        lines.pop()
    subject = lines[0] if lines else ''
    exceptional = (subject.startswith(('Merge ', 'Revert "', 'fixup! ', 'squash! '))
                   or bool(re.fullmatch(r'chore\(release\): v\d+\.\d+\.\d+', subject)))
    if not exceptional:
        if not SUBJECT.fullmatch(subject):
            report.add(path, 1, 'COMMIT_SUBJECT', 'expected a Conventional Commit subject')
        if len(subject) > 72:
            report.add(path, 1, 'COMMIT_LENGTH', 'subject exceeds 72 characters')
        if subject.endswith('.'):
            report.add(path, 1, 'COMMIT_PERIOD', 'subject has a trailing period')
        if len(lines) > 1 and lines[1].strip():
            report.add(path, 2, 'COMMIT_BLANK', 'separate the subject and body with a blank line')
    for number, line in enumerate(lines, 1):
        if NON_ENGLISH.search(line):
            report.add(path, number, 'COMMIT_LANGUAGE', 'message contains a forbidden writing system')
    cleaned = '\n'.join(lines)
    for number in sorted({cleaned[:hit.start()].count('\n') + 1 for hit in internal_hits(cleaned)}):
        report.add(path, number, 'COMMIT_INTERNAL', 'message contains an internal identifier or session link')
    private_lines = {cleaned[:hit.start()].count('\n') + 1 for pattern in patterns for hit in pattern.finditer(cleaned)}
    for number in sorted(private_lines):
        report.add(path, number, 'COMMIT_PRIVATE', 'message matches a private pattern')
    return report


def history(root, revision=None, all_commits=False):
    args = ['git', 'log', '--format=%B%x00', '--all' if all_commits else revision]
    if not args[-1]:
        raise CouldNotRun('a revision range is required')
    return [message.lstrip('\r\n') for message in command(args, root).stdout.split('\0') if message.strip()]


def main():
    ap = parser(__doc__)
    ap.add_argument('file', nargs='?', type=Path)
    mode = ap.add_mutually_exclusive_group()
    mode.add_argument('--files', nargs='+')
    mode.add_argument('--range')
    mode.add_argument('--all', action='store_true')
    ap.add_argument('--extra-patterns', type=Path)
    args = ap.parse_args()
    root = args.root.resolve()
    patterns = extra_patterns(args.extra_patterns, root)
    report = Report('commit-msg')
    if args.range or args.all:
        messages = [(f'commit-{n}', text) for n, text in enumerate(history(root, args.range, args.all), 1)]
    else:
        paths = args.files or ([str(args.file)] if args.file else [])
        if not paths:
            raise CouldNotRun('provide a message file, --files, --range or --all')
        import glob
        expanded = []
        for path in paths:
            expanded.extend(glob.glob(path) if glob.has_magic(path) else [path])
        if not expanded:
            raise CouldNotRun('no message files matched')
        messages = [(Path(path).name, read(path)) for path in expanded]
    for path, text in messages:
        report.findings.extend(check_message(text, path, patterns).findings)
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
