"""Run the UI checks that need Node, in a work folder outside the working tree (ADR-0023; docs/dev/ui-audio-lint.md).

The script copies the tracked files of ui/, and the files of the rest of the repository that the UI checks read,
into WORK/tree; installs the locked packages there with lifecycle scripts disabled; and then runs ESLint, Stylelint
(the UI style sheets and the design kit), the type check, the production build into WORK/dist (its last step scans
the whole output for media, rule 10), the CSP check of the built pages, the builds of the slice, log, clock and lyric
test pages into WORK/slice-page, WORK/log-page, WORK/clock-page and WORK/lyric-page with their CSP checks, the lint
controls, the tripwire tests, the bridge tests and the tests of the slice, clock and lyric test pages. The test fixture
of the shell gates gets ESLint, the type check, a build into WORK/gates-page and the CSP check too, and
check_test_fixture.py must find it there and must not find it in WORK/dist.
Every step runs even when an earlier one fails, so one run lists every problem; only a failed install stops it. A step
that does not end within its time limit is ended with all its processes and counts as failed.

WORK must lie outside the repository. The script writes a marker file into it and refuses a folder that is not
empty and has no marker, so it only ever clears folders that it created. The installed packages are kept between
runs while the lock file and the Node version stay the same.

On Windows npm is a .cmd launcher, which runs through cmd.exe, and cmd.exe rewrites unquoted arguments that hold
characters such as & or %. So the steps that take a path (the build and the lint controls) run their tools with
node directly, and a work path that holds any of those characters is refused.
"""
import hashlib
import os
import re
import shutil
import signal
import subprocess
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, files, parser, read, run
from check_test_fixture import FIXTURE

MARKER = '.utai-ui-work'
# Characters that cmd.exe interprets in an unquoted argument.
CMD_SPECIAL = set('&|<>^%!()"')
STAMP = 'node_modules.stamp'
# Seconds for one step. The slowest takes about a minute; an install over a slow line may take longer.
STEP_LIMIT = 900
# What the UI checks read, as the starts of paths. Outside ui/: the design kit is linted with the UI style sheets, the
# lint controls compare the rule lists of the documentation with the implementation, the bridge tests and those of the
# clock test page read vectors that the Rust writer produced, the slice test page and its tests read the texts for
# users, and the test fixture of the shell gates uses the UI's configuration and its lyric test page.
INPUTS = ('ui/', 'docs/design/mockups/kit.css', 'docs/dev/ui-audio-lint.md', '.node-version', 'protocol/vectors/clock-',
          'protocol/vectors/pattern.', 'locales/', FIXTURE)
# What node --test prints at its end; its lines start with a symbol. It exits 0 when it finds no test file.
NODE_TESTS = (r'^\S*\s*tests [1-9]\d*\s*$', r'^\S*\s*fail 0\s*$')


def inside(path, parent):
    try:
        path.relative_to(parent)
        return True
    except ValueError:
        return False


def prepare(root, work, windows=os.name == 'nt'):
    if inside(work, root) or inside(root, work):
        raise CouldNotRun('the work folder must lie outside the repository, and the repository outside it')
    if windows and CMD_SPECIAL & set(str(work)):
        raise CouldNotRun('the work path holds a character that cmd.exe interprets (& | < > ^ % ! ( ) "); choose another')
    if work.exists():
        if not work.is_dir():
            raise CouldNotRun('the work path exists and is not a folder')
        if any(work.iterdir()) and not (work / MARKER).is_file():
            raise CouldNotRun(f'the work folder is not empty and has no {MARKER} marker; refusing to clear it')
    work.mkdir(parents=True, exist_ok=True)
    (work / MARKER).write_text('Work folder of a runner in tools/ci; its contents are regenerated on every run.\n',
                               encoding='utf-8')


def clear(path):
    if path.is_symlink() or path.is_file():
        path.unlink()
    elif path.exists():
        shutil.rmtree(path)


