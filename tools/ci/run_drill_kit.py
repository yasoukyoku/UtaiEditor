"""Build and check the independent application drill workspace without machine tests."""
import os
import sys
import uuid
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, entries, metadata, parser, read, run, toml, workspaces
import run_tests
from run_ipc_smoke import BUILD_LIMIT, RUNS_HELP, RUNS_VARIABLE, TEST_LIMIT, check_parent, prepare, redact, runs_folder, step

MARKER = '.utai-drill-kit-work'
MARKER_TEXT = 'Work folder of tools/ci/run_drill_kit.py.\n'
MATRIX_LIMIT = 240  # Longer than the three minutes after which the crash matrix ends by itself.


def commands(root, target=None, runs=None):
    target = target or root / 'target'
    candidates = [directory for _, directory in workspaces(root)
                  if (directory / 'Cargo.toml').is_file()
                  and toml(directory / 'Cargo.toml').get('package', {}).get('name') == 'utai-drill-kit']
    if len(candidates) != 1:
        raise CouldNotRun('expected one listed utai-drill-kit workspace')
    kit = candidates[0]
    locked = ['--locked', '--offline']
    return [
        ('rustc', ['rustc', '-V'], kit, BUILD_LIMIT),
        ('fmt', ['cargo', 'fmt', '--all', '--check'], kit, BUILD_LIMIT),
        ('clippy', ['cargo', 'clippy', *locked, '--all-targets', '--features', 'diag-programs,machine', '--', '-D', 'warnings'], kit, BUILD_LIMIT),
        ('build', ['cargo', 'build', *locked, '-p', 'utai-guardian', '-p', 'utai-core', '-p', 'utai-audio-engine',
                   '-p', 'utai-test-child', '-p', 'utai-stand-in-core', '--features',
                   'utai-guardian/diag,utai-core/diag,utai-audio-engine/diag'], root, BUILD_LIMIT),
        ('kit-build', ['cargo', 'test', *locked, '--no-run'], kit, BUILD_LIMIT),
        ('programs-build', ['cargo', 'test', *locked, '--no-run', '--features', 'diag-programs', '--test', 'programs'], kit, BUILD_LIMIT),
        ('machine-build', ['cargo', 'test', *locked, '--no-run', '--features', 'machine', '--test', 'machine'], kit, BUILD_LIMIT),
        ('tests', ['cargo', 'test', *locked], kit, TEST_LIMIT),
        ('programs', ['cargo', 'test', *locked, '--features', 'diag-programs', '--test', 'programs'], kit, TEST_LIMIT),
        # The program and the folder are those of the steps before.
        ('matrix', [str(target / 'debug/slice-e2e.exe'), 'crash', '--programs', str(target / 'debug'),
                    '--out', str(runs or target / 'tmp')], kit, MATRIX_LIMIT),
        ('deny', ['cargo', 'deny', *locked, 'check', 'bans', 'licenses', 'sources'], kit, BUILD_LIMIT),
    ]


def assess(results):
    """Plain step outcomes; a deadline is missing evidence, never a passing check."""
    report = Report('drill-kit')
    for name, code, expired in results:
        if expired:
            report.error(name + ' exceeded its deadline; processes of that run may be left')
        elif code:
            report.add('tools/ci/run_drill_kit.py', 1, 'DRILL_' + name.upper(), f'{name} exited {code}')
    return report


def assess_toolchain(text, pin):
    report = Report('drill-toolchain')
    fields = text.strip().split()
    if len(fields) < 2 or fields[0] != 'rustc' or fields[1] != pin:
        report.add('tools/drill-kit', 1, 'DRILL_TOOLCHAIN', 'rustc in the kit folder differs from the root pin')
    return report


def assess_test_output(text, data, programs=False, allowed=None):
    if programs:
        counts = run_tests.parse_results(text, {'programs'}, {'programs': 'programs'})
        report = Report('drill-programs')
        if counts['programs'] is None:
            report.add('tools/drill-kit/tests/programs.rs', 1, 'DRILL_PROGRAMS_NOT_RUN', 'programs has no attributable result')
        elif counts['programs'] == 0:
            report.add('tools/drill-kit/tests/programs.rs', 1, 'DRILL_PROGRAMS_ZERO', 'programs executed zero tests')
        return report
    members = [package for package in data['packages'] if package['id'] in data['workspace_members']]
    names = {package['name'] for package in members}
    aliases = {}
    for package in members:
        for target in package['targets']:
            alias = target['name'].replace('-', '_')
            aliases[alias] = None if alias in aliases and aliases[alias] != package['name'] else package['name']
    return run_tests.assess(run_tests.parse_results(text, names, aliases), (allowed or set()) & names)


def main(run_step=step):
    arguments = parser(__doc__)
    arguments.add_argument('--work', required=True, type=Path)
    arguments.add_argument('--runs', type=Path, help=RUNS_HELP)
    args = arguments.parse_args()
    root, work = args.root.resolve(), args.work.resolve()
    prepare(root, work, marker=MARKER, marker_text=MARKER_TEXT)
    target = Path(os.environ.get('CARGO_TARGET_DIR', root / 'target'))
    target = (root / target).resolve()
    cargo_home = Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo')).resolve()
    roots = [(root, '<repository>'), (work, '<work>'), (target, '<target>'),
             (cargo_home, '<cargo>'), (root.parent, '<workspace>')]
    environment = dict(os.environ, CARGO_TARGET_DIR=str(target))
    runs = runs_folder(root, args.runs)
    if runs is not None:
        environment[RUNS_VARIABLE] = str(runs)
        roots.append((runs, '<runs>'))
    # The tests put their run folders into cargo's temporary folder of the target if no folder is named.
    check_parent(runs or target / 'tmp')
    identifier = uuid.uuid4().hex
    results = []
    outputs = {}
    commands_to_run = commands(root, target, runs)
    kit = next(directory for name, _, directory, _ in commands_to_run if name == 'tests')
    data = metadata(kit)
    for name, command, directory, limit in commands_to_run:
        code, expired = run_step(command, directory, work / f'step.{identifier}.{name}.log', environment, limit, roots)
        results.append((name, code, expired))
        outputs[name] = (code, expired, work / f'step.{identifier}.{name}.log')
    report = assess(results)
    for name in ('rustc', 'tests', 'programs'):
        code, expired, output = outputs[name]
        if code or expired:
            continue
        text = read(output)
        extra = (assess_toolchain(text, toml(root / 'rust-toolchain.toml')['toolchain']['channel'])
                 if name == 'rustc' else assess_test_output(text, data, programs=name == 'programs', allowed={fields[0] for _, fields in entries(root/'tools/ci/allow/no-tests.txt')}))
        report.findings.extend(extra.findings)
        report.errors.extend(extra.errors)
    # The imported redactor is also used for runner-owned operational diagnostics.
    report.errors = [redact(error, roots) for error in report.errors]
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
