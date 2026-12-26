"""Build and check real headless processes and the deliberately leaking control (docs/dev/harness.md)."""
import json
import os
import re
import shutil
import subprocess
import sys
import time
import uuid
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, parser, print_output, run

MARKER = '.utai-ipc-smoke-work'
MARKER_TEXT = 'Work folder of tools/ci/run_ipc_smoke.py.\n'
RUN_MARKER = 'smoke-run.marker'
EXPECTED_CONTROL = [('audio<->core', 'transport.stateChanged'), ('core<->test', 'transport.stateChanged')]
BUILD_LIMIT = 900
TEST_LIMIT = 600  # The programs of the drill kit need four minutes with one test thread.
SMOKE_LIMIT = 150  # Longer than the program's own 120-second watchdog.
# As in crates/utai-harness/src/run.rs, which refuses a longer parent itself.
RUNS_VARIABLE = 'UTAI_HARNESS_RUNS'
RUN_PARENT_MAX_BYTES = 70
RUNS_HELP = f'a short folder outside the repository for the run folders, made if it is missing; without it {RUNS_VARIABLE} names one'


def os_failure(call, error):
    return f'{call}: OS {getattr(error, "winerror", None) or error.errno or 0}'


def prepare(root, work, *, marker=MARKER, marker_text=MARKER_TEXT):
    if work == Path(work.anchor) or work.is_relative_to(root) or root.is_relative_to(work):
        raise CouldNotRun('the work folder must be outside the repository and cannot be its parent or a drive root')
    if work.exists():
        if not work.is_dir():
            raise CouldNotRun('the work path is not a folder')
        if any(work.iterdir()) and not (work / marker).is_file():
            raise CouldNotRun('the work folder is not empty and has no smoke marker' if marker == MARKER else 'the work folder is not empty and has no command marker')
        if (work / marker).exists() and (work / marker).read_text(encoding='utf-8') != marker_text:
            raise CouldNotRun('the work folder has a foreign smoke marker' if marker == MARKER else 'the work folder has a foreign command marker')
    work.mkdir(parents=True, exist_ok=True)
    if not (work / marker).exists():
        with (work / marker).open('x', encoding='utf-8', newline='\n') as output:
            output.write(marker_text)


def runs_folder(root, named):
    """The folder that --runs or the variable names for run folders, or None if neither does."""
    named = named or os.environ.get(RUNS_VARIABLE)
    if not named:
        return None
    runs = Path(named).resolve()
    if runs.is_relative_to(root):
        raise CouldNotRun('the folder of the runs must be outside the repository')
    runs.mkdir(parents=True, exist_ok=True)
    return runs


def check_parent(parent):
    """Refuses before the builds what the harness would refuse after them."""
    text = str(parent)
    size = len(os.fsencode(text))
    # The harness counts a network path in its extended form, \\?\UNC\server, which has six bytes more than \\server.
    if text.startswith('\\\\') and not text.startswith('\\\\?\\'):
        size += 6
    if size > RUN_PARENT_MAX_BYTES:
        raise CouldNotRun(f'the parent of the run folders has {size} bytes and may have {RUN_PARENT_MAX_BYTES}, so that the '
                          'crash socket of a run fits; name a shorter folder with --runs')


def redact(text, roots):
    for path, placeholder in sorted(roots, key=lambda item: len(str(item[0])), reverse=True):
        # Compilers may print escaped or forward-slash paths as well as native ones.
        for spelling in (str(path), str(path).replace('\\', '/'), str(path).replace('\\', '\\\\')):
            text = text.replace(spelling, placeholder)
    return text


def step(command, root, output, environment, limit, roots):
    started = time.monotonic()
    timed_out = False
    try:
        with output.open('xb') as stream:
            process = subprocess.Popen(command, cwd=root, env=environment, stdin=subprocess.DEVNULL,
                                       stdout=stream, stderr=subprocess.STDOUT,
                                       creationflags=subprocess.CREATE_NO_WINDOW if os.name == 'nt' else 0)
            try:
                code = process.wait(timeout=limit)
            except subprocess.TimeoutExpired:
                timed_out = True
                # This object retains the exact handle returned when the step was started.
                process.kill()
                try:
                    code = process.wait(timeout=5)
                except subprocess.TimeoutExpired as error:
                    raise CouldNotRun('held step process did not end within five seconds after its limit') from error
    except OSError as error:
        raise CouldNotRun(os_failure('start or end held step process', error)) from error
    seconds = time.monotonic() - started
    # Do not wait for pipe EOF: a descendant can still hold an inherited output handle.
    text = output.read_bytes().decode('utf-8', errors='replace')
    print_output(redact(text, roots) + ('' if text.endswith('\n') or not text else '\n'))
    if timed_out:
        print('Step deadline reached; processes of that run may be left. No process scan was attempted.')
    print(f'step {output.stem.rsplit(".", 1)[-1]}: exit {code}; {seconds:.3f}s')
    return code, timed_out