def copy_tree(root, tree, package, inputs):
    """Copy the tracked files whose paths start with one of inputs into tree, keeping the installed packages of the
    folder package. Returns the number of files copied."""
    modules = tree / package / 'node_modules'
    kept = tree.parent / 'node_modules.kept'
    clear(kept)
    if modules.is_dir() and not modules.is_symlink():
        modules.rename(kept)
    clear(tree)
    copied = 0
    for path in files(root):
        if not path.as_posix().startswith(inputs):
            continue
        target = tree / path
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(root / path, target)
        copied += 1
    if not (tree / package / 'package-lock.json').is_file():
        raise CouldNotRun(f'{package}/package-lock.json is not tracked')
    if kept.is_dir():
        kept.rename(modules)
    return copied


def tool(name):
    found = shutil.which(name)
    if found is None:
        raise CouldNotRun(f'{name} is not on PATH')
    return found


def end_tree(process):
    """End a process and everything it started. Node's test runner runs every test file in a process of its own."""
    if os.name == 'nt':
        subprocess.run(['taskkill', '/F', '/T', '/PID', str(process.pid)], stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL)
    else:
        os.killpg(process.pid, signal.SIGKILL)
    process.kill()


def step(label, args, cwd, env, limit=STEP_LIMIT):
    print(f'== {label}: {" ".join(Path(args[0]).name if i == 0 else a for i, a in enumerate(args))}', flush=True)
    try:
        process = subprocess.Popen(args, cwd=cwd, env=env, text=True, encoding='utf-8', errors='replace',
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True)
    except OSError as exc:
        raise CouldNotRun(f'cannot start {args[0]}: {exc.strerror}') from exc
    with process:
        try:
            output, status = process.communicate(timeout=limit)[0], process.returncode
        except subprocess.TimeoutExpired:
            end_tree(process)
            output = process.communicate()[0] + f'\n{label} did not end within {limit} s and was ended\n'
            status = 1
    print(output, end='' if output.endswith('\n') or not output else '\n', flush=True)
    return status, output


def checked_step(report, package, code, label, args, expected, cwd, env):
    """Run a step, and report it when it fails or when its output lacks a pattern of expected. Returns the output."""
    status, output = step(label, args, cwd, env)
    if status:
        report.add(package, 1, code, f'{label} failed; see the output above')
    else:
        for pattern in expected:
            if not re.search(pattern, output, re.MULTILINE):
                report.add(package, 1, code,
                           f'{label} exited 0, but its output lacks /{pattern}/; it may have checked nothing')
    return output


def arguments(description, more=None):
    """The options of a runner; `more` adds those of its own to the parser."""
    ap = parser(description)
    ap.add_argument('--work', type=Path, required=True, help='work folder outside the repository')
    ap.add_argument('--offline', action='store_true', help='install from the npm cache only')
    if more:
        more(ap)
    args = ap.parse_args()
    # The tools print symbols that a legacy console code page cannot encode; escape them instead of failing.
    sys.stdout.reconfigure(errors='backslashreplace')
    args.root, args.work = args.root.resolve(), args.work.resolve()
    return args


