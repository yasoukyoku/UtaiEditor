"""Keep the test harness from ending a process that it does not hold (docs/dev/ci.md).

A pid can belong to another program by the time it is used. The code listed in SCOPE drives real processes from outside, so
it ends one only through the handle it got when it started that process, or by asking the guardian. This check reads its text,
comments included: calls that end a process may stand only in the files of allow/process-end.txt, ways that name a process
by its number or name stand nowhere, and a process is opened only with rights that cannot end it.
"""
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import Report, entries, files, parser, read, run

SCOPE = ('crates/utai-harness', 'tools/drill-kit', 'tools/ci/run_ipc_smoke.py', 'tools/ci/run_drill_kit.py')
ALLOW = 'tools/ci/allow/process-end.txt'
PROSE = {'.md', '.lock'}

BY_NUMBER_OR_NAME = re.compile(
    r'taskkill|tskill|pkill|killall|killpg|Stop-Process|GetProcessById|GetProcessesByName|WTSTerminateProcess'
    r'|\bRmShutdown\b|\bEndTask\b|\bos\.kill\b|\bwmic\b|\bInvoke-(?:Cim|Wmi)Method\b|\bWin32_Process\b', re.IGNORECASE)
JOB = re.compile(r'\b(?:TerminateJobObject|OpenJobObject[AW]?|CreateJobObject[AW]?|AssignProcessToJobObject)\b')
THROUGH_HANDLE = re.compile(r'\b(?:Nt|Zw)?TerminateProcess\b|\b[Kk]ill\s*\(|::[Kk]ill\b|\bterminate\s*\(|\bsend_signal\s*\(')
# The rights must stand at the call; under another name the call would not be found.
OPEN = re.compile(r'\b(?:Nt|Zw)?OpenProcess\s*(?:\(([^,)]*)|as\b)')
STRONG = re.compile(r'\bPROCESS_(?:TERMINATE|ALL_ACCESS)\b|\bMAXIMUM_ALLOWED\b|\bGENERIC_(?:ALL|WRITE|EXECUTE)\b'
                    r'|\bDUPLICATE_SAME_ACCESS\b')
HARMLESS = {'PROCESS_QUERY_INFORMATION', 'PROCESS_QUERY_LIMITED_INFORMATION', 'PROCESS_SYNCHRONIZE', 'PROCESS_VM_READ'}


def line_of(text, offset):
    return text.count('\n', 0, offset) + 1


def check(root, scope=SCOPE):
    report = Report('process-end')
    allowed, used = {}, set()
    for number, fields in entries(root / ALLOW):
        if len(fields) != 2 or not fields[1].strip() or '*' in fields[0]:
            report.add(ALLOW, number, 'END_ALLOW_FORMAT', 'expected an exact path and reason')
        allowed[fields[0]] = number
    listed = [path for path in files(root) if path.suffix not in PROSE]
    for part in scope:
        inside = [path for path in listed if path.as_posix() == part or path.as_posix().startswith(part + '/')]
        if not inside:
            # A folder that was moved or renamed must not leave the check with nothing to read.
            report.add(part, 1, 'END_SCOPE_MISSING', 'no file to check here; correct SCOPE')
        for path in inside:
            text = read(root / path)
            for pattern, code, message in (
                    (BY_NUMBER_OR_NAME, 'END_BY_NUMBER', 'ends or finds a process by its number or name'),
                    (JOB, 'END_JOB_HANDLE', 'only the guardian holds a job'),
                    (STRONG, 'END_STRONG_RIGHT', 'a right that could end the process')):
                for hit in pattern.finditer(text):
                    report.add(path, line_of(text, hit.start()), code, f'{hit.group(0)}: {message}')
            for hit in OPEN.finditer(text):
                rights = {part.strip().rsplit('::', 1)[-1] for part in (hit.group(1) or '').split('|')}
                if not rights <= HARMLESS:
                    report.add(path, line_of(text, hit.start()), 'END_OPEN_RIGHTS',
                               'write the rights of OpenProcess here, by name, and only ' + ', '.join(sorted(HARMLESS)))
            ends = list(THROUGH_HANDLE.finditer(text))
            if ends and path.as_posix() in allowed:
                used.add(path.as_posix())
            elif ends:
                for hit in ends:
                    report.add(path, line_of(text, hit.start()), 'END_OUTSIDE_MODULE',
                               f'{hit.group(0)}: end a process only in a file of {ALLOW}')
    for path, number in allowed.items():
        if path not in used:
            report.add(ALLOW, number, 'END_ALLOW_STALE', 'allowed path is missing, outside the scope or ends nothing: ' + path)
    return report


def main():
    args = parser(__doc__.splitlines()[0]).parse_args()
    return check(args.root.resolve()).finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
