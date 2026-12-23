"""Run the full baseline; only an all-PASS table exits successfully."""
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, command, parser, print_output, run, workspaces


def classify_exit(code, external=False):
    if code == 0:
        return 'PASS'
    if external:
        # cargo-deny uses bit 0 for operational failure and other bits for checks.
        return 'NOT RUN' if code & 1 else 'FAIL'
    return 'NOT RUN' if code == 2 else 'FAIL'


def jobs(root, notices_out, revision, history_range=None):
    rows = [
        ('han-kana', ['check_han_kana.py']),
        ('locks', ['check_locks.py']),
        ('workspaces', ['check_workspaces.py']),
        *[(f'cargo-deny[{relative.as_posix()}]', None) for relative, _ in workspaces(root)],
        ('crate-graph', ['check_crate_graph.py']),
        ('notices', ['gen_notices.py', '--out', str((notices_out or root.parent / 'notices').resolve())]),
        ('toolchain', ['check_toolchain.py']),
        ('version', ['check_version.py']),
        ('build-id', ['build_id.py']),
        ('commit-msg', ['commit_msg.py'] + revision),
        ('privacy', ['check_privacy.py'] + (['--range', history_range] if history_range else [])),
        ('fluent', ['check_fluent.py']),
        ('error-codes', ['gen_error_codes.py', '--check']),
        ('report-texts', ['gen_report_texts.py', '--check']),
        ('protocol', ['gen_protocol.py', '--check']),
        ('protocol-candidates', ['gen_protocol.py', '--list-candidates']),
        ('ui-tokens', ['gen_ui_tokens.py', '--check']),
        ('ui-csp', ['check_ui_csp.py']),
        ('ui-tripwire', ['check_ui_tripwire.py']),
        ('test-fixture', ['check_test_fixture.py']),
        ('realtime', ['check_realtime.py']),
        ('process-end', ['check_process_end.py']),
        ('tests', ['run_tests.py']),
        *[(f'tests[{relative.as_posix()}]', ['run_tests.py', '--workspace', relative.as_posix()]) for relative, _ in workspaces(root) if relative != Path('.')],
        ('reserved-names', ['check_reserved_names.py']),
    ]
    return [(name, command, root / name.removeprefix('cargo-deny[').removesuffix(']') if command is None else root) for name, command in rows]


def main():
    ap = parser(__doc__)
    ap.add_argument('--notices-out', type=Path, help='external notice output folder; defaults to a sibling of the repository')
    ap.add_argument('--range', help='check commit messages and identities in this Git range')
    ap.add_argument('--commit-files', nargs='+', help='check supplied full commit messages in a source archive without Git history')
    args = ap.parse_args()
    root = args.root.resolve()
    scripts = Path(__file__).resolve().parent
    if args.range and args.commit_files:
        ap.error('--range and --commit-files are mutually exclusive')
    revision = ['--files', *args.commit_files] if args.commit_files else ['--range', args.range] if args.range else ['--all']
    outcomes = []
    rows = jobs(root, args.notices_out, revision, args.range)
    for name, job, directory in rows:
        print(f'Running {name}', flush=True)
        cmd = (['cargo', 'deny', '--locked', '--offline', 'check', 'bans', 'licenses', 'sources']
               if job is None else [sys.executable, '-I', '-B', str(scripts / job[0]), '--root', str(root)] + job[1:])
        try:
            result = command(cmd, directory, ok=tuple(range(256)))
            print_output(result.stdout)
            if result.stderr:
                print_output(result.stderr)
            status = 'PASS' if name == 'protocol-candidates' else classify_exit(result.returncode, external=job is None)
        except CouldNotRun as exc:
            print(f'{name}:0: NOT_RUN {exc}')
            status = 'PASS' if name == 'protocol-candidates' else 'NOT RUN'
        outcomes.append((name, status))
    width = max(len(name) for name, _ in outcomes) + 1
    print(f'{"Check":<{width}}Result')
    for name, status in outcomes:
        print(f'{name:<{width}}{status}')
    report = Report('all')
    for name, status in outcomes:
        if status == 'NOT RUN':
            report.error(name + ' could not run')
        elif status == 'FAIL':
            report.add(name, 1, 'BASELINE_FAIL', 'check failed')
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
