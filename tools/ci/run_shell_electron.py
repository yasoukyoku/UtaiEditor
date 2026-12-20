"""Run the checks of the Electron shell that need Node, in a work folder outside the working tree (docs/dev/ci.md).

The script copies the tracked files of shell/electron, and those of ui/ and protocol/ that it imports or reads, into
WORK/tree; installs the locked packages there with lifecycle scripts disabled; and then runs ESLint, the lint controls,
the type check, the unit tests, the pipe tests with the programs of PROGRAMS, the build of the two scripts into
WORK/build, the assembly of the program from ARCHIVE and the Node-API module in PROGRAMS into WORK/assembled, and the
starts that the program must refuse, in WORK/checks. Every step runs even when an earlier one fails; only a failed
install stops the run, and a step that needs the build is not run without it. Each step must show what it looked at. A
missing program, module or archive ends the run with code 2 before anything runs.

WORK follows the rules of run_ui.py, whose functions this script uses. Give each of the two a folder of its own, because
a run clears the packages that the other one installed.
"""
import json
from pathlib import Path
import re
import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, read, run
from run_ui import NODE_TESTS, arguments, checked_step, clear, install, step, tool

PACKAGE = 'shell/electron'
INPUTS = ('shell/electron/', 'ui/', 'protocol/')
TEST_CONTROLS = 'tests/controls'
KINDS = {'fail', 'cancelled', 'skipped', 'todo', 'suites', 'files'}
# Shell B's Node-API module, as cargo names it; the pipe tests load it, and the assembly and the refused starts take it,
# from the folder of PROGRAMS.
MODULE = 'utai_pipe_node.dll'
# What the run needs from a cargo build: the programs that the pipe tests start and the module through which they open
# the pipes, which they find through the folder in this variable (shell/electron/tests/pipes).
PROGRAMS = ('stand-in-core.exe', 'UtaiEditor.exe', 'utai-core.exe', MODULE)
PROGRAMS_VARIABLE = 'UTAI_TEST_PROGRAMS'
# What the scripts of tools/dev print at their end.
PACKED = r'^packed: \S+ \S+ with [1-9]\d* scripts and [1-9]\d* fuses$'
REFUSED_STARTS = r'^electron checks: [1-9]\d* cases, 0 failed$'


def more_options(ap):
    ap.add_argument('--programs', type=Path, required=True,
                    help=f'the folder of a cargo build with {", ".join(PROGRAMS)}, for the pipe tests and the '
                         'assembly')
    ap.add_argument('--electron', type=Path, required=True,
                    help="Electron's release archive for win32-x64, of the version in the package's lock")


def check_inputs(args):
    """The programs and the archive are inputs: without one of them the run would check less, so it does not start."""
    missing = [name for name in PROGRAMS if not (args.programs / name).is_file()]
    if missing:
        raise CouldNotRun(f'the folder of --programs lacks {", ".join(missing)}')
    if not args.electron.is_file():
        raise CouldNotRun(f'the archive of --electron, {args.electron.name}, is not a file')


def lint(report, node, shell, work, env):
    # ESLint prints nothing for a clean run. Its JSON names every file that it looked at.
    result = work / 'eslint.json'
    clear(result)
    step('ESLint', [node, 'node_modules/eslint/bin/eslint.js', '--format', 'json', '--output-file', str(result), '.'],
         shell, env)
    checked = {Path(file['filePath']).relative_to(shell).as_posix(): file['messages']
               for file in (json.loads(read(result)) if result.is_file() else [])}
    for path, messages in checked.items():
        for message in messages:
            report.add(f'{PACKAGE}/{path}', message['line'], 'SHELL_ELECTRON_ESLINT',
                       f'{message["ruleId"]}: {message["message"]}')
    sources = sum(path.startswith('src/') for path in checked)
    print(f'ESLint checked {len(checked)} files, {sources} of them in src', flush=True)
    if not sources:
        report.add(PACKAGE, 1, 'SHELL_ELECTRON_ESLINT', 'ESLint checked no file in src; see the output above')


def not_passed(output):
    """What node --test shows of tests that did not run and pass: those of KINDS that it has, with their counts. Node
    exits 0 for skipped tests and for todo tests, even when a todo test fails. It counts no test of a skipped suite, so
    the unit tests use no suites. A file that has no test or ends its process is one passed test named like the file."""
    counts = dict(re.findall(r'^\S*\s*(fail|cancelled|skipped|todo|suites) ([1-9]\d*)\s*$', output, re.MULTILINE))
    files = re.findall(r'^\S+ \S+\.ts \(', output, re.MULTILINE)
    return {**counts, 'files': len(files)} if files else counts


