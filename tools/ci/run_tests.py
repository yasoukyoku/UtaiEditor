"""Run Rust and Python tests and distinguish zero tests from a successful run."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, entries, metadata, parser, print_output, run, workspaces

PYTHON_TESTS = 'tools/ci/tests'
# How many Python test files run at the same time. They mostly wait for the programs that they start, so four are faster
# than two even on two processors; on sixteen, eight are no faster than four.
WORKERS = 4
# Seconds for one Python test file. The slowest takes about ten, and many times as long on a busy machine.
FILE_LIMIT = 600


def parse_results(text, names, target_packages=None):
    counts = {name: None for name in names}
    aliases = target_packages or {name.replace('-', '_'): name for name in names}
    current = None
    for line in text.splitlines():
        if re.search(r'\bRunning (?:unittests|tests[\\/])', line):
            match = re.search(r'[/\\]([^/\\()\s]+)-[0-9a-f]+(?:\.exe)?\)', line)
            current = None
            if match:
                executable = match.group(1)
                current = aliases.get(executable)
        elif match := re.search(r'\bDoc-tests\s+(\S+)', line):
            current = aliases.get(match.group(1).replace('-', '_'))
        elif line.startswith('test result:'):
            if current is not None:
                numbers = {label: int(value) for value, label in re.findall(
                    r'(\d+) (passed|failed|ignored|measured|filtered out)', line)}
                if 'passed' in numbers and 'failed' in numbers:
                    counts[current] = (counts[current] or 0) + sum(numbers.get(key, 0) for key in ('passed', 'failed', 'measured'))
            current = None
    return counts


def assess(counts, allowed, known_names=None):
    report = Report('tests')
    for name, count in sorted(counts.items()):
        state = 'NOT RUN' if count is None else 'ALLOW ZERO' if count == 0 and name in allowed else 'FAIL' if count == 0 else 'PASS'
        print(f'{name:<28} {str(count) if count is not None else "-":>5} {state}')
        if count is None:
            report.add(name, 1, 'TEST_NOT_RUN', 'no attributable test result was found')
        elif count == 0 and name not in allowed:
            report.add(name, 1, 'TEST_ZERO', 'package ran zero tests and has no reviewed exception')
    for name in sorted(allowed - (counts.keys() if known_names is None else known_names)):
        report.add('tools/ci/allow/no-tests.txt', 1, 'TEST_ALLOW_STALE', f'unknown workspace package: {name}')
    return report


def run_python_file(path, temporary):
    """Run one Python test file in a process and a temporary folder of its own. Returns its output, the counts of
    _test_file.py or None, the exit code or None if the file had to be ended, and the seconds that it took."""
    temporary.mkdir()
    result = temporary.with_suffix('.json')
    script = Path(__file__).resolve().with_name('_test_file.py')
    env = {**os.environ, **dict.fromkeys(('TEMP', 'TMP', 'TMPDIR'), str(temporary))}
    started = time.monotonic()
    # The programs that the tests started end with this process (see _test_file.py), and only then the pipe closes.
    with subprocess.Popen([sys.executable, '-I', '-B', str(script), str(path), str(result)], env=env, text=True,
                          encoding='utf-8', errors='replace', stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as process:
        try:
            output, code = process.communicate(timeout=FILE_LIMIT)[0], process.returncode
        except subprocess.TimeoutExpired:
            process.kill()
            output, code = process.communicate()[0], None
    seconds = time.monotonic() - started
    try:
        counts = json.loads(result.read_text(encoding='utf-8'))
    except (OSError, ValueError):
        counts = None
    return output, counts, code, seconds


def python_tests(root, report):
    """Run the Python test files side by side, and show the output of each in one piece, in the order of the names."""
    suite = root / PYTHON_TESTS
    if not suite.is_dir():
        report.error('Python test folder is missing')
        return
    paths = sorted(suite.glob('test_*.py'))
    total = dict.fromkeys(('tests', 'failures', 'errors', 'skipped'), 0)
    with (tempfile.TemporaryDirectory(prefix='utai-tests-', ignore_cleanup_errors=True,
                                      delete=os.environ.get('UTAI_KEEP_TEST_TMP') != '1') as temporary,
          ThreadPoolExecutor(WORKERS) as pool):
        outcomes = [pool.submit(run_python_file, path, Path(temporary) / path.stem) for path in paths]
        for path, outcome in zip(paths, outcomes):
            name = f'{PYTHON_TESTS}/{path.name}'
            try:
                output, counts, code, seconds = outcome.result()
            except OSError as exc:
                report.error(f'cannot run {name}: {exc.strerror}')
                continue
            found = '; '.join(f'{counts[kind]} {kind}' for kind in total) if counts else 'no result'
            print(f'\n== {path.name}: {found}; {seconds:.1f} s')
            print_output(output)
            for kind in total if counts else ():
                total[kind] += counts[kind]
            if code is None:
                report.add(name, 1, 'TEST_PYTHON_LIMIT', f'did not end within {FILE_LIMIT} s and was ended with all its processes')
            elif code or not counts:
                report.add(name, 1, 'TEST_PYTHON_CRASH', f'its process ended with exit code {code:#x}'
                           + ('' if counts else ' before its tests were over'))
            elif not counts['successful']:
                report.add(name, 1, 'TEST_PYTHON', 'Python tests failed; see the output of this file above')
            elif not counts['tests'] and not counts['skipped']:
                report.add(name, 1, 'TEST_PYTHON_ZERO', 'the file has no tests')
    print('\nPython: ' + '; '.join(f'{count} {kind}' for kind, count in total.items()))
    # A class whose setUpClass skips it counts as skipped and not as a test.
    if total['tests'] <= total['skipped']:
        report.add(PYTHON_TESTS, 1, 'TEST_PYTHON_ZERO', 'Python ran zero tests')


def main():
    ap = parser(__doc__)
    only = ap.add_mutually_exclusive_group()
    only.add_argument('--workspace', type=Path, help='run only Rust tests of this listed workspace')
    only.add_argument('--python', action='store_true', help='run only the Python tests')
    args = ap.parse_args()
    root = args.root.resolve()
    if args.python:
        report = Report('tests')
        python_tests(root, report)
        return report.finish()
    directory = root
    if args.workspace is not None:
        directory = (root / args.workspace).resolve()
        if directory not in {path.resolve() for _, path in workspaces(root)}:
            raise CouldNotRun('--workspace must name a listed workspace')
    known_names = set()
    for _, path in workspaces(root):
        if (path / 'Cargo.toml').is_file():
            listed = metadata(path)
            known_names.update(package['name'] for package in listed['packages'] if package['id'] in listed['workspace_members'])
    data = metadata(directory)
    names = {package['name'] for package in data['packages'] if package['id'] in data['workspace_members']}
    aliases = {}
    for package in data['packages']:
        if package['id'] not in data['workspace_members']:
            continue
        for target in package['targets']:
            alias = target['name'].replace('-', '_')
            if alias in aliases and aliases[alias] != package['name']:
                aliases[alias] = None
            else:
                aliases[alias] = package['name']
    allowed = {fields[0] for _, fields in entries(root / 'tools/ci/allow/no-tests.txt')}
    try:
        cargo = subprocess.run(['cargo', 'test', '--locked', '--offline', '--workspace', '--no-fail-fast'], cwd=directory,
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, encoding='utf-8', errors='replace')
    except OSError as exc:
        raise CouldNotRun(f'cannot start cargo test: {exc.strerror}') from exc
    report = assess(parse_results(cargo.stdout, names, aliases), allowed, known_names)
    if cargo.returncode:
        report.add('Cargo.toml', 1, 'TEST_CARGO', f'cargo test exited {cargo.returncode}')
        # Forward diagnostics, replacing the root so logs are suitable for publication.
        print(cargo.stdout.replace(str(root), '<repository>').replace(str(root.parent), '<workspace>'))
    if args.workspace is None:
        python_tests(root, report)
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