def load_result(parent):
    folders = list(parent.glob('h.*'))
    if len(folders) != 1 or not folders[0].is_dir():
        raise CouldNotRun('SMOKE_RESULT_MISSING: expected one new harness run folder')
    folder = folders[0]
    # The name of the folder has the first eight digits of the run id, its marker all of them.
    try:
        marker = (folder / 'harness.marker').read_text(encoding='utf-8')
    except (OSError, UnicodeError) as error:
        raise CouldNotRun('SMOKE_RESULT_RUN: the marker of the harness folder cannot be read') from error
    named = re.fullmatch('utai-harness\n([0-9a-f]{32})\n', marker)
    if named is None or folder.name != f'h.{named[1][:8]}':
        raise CouldNotRun('SMOKE_RESULT_RUN: the marker of the harness folder does not name its run')
    expected_run = named[1]
    try:
        result = json.loads((folder / 'result.json').read_text(encoding='utf-8'))
    except FileNotFoundError as error:
        raise CouldNotRun('SMOKE_RESULT_MISSING: result.json is missing') from error
    except (ValueError, UnicodeError) as error:
        raise CouldNotRun('SMOKE_RESULT_INVALID: result.json is not valid UTF-8 JSON') from error
    validate_result(result, expected_run)
    return result, expected_run


def validate_result(result, expected_run):
    if not isinstance(result, dict) or result.get('runId') != expected_run:
        raise CouldNotRun('SMOKE_RESULT_RUN: result.json belongs to another run')
    findings = result.get('findings')
    if not isinstance(findings, list) or any(not isinstance(item, dict) or not isinstance(item.get('code'), str) for item in findings):
        raise CouldNotRun('SMOKE_RESULT_INVALID: findings are missing or invalid')
    if type(result.get('exitCode')) is not int:
        raise CouldNotRun('SMOKE_RESULT_INVALID: exitCode is missing or invalid')
    if not isinstance(result.get('survivors'), list):
        raise CouldNotRun('SMOKE_RESULT_INVALID: survivors are missing or invalid')


def holds_root(result, roots):
    # Printed output is redacted, so a local path that the program wrote itself is only seen here.
    text = json.dumps(result, ensure_ascii=False)
    return redact(text, roots) != text


def assess_green(code, result, expected_run, roots):
    validate_result(result, expected_run)
    findings = []
    if code != 0:
        findings.append(('SMOKE_GREEN_EXIT', f'ordinary smoke exited {code}, expected 0'))
    if result['exitCode'] != code:
        findings.append(('SMOKE_RESULT_EXIT', 'recorded exit code differs from the process exit'))
    if result['findings']:
        findings.append(('SMOKE_GREEN_FINDINGS', 'ordinary smoke recorded findings'))
    if 'leakSamples' in result:
        findings.append(('SMOKE_GREEN_LEAK', 'ordinary smoke recorded leakSamples, which only the leaking engine reports'))
    if holds_root(result, roots):
        findings.append(('SMOKE_RESULT_PATH', 'result.json holds a local path'))
    return findings


def assess_control(code, result, expected_run, roots, expected=EXPECTED_CONTROL):
    validate_result(result, expected_run)
    findings = []
    if code == 0:
        findings.append(('CONTROL_PASSED', 'the leaking control passed'))
    elif code != 1:
        findings.append(('CONTROL_WRONG_EXIT', f'the leaking control exited {code}, expected 1'))
    if result['exitCode'] != code:
        findings.append(('SMOKE_RESULT_EXIT', 'recorded exit code differs from the process exit'))
    if result.get('leakSamples') is not True:
        findings.append(('CONTROL_ORDINARY_BUILD', 'the control did not record the leaking engine'))
    observed = []
    for item in result['findings']:
        if item['code'] == 'LINK_CEILING' and (item.get('link'), item.get('method')) in expected:
            observed.append((item.get('link'), item.get('end'), item.get('method')))
        elif item['code'] == 'LINK_BUDGET' and item.get('link') in {link for link, _ in expected}:
            continue
        else:
            findings.append(('CONTROL_UNEXPECTED_FINDING', 'control failed for a reason other than the expected message ceilings or budgets'))
    # Each end that wrote its own line reports the ceiling; whether a shell wrote one depends on how it ended.
    if not {(link, method) for link, _, method in observed} >= set(expected) or len(set(observed)) != len(observed):
        findings.append(('CONTROL_FINDINGS', 'the required ceiling findings are missing or repeated at one end'))
    if holds_root(result, roots):
        findings.append(('SMOKE_RESULT_PATH', 'result.json holds a local path'))
    return findings