def node_tests(report, code, label, command, shell, env):
    """A run of node --test that must show at least one test, and no test that did not run and pass."""
    output = checked_step(report, PACKAGE, code, label, command, NODE_TESTS, shell, env)
    counts = not_passed(output)
    if counts:
        report.add(PACKAGE, 1, code,
                   f'every {label[:-1]} must run and pass, in no suite, and every file must have one; '
                   + ', '.join(f'{kind}: {count}' for kind, count in counts.items()))


def unit_tests(report, node, npm, shell, env):
    node_tests(report, 'SHELL_ELECTRON_TESTS', 'unit tests', [npm, 'test'], shell, env)
    _, output = step('control of the unit tests, whose tests do not pass',
                     [node, '--test', f'{TEST_CONTROLS}/not-passed.ts', f'{TEST_CONTROLS}/no-test.ts'], shell, env)
    unseen = KINDS - not_passed(output).keys()
    if unseen:
        report.add(f'{PACKAGE}/{TEST_CONTROLS}', 1, 'SHELL_ELECTRON_TEST_CONTROL',
                   f'the unit test step would not notice these kinds of tests: {", ".join(sorted(unseen))}')


def build_and_assemble(report, args, node, shell, env):
    """The two scripts with Vite, the program from the archive, and the starts that the program must refuse. The scripts
    of tools/dev are those of the tree under check; they take paths, so none of this runs through npm."""
    work, dev = args.work, args.root / 'tools' / 'dev'
    build, assembled, checks = work / 'build', work / 'assembled', work / 'checks'
    for folder in (build, assembled, checks):
        clear(folder)
    checked_step(report, PACKAGE, 'SHELL_ELECTRON_BUILD', 'build',
                 [node, str(shell / 'node_modules' / 'vite' / 'bin' / 'vite.js'), 'build', '--outDir', str(build),
                  '--emptyOutDir'], (r'built in ',), shell, env)
    if build.is_dir():
        print(f'build: {", ".join(sorted(path.name for path in build.iterdir()))}', flush=True)
    python = [sys.executable, '-X', 'utf8', '-I', '-B']
    archive = ['--electron', str(args.electron), '--package', str(shell), '--build', str(build),
               '--module', str(args.programs / MODULE)]
    steps = [
        ('SHELL_ELECTRON_ASSEMBLY', 'assembly', [*python, str(dev / 'electron_package.py'), *archive,
                                                 '--out', str(assembled)], (PACKED,)),
        ('SHELL_ELECTRON_REFUSED_STARTS', 'refused starts', [*python, str(dev / 'electron_checks.py'), *archive,
                                                            '--work', str(checks)], (REFUSED_STARTS,)),
    ]
    for code, label, command, expected in steps:
        if not build.is_dir():
            report.add(PACKAGE, 1, code, f'{label} not run: the build produced no output folder')
            continue
        checked_step(report, PACKAGE, code, label, command, expected, shell, env)


def main():
    args = arguments(__doc__, more_options)
    args.programs, args.electron = args.programs.resolve(), args.electron.resolve()
    check_inputs(args)
    report = Report('shell-electron')
    installed = install(args, report, PACKAGE, INPUTS, 'SHELL_ELECTRON')
    if installed is None:
        return report.finish()
    shell, env = installed
    node, npm = tool('node'), tool('npm')
    lint(report, node, shell, args.work, env)
    checked_step(report, PACKAGE, 'SHELL_ELECTRON_LINT_CONTROLS', 'lint controls',
                 [node, 'scripts/check-lint-controls.js'], (r'^lint controls: [1-9]\d* cases, 0 failed$',), shell, env)
    checked_step(report, PACKAGE, 'SHELL_ELECTRON_TYPECHECK', 'type check',
                 [npm, 'run', 'typecheck', '--', '--extendedDiagnostics'], (r'^Lines of TypeScript: +[1-9]\d*$',),
                 shell, env)
    unit_tests(report, node, npm, shell, env)
    # The folder goes in a variable, not as an argument, because npm's launcher passes arguments through cmd.exe.
    node_tests(report, 'SHELL_ELECTRON_PIPE_TESTS', 'pipe tests', [npm, 'run', 'test:pipes'], shell,
               {**env, PROGRAMS_VARIABLE: str(args.programs)})
    build_and_assemble(report, args, node, shell, env)
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