def install(args, report, package, inputs, code):
    """Fill the work folder and install the locked packages of the folder package there. Returns the copy of that
    folder and the environment for its steps, or None after a finding that leaves nothing to run."""
    root, work = args.root, args.work
    prepare(root, work)
    node, npm = tool('node'), tool('npm')
    env = os.environ.copy()
    env.update({'NO_COLOR': '1', 'FORCE_COLOR': '0', 'NO_UPDATE_NOTIFIER': '1', 'npm_config_update_notifier': 'false',
                'npm_config_fund': 'false', 'npm_config_audit': 'false'})
    version = subprocess.run([node, '--version'], capture_output=True, text=True).stdout.strip().lstrip('v')
    wanted = read(root / '.node-version').strip()
    if version != wanted:
        report.add('.node-version', 1, f'{code}_NODE_VERSION', f'Node {version} is running; this file names {wanted}')
        return None

    tree = work / 'tree'
    copied = copy_tree(root, tree, package, inputs)
    folder = tree / package
    print(f'{report.name}: copied {copied} tracked files into the work folder', flush=True)
    lock = (folder / 'package-lock.json').read_bytes()
    stamp = hashlib.sha256(lock + version.encode()).hexdigest()
    stamp_file = work / STAMP
    if ((folder / 'node_modules').is_dir() and stamp_file.is_file()
            and stamp_file.read_text(encoding='utf-8').strip() == stamp):
        print('== install: the installed packages match the lock; kept', flush=True)
    else:
        clear(stamp_file)
        clear(folder / 'node_modules')
        command = [npm, 'ci', '--ignore-scripts', '--no-audit', '--no-fund'] + (['--offline'] if args.offline else [])
        if step('install', command, folder, env)[0]:
            report.add(f'{package}/package-lock.json', 1, f'{code}_INSTALL', 'npm ci failed; see the output above')
            return None
        stamp_file.write_text(stamp + '\n', encoding='utf-8')
    return folder, env


