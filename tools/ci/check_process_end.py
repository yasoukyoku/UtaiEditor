"""Keep the test harness from ending a process that it does not hold (docs/dev/ci.md).

A pid can belong to another program by the time it is used. The code listed in SCOPE drives real processes from outside, so
it ends one only through the handle it got when it started that process, or by asking the guardian. This check reads its text,
comments included: calls that end a process may stand only in the files of allow/process-end.txt, ways that name a process
by its number or name stand nowhere, and a process is opened only with rights that cannot end it. The one file of
allow/process-crash.txt may start a thread in another process, which crashes it, and may ask for the rights of that call.
The one file of allow/process-job.txt may create a job for a process that it starts, so that this process ends with it;
opening or ending a job and putting a running process into one stand nowhere.
"""
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import Report, entries, files, parser, read, run

SCOPE = ('crates/utai-harness', 'tools/drill-kit', 'tools/ci/run_ipc_smoke.py', 'tools/ci/run_drill_kit.py')
ALLOW = 'tools/ci/allow/process-end.txt'
ALLOW_CRASH = 'tools/ci/allow/process-crash.txt'
ALLOW_JOB = 'tools/ci/allow/process-job.txt'
PROSE = {'.md', '.lock'}

BY_NUMBER_OR_NAME = re.compile(
    r'taskkill|tskill|pkill|killall|killpg|Stop-Process|GetProcessById|GetProcessesByName|WTSTerminateProcess'
    r'|\bRmShutdown\b|\bEndTask\b|\bos\.kill\b|\bwmic\b|\bInvoke-(?:Cim|Wmi)Method\b|\bWin32_Process\b', re.IGNORECASE)
JOB = re.compile(r'\b(?:TerminateJobObject|OpenJobObject[AW]?|AssignProcessToJobObject)\b')
NEW_JOB = re.compile(r'\bCreateJobObject[AW]?\b')
THROUGH_HANDLE = re.compile(r'\b(?:Nt|Zw)?TerminateProcess\b|\b[Kk]ill\s*\(|::[Kk]ill\b|\bterminate\s*\(|\bsend_signal\s*\(')
# On Windows 11 build 26300 a handle with query rights alone was enough for this call, so the rights do not hold it back.
REMOTE_THREAD = re.compile(r'\b(?:CreateRemoteThread(?:Ex)?|(?:Nt|Zw)CreateThreadEx|RtlCreateUserThread)\b')
# The rights must stand at the call; under another name the call would not be found.
OPEN = re.compile(r'\b(?:Nt|Zw)?OpenProcess\s*(?:\(([^,)]*)|as\b)')
STRONG = re.compile(r'\bPROCESS_(?:TERMINATE|ALL_ACCESS)\b|\bMAXIMUM_ALLOWED\b|\bGENERIC_(?:ALL|WRITE|EXECUTE)\b'
                    r'|\bDUPLICATE_SAME_ACCESS\b')
HARMLESS = {'PROCESS_QUERY_INFORMATION', 'PROCESS_QUERY_LIMITED_INFORMATION', 'PROCESS_SYNCHRONIZE', 'PROCESS_VM_READ'}
CRASH = {'PROCESS_CREATE_THREAD', 'PROCESS_VM_OPERATION', 'PROCESS_VM_WRITE'}


def line_of(text, offset):
    return text.count('\n', 0, offset) + 1


def allowed_paths(root, name, report):
    allowed = {}
    for number, fields in entries(root / name):
        if len(fields) != 2 or not fields[1].strip() or '*' in fields[0]:
            report.add(name, number, 'END_ALLOW_FORMAT', 'expected an exact path and reason')
        allowed[fields[0]] = number
    return allowed


def check(root, scope=SCOPE):
    report = Report('process-end')
    lists = {name: allowed_paths(root, name, report) for name in (ALLOW, ALLOW_CRASH, ALLOW_JOB)}
    used = set()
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
            rights_here = HARMLESS | CRASH if path.as_posix() in lists[ALLOW_CRASH] else HARMLESS
            for hit in OPEN.finditer(text):
                rights = {part.strip().rsplit('::', 1)[-1] for part in (hit.group(1) or '').split('|')}
                if not rights <= rights_here:
                    report.add(path, line_of(text, hit.start()), 'END_OPEN_RIGHTS',
                               'write the rights of OpenProcess here, by name, and only ' + ', '.join(sorted(rights_here)))
            for pattern, name, code, what in (
                    (THROUGH_HANDLE, ALLOW, 'END_OUTSIDE_MODULE', 'end a process'),
                    (REMOTE_THREAD, ALLOW_CRASH, 'END_OUTSIDE_MODULE', 'crash a process'),
                    (NEW_JOB, ALLOW_JOB, 'END_JOB_HANDLE', 'create a job')):
                for hit in pattern.finditer(text):
                    if path.as_posix() in lists[name]:
                        used.add((name, path.as_posix()))
                    else:
                        report.add(path, line_of(text, hit.start()), code,
                                   f'{hit.group(0)}: {what} only in a file of {name}')
    for name, allowed in lists.items():
        for path, number in allowed.items():
            if (name, path) not in used:
                report.add(name, number, 'END_ALLOW_STALE',
                           'allowed path is missing, outside the scope or has no such call: ' + path)
    return report


def main():
    args = parser(__doc__.splitlines()[0]).parse_args()
    return check(args.root.resolve()).finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
