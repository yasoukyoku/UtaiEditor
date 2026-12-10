"""Scan public files and optional Git history without echoing sensitive matches."""
import fnmatch
import hashlib
import os
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, command, entries, files, parser, read, run
from _policy import extra_patterns, internal_hits
from commit_msg import check_message, history

EMAIL = re.compile(r'[A-Za-z0-9._%+-]+@[A-Za-z0-9](?:[A-Za-z0-9.-]*[A-Za-z0-9])?\.[A-Za-z]{2,}')
LOCAL_PATH = re.compile(r'(?<![A-Za-z0-9])(?:[A-Za-z]:[\\/]+[^\s<>"\x27]*|/(?:Users|home)/[^/\s]+/|/[a-z]/'
                        + r'Users/[^/\s]+/)', re.IGNORECASE)
SECRETS = re.compile(
    r'\b(?:gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|hf_[A-Za-z0-9]{20,}'
    r'|sk-ant-[A-Za-z0-9_-]{20,}|sk-(?:proj-|svcacct-)?[A-Za-z0-9_-]{20,}|AKIA[A-Z0-9]{16}|ASIA[A-Z0-9]{16})\b'
    r'|-----BEGIN (?:RSA |EC |DSA |OPENSSH |ENCRYPTED )?PRIVATE KEY-----')
CONFIG_FOLDERS = {'.claude', '.codex', '.vscode', '.idea', '.cursor', '.agents'}


def allowed_email(value):
    lowered = value.lower()
    return lowered in ('noreply@anthropic.com', 'noreply@github.com') or lowered.endswith('@users.noreply.github.com')


def identity_check(root, records):
    expected = read(root / 'tools/ci/project-identity.txt').splitlines()
    if len(expected) != 2 or not expected[0] or not expected[1]:
        raise CouldNotRun('project identity requires a name and an address on separate lines')
    report = Report('privacy')
    for number, values in enumerate(records, 1):
        if len(values) != 2 or list(values) != expected:
            report.add('git-metadata', number, 'PRIVACY_IDENTITY', 'identity differs from the project identity')
    return report


def private_entries(path, root):
    if path is None:
        return []
    if path.resolve().is_relative_to(root):
        raise CouldNotRun('private word and root lists must be outside the repository')
    return [line.strip() for line in read(path).splitlines() if line.strip() and not line.startswith('#')]


def private_hits(text, words=(), roots=(), patterns=()):
    combined = list(words)
    for key in ('USERPROFILE', 'HOME'):
        value = os.environ.get(key)
        if value:
            combined.append(re.split(r'[/\\]', value.rstrip('/\\'))[-1])
    if os.environ.get('COMPUTERNAME'):
        combined.append(os.environ['COMPUTERNAME'])
    found = []
    if any(re.search(r'(?<!\w)' + re.escape(word) + r'(?!\w)', text, re.IGNORECASE) for word in set(combined) if word):
        found.append(('PRIVACY_WORD', 'private word'))
    if any(value.casefold() in text.casefold() for value in roots if value):
        found.append(('PRIVACY_ROOT', 'private folder root'))
    if any(pattern.search(text) for pattern in patterns):
        found.append(('PRIVACY_PATTERN', 'private pattern'))
    return found