def main():
    args = arguments(__doc__)
    root, work = args.root, args.work
    report = Report('ui')
    installed = install(args, report, 'ui', INPUTS, 'UI')
    if installed is None:
        return report.finish()
    ui, env = installed
    node, npm = tool('node'), tool('npm')

    dist = work / 'dist'
    slice_page = work / 'slice-page'
    log_page = work / 'log-page'
    clock_page = work / 'clock-page'
    lyric_page = work / 'lyric-page'
    gates_page = work / 'gates-page'
    controls = work / 'controls'
    for folder in (dist, slice_page, log_page, clock_page, lyric_page, gates_page, controls):
        clear(folder)
    # Each step passes only on exit status 0, and the steps whose tools can exit 0 without checking anything (a test
    # runner that finds no test file, a controls run that loads no case) must also print what they checked. ESLint,
    # Stylelint and tsc fail by themselves when they find no input, and the coverage case of the lint controls checks
    # that every source file and page gets the UI rules. The build and the controls take a path and run with node
    # directly, not through npm.cmd and cmd.exe; they run the same commands as the package's build and lint:controls
    # scripts.
    modules = ui / 'node_modules'
    vite = str(modules / 'vite' / 'bin' / 'vite.js')

    def python_check(script, option, tree):
        return [sys.executable, '-I', '-B', str(Path(__file__).resolve().parent / script), '--root', str(root), option,
                str(tree)]

    def csp(tree):
        return python_check('check_ui_csp.py', '--tree', tree)

    csp_seen = (r'^ui-csp: checked [1-9]\d* pages in the build output$',)
    outputs = {'UI_DIST_CSP': dist, 'UI_DIST_FIXTURE': dist, 'UI_SLICE_CSP': slice_page, 'UI_LOG_CSP': log_page,
               'UI_CLOCK_CSP': clock_page, 'UI_LYRIC_CSP': lyric_page, 'UI_FIXTURE_CSP': gates_page,
               'UI_FIXTURE_CONTROL': gates_page}

    def test_page(folder, out):
        # A test page takes the place of the UI's pages in a test, so it is built like them, as its own root.
        return [node, vite, 'build', folder, '--config', 'vite.config.ts', '--outDir', str(out), '--emptyOutDir']

    # The test fixture of the shell gates lies outside the package, whose scripts may not name it
    # (check_test_fixture.py), so its lint and its type check are steps of their own.
    fixture = f'../{FIXTURE}'

    steps = [
        ('UI_ESLINT', 'ESLint', [npm, 'run', 'lint'], ()),
        ('UI_STYLELINT', 'Stylelint', [npm, 'run', 'lint:css'], ()),
        ('UI_TYPECHECK', 'type check', [npm, 'run', 'typecheck'], ()),
        ('UI_BUILD', 'build', [node, vite, 'build', '--outDir', str(dist), '--emptyOutDir'], (r'built in ',)),
        ('UI_DIST_CSP', 'CSP of the built pages', csp(dist), csp_seen),
        ('UI_DIST_FIXTURE', 'no test fixture in the built pages', python_check('check_test_fixture.py', '--tree', dist),
         (r'^test-fixture: checked [1-9]\d* files of the output$',)),
        ('UI_SLICE_BUILD', 'build of the slice test page', test_page('test-pages/slice', slice_page), (r'built in ',)),
        ('UI_SLICE_CSP', 'CSP of the slice test page', csp(slice_page), csp_seen),
        ('UI_LOG_BUILD', 'build of the log test page', test_page('test-pages/log', log_page), (r'built in ',)),
        ('UI_LOG_CSP', 'CSP of the log test page', csp(log_page), csp_seen),
        ('UI_CLOCK_BUILD', 'build of the clock test page', test_page('test-pages/clock', clock_page), (r'built in ',)),
        ('UI_CLOCK_CSP', 'CSP of the clock test page', csp(clock_page), csp_seen),
        ('UI_LYRIC_BUILD', 'build of the lyric test page', test_page('test-pages/lyric', lyric_page), (r'built in ',)),
        ('UI_LYRIC_CSP', 'CSP of the lyric test page', csp(lyric_page), csp_seen),
        ('UI_FIXTURE_ESLINT', 'ESLint of the test fixture',
         [node, str(modules / 'eslint' / 'bin' / 'eslint.js'), '--max-warnings', '0', fixture], ()),
        ('UI_FIXTURE_TYPECHECK', 'type check of the test fixture',
         [node, str(modules / 'typescript' / 'bin' / 'tsc'), '-p', fixture], ()),
        ('UI_FIXTURE_BUILD', 'build of the test fixture', test_page(fixture, gates_page), (r'built in ',)),
        ('UI_FIXTURE_CSP', 'CSP of the test fixture', csp(gates_page), csp_seen),
        ('UI_FIXTURE_CONTROL', 'the check finds the test fixture in its own build',
         python_check('check_test_fixture.py', '--control', gates_page),
         (r'^test-fixture: found the marker in [1-9]\d* files of the fixture$',)),
        ('UI_LINT_CONTROLS', 'lint controls', [node, 'scripts/check-lint-controls.js', '--scratch', str(controls)],
         (r'^lint controls: [1-9]\d* cases, 0 failed$',)),
        ('UI_TRIPWIRE_TESTS', 'tripwire tests', [npm, 'run', 'test:tripwire'], NODE_TESTS),
        ('UI_BRIDGE_TESTS', 'bridge tests', [npm, 'run', 'test:bridge'], NODE_TESTS),
        ('UI_SLICE_TESTS', 'tests of the slice test page', [npm, 'run', 'test:slice'], NODE_TESTS),
        ('UI_CLOCK_TESTS', 'tests of the clock test page', [npm, 'run', 'test:clock'], NODE_TESTS),
        ('UI_LYRIC_TESTS', 'tests of the lyric test page', [npm, 'run', 'test:lyric'], NODE_TESTS),
    ]
    for code, label, command, expected in steps:
        if code in outputs and not outputs[code].is_dir():
            report.add('ui', 1, code, 'not run: the build produced no output folder')
            continue
        checked_step(report, 'ui', code, label, command, expected, ui, env)
    # The controls must refuse a scratch folder inside the package before they write anything: their own guard case
    # checks the refusal rules, and this step checks that the script applies them.
    inside = ui / 'src'
    label = 'lint controls refuse a scratch folder inside the package'
    status, output = step(label, [node, 'scripts/check-lint-controls.js', '--scratch', str(inside)], ui, env)
    left = sorted(p.name for p in inside.glob('lint-controls-*'))
    refused = 'must lie outside the UI package' in output
    if status != 2 or not refused or left:
        report.add('ui', 1, 'UI_LINT_CONTROLS_GUARD',
                   f'{label}: exit {status} (2 expected), refusal message {"present" if refused else "missing"}'
                   + (f', folders left in src: {", ".join(left)}' if left else ''))
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
