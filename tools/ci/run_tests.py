"""Run Rust and Python tests and distinguish zero tests from a successful run."""
import re
import subprocess
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, entries, metadata, parser, run, workspaces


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


def main():
    ap = parser(__doc__)
    ap.add_argument('--workspace', type=Path, help='run only Rust tests of this listed workspace')
    args = ap.parse_args()
    root = args.root.resolve()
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
    if args.workspace is not None:
        return report.finish()
    suite = root / 'tools/ci/tests'
    if not suite.is_dir():
        report.error('Python test folder is missing')
    else:
        import unittest
        # Isolated Python omits the script folder. Discovery explicitly inserts it.
        sys.path.insert(0, str(suite))
        loaded = unittest.defaultTestLoader.discover(str(suite), pattern='test_*.py')
        result = unittest.TextTestRunner(verbosity=2).run(loaded)
        print(f'Python: {result.testsRun} tests; {len(result.failures)} failures; {len(result.errors)} errors')
        if result.testsRun - len(result.skipped) == 0:
            report.add('tools/ci/tests', 1, 'TEST_PYTHON_ZERO', 'Python ran zero tests')
        elif not result.wasSuccessful():
            report.add('tools/ci/tests', 1, 'TEST_PYTHON', 'Python tests failed')
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