def check(root, private_words=None, private_roots=None, patterns=(), use_allow=True):
    report = Report('privacy')
    allowances = []
    if use_allow:
        for number, fields in entries(root / 'tools/ci/allow/privacy.txt', optional=True):
            if len(fields) != 4 or fields[0] not in ('sha256', 'glob', 'token', 'internal-token') or not fields[-1].strip():
                report.add('tools/ci/allow/privacy.txt', number, 'PRIVACY_ALLOW_FORMAT', 'expected rule, location, selector and reason')
                continue
            kind, location, selector, reason = fields
            if kind == 'sha256':
                path = root / location
                if not path.is_file() or hashlib.sha256(path.read_bytes()).hexdigest() != selector:
                    report.add('tools/ci/allow/privacy.txt', number, 'PRIVACY_ALLOW_STALE', 'reviewed notice file is missing or has changed')
                    continue
            allowances.append((kind, location, selector))

    def exempt_email(path, value):
        for kind, location, selector in allowances:
            if path == 'tools/ci/allow/privacy.txt' and kind == 'token' and value == selector:
                return True
            if kind == 'sha256' and path == location:
                return True
            if kind == 'glob' and fnmatch.fnmatchcase(path, location) and selector == 'email':
                return True
            if kind == 'token' and fnmatch.fnmatchcase(path, location) and value == selector:
                return True
        return False

    def exempt_internal(path, value):
        return any(kind == 'internal-token' and fnmatch.fnmatchcase(path, location) and value == selector
                   for kind, location, selector in allowances)

    for path in files(root):
        relative = path.as_posix()
        if set(path.parts[:-1]) & CONFIG_FOLDERS:
            report.add(path, 1, 'PRIVACY_CONFIG', 'tracked development-tool configuration folder')
        try:
            content = (root / path).read_bytes()
        except OSError as exc:
            raise CouldNotRun(f'cannot read {relative}: {exc.strerror}') from exc
        if b'\0' in content[:8192]:
            continue
        try:
            text = content.decode('utf-8-sig')
        except UnicodeError as exc:
            raise CouldNotRun(f'{relative}: text without a binary marker is not UTF-8') from exc
        internal_scope = path.parts[0] == 'docs' or path.suffix.lower() in ('.md', '.toml')
        internal_lines = {text[:hit.start()].count('\n') + 1 for hit in internal_hits(text)
                          if internal_scope and not exempt_internal(relative, hit.group())}
        pattern_lines = {text[:hit.start()].count('\n') + 1 for pattern in patterns for hit in pattern.finditer(text)}
        for number, line in enumerate(text.splitlines(), 1):
            checks = [('PRIVACY_PATH', bool(LOCAL_PATH.search(line)), 'absolute local path'),
                      ('PRIVACY_EMAIL', any(not allowed_email(m.group()) and not exempt_email(relative, m.group())
                                            for m in EMAIL.finditer(line)), 'unapproved contact address'),
                      ('PRIVACY_SECRET', bool(SECRETS.search(line)), 'possible secret'),
                      ('PRIVACY_INTERNAL', number in internal_lines, 'internal identifier or session link'),
                      ('PRIVACY_PATTERN', number in pattern_lines, 'private pattern')]
            for code, hit, message in checks:
                if hit:
                    report.add(path, number, code, message)
            for code, message in private_hits(line, private_words or [], private_roots or []):
                report.add(path, number, code, message)
    return report


def check_range(root, revision, patterns=(), words=(), roots=()):
    report = Report('privacy-history')
    for number, message in enumerate(history(root, revision), 1):
        report.findings.extend(check_message(message, f'commit-{number}', patterns).findings)
        for line_no, line in enumerate(message.splitlines(), 1):
            for code, detail in private_hits(line, words, roots, patterns):
                report.add(f'commit-{number}', line_no, code, detail)
            if LOCAL_PATH.search(line) or SECRETS.search(line):
                report.add(f'commit-{number}', line_no, 'PRIVACY_MESSAGE', 'commit message contains a local path or possible secret')
            for match in EMAIL.finditer(line):
                coauthor = re.match(r'^Co-Authored-By:', line, re.IGNORECASE)
                address = match.group()
                # Public no-reply addresses are accepted; coauthors need one of the explicit AI/GitHub forms.
                if not allowed_email(address) or (coauthor and address.lower() == 'noreply@github.com'):
                    report.add(f'commit-{number}', line_no, 'PRIVACY_EMAIL', 'unapproved address in commit message')
    records = []
    result = command(['git', 'log', revision, '--format=%an%x00%ae%x00%cn%x00%ce'], root)
    for line in result.stdout.splitlines():
        fields = line.split('\0')
        if len(fields) != 4:
            raise CouldNotRun('unexpected Git identity record format')
        records.extend((fields[:2], fields[2:]))
    commits = set(command(['git', 'rev-list', revision], root).stdout.splitlines())
    tags = command(['git', 'for-each-ref', '--format=%(objecttype)%00%(objectname)%00%(*objectname)%00%(taggername)%00%(taggeremail)', 'refs/tags'], root)
    for line in tags.stdout.splitlines():
        kind, object_id, target, name, email = line.split('\0')
        if kind == 'tag':
            # Peel recursively so tags of annotated tags are covered too.
            peeled = command(['git', 'rev-parse', object_id + '^{commit}'], root).stdout.strip()
            if peeled in commits:
                records.append([name, email.strip('<>')])
    report.findings.extend(identity_check(root, records).findings)
    return report


def main():
    ap = parser(__doc__)
    for option in ('private-words', 'private-roots', 'extra-patterns'):
        ap.add_argument('--' + option, type=Path)
    ap.add_argument('--range')
    ap.add_argument('--no-allow', action='store_true', help='audit standing hits before allowances')
    args = ap.parse_args()
    root = args.root.resolve()
    patterns = extra_patterns(args.extra_patterns, root)
    words, roots = private_entries(args.private_words, root), private_entries(args.private_roots, root)
    report = check(root, words, roots,
                   patterns, not args.no_allow)
    if args.range:
        report.findings.extend(check_range(root, args.range, patterns, words, roots).findings)
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