def remove_passed(parent, work):
    resolved = parent.resolve()
    if resolved == work or not resolved.is_relative_to(work) or not (resolved / RUN_MARKER).is_file():
        raise CouldNotRun('refusing cleanup of an unowned smoke run parent')
    shutil.rmtree(resolved)


def main(run_step=step):
    arguments = parser(__doc__)
    arguments.add_argument('--work', required=True, type=Path)
    arguments.add_argument('--runs', type=Path, help=RUNS_HELP)
    args = arguments.parse_args()
    root, work = args.root.resolve(), args.work.resolve()
    prepare(root, work)
    target = Path(os.environ.get('CARGO_TARGET_DIR', root / 'target'))
    target = (root / target).resolve() if not target.is_absolute() else target.resolve()
    cargo_home = Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo')).resolve()
    roots = [(root, '<repository>'), (work, '<work>'), (target, '<target>'), (cargo_home, '<cargo>'), (root.parent, '<workspace>')]
    report = Report('ipc-smoke')
    identifier = uuid.uuid4().hex
    environment = os.environ.copy()
    environment['CARGO_TARGET_DIR'] = str(target)
    runs = runs_folder(root, args.runs)
    if runs is not None:
        environment[RUNS_VARIABLE] = str(runs)
        roots.append((runs, '<runs>'))
    holder = runs or work
    parents = {name: holder / f'r.{identifier[:8]}.{name}' for name in ('green', 'control')}
    # The harness tests put their run folders into cargo's temporary folder of the target if no folder is named.
    for parent in (runs or target / 'tmp', *parents.values()):
        check_parent(parent)

    def execute(name, command, limit, env=environment):
        code, timed_out = run_step(command, root, work / f'step.{identifier}.{name}.log', env, limit, roots)
        if timed_out:
            report.error(f'{name} exceeded its deadline; processes of that run may be left')
        return code, timed_out

    ordinary = ['cargo', 'build', '--offline', '--locked', '-p', 'utai-guardian', '-p', 'utai-core', '-p', 'utai-audio-engine', '-p', 'utai-test-child', '-p', 'utai-harness',
                '--features', 'utai-guardian/diag,utai-core/diag,utai-audio-engine/diag']
    code, expired = execute('build', ordinary, BUILD_LIMIT)
    if code or expired:
        report.error('diagnostic programs could not be built')
        return report.finish()
    leak_environment = dict(environment, CARGO_TARGET_DIR=str(target / 'leak-control'))
    code, expired = execute('leak-build', ['cargo', 'build', '--offline', '--locked', '-p', 'utai-audio-engine', '--features', 'diag,leak-samples'], BUILD_LIMIT, leak_environment)
    if code or expired:
        report.error('the isolated leaking engine could not be built')
        return report.finish()
    # The test configuration is built under the build limit first, so that the test limit covers only the tests.
    tests = ['cargo', 'test', '--offline', '--locked', '-p', 'utai-harness', '--features', 'diag-programs']
    code, expired = execute('tests-build', [*tests, '--no-run'], BUILD_LIMIT)
    if code and not expired:
        report.add('tools/ci/run_ipc_smoke.py', 1, 'SMOKE_HARNESS_TESTS', f'harness tests could not be built, exit {code}')
    elif not expired:
        code, expired = execute('tests', tests, TEST_LIMIT)
        if code and not expired:
            report.add('tools/ci/run_ipc_smoke.py', 1, 'SMOKE_HARNESS_TESTS', f'harness tests exited {code}')
    executable = target / 'debug' / 'ipc-bytes-smoke.exe'
    for name, judge, extra in [('green', assess_green, []), ('control', assess_control, ['--audio', str(target / 'leak-control' / 'debug' / 'audio.exe')])]:
        parent = parents[name]
        parent.mkdir()
        (parent / RUN_MARKER).write_text(identifier + '\n', encoding='utf-8', newline='\n')
        code, expired = execute(name, [str(executable), '--programs', str(target / 'debug'), '--runs', str(parent), '--keep', *extra], SMOKE_LIMIT)
        if code == 3:
            report.error(f'{name} checks could not begin (exit 3)')
        if expired:
            continue
        try:
            result, expected_run = load_result(parent)
            for finding_code, detail in judge(code, result, expected_run, roots):
                report.add('result.json', 1, finding_code, detail)
        except CouldNotRun as error:
            report.error(str(error))
    if not report.findings and not report.errors:
        for parent in parents.values():
            remove_passed(parent, holder)
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
