from support import CheckTest
from check_process_end import ALLOW, ALLOW_CRASH, ALLOW_JOB, check

SCOPE = ('crates/h', 'tools/smoke.py')
END = 'pub fn end(c: &mut Child) { c.kill().unwrap(); }\n'
CRASH = ('OpenProcess(\n    PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_READ\n'
         '        | PROCESS_VM_WRITE,\n    0, pid)\nCreateRemoteThread(h)\n')
GOOD = {
    'crates/h/src/end.rs': END,
    'crates/h/src/crash.rs': CRASH,
    'crates/h/src/job.rs': 'CreateJobObjectW(a, b)\n',
    'crates/h/src/open.rs': 'OpenProcess(\n    PROCESS_QUERY_LIMITED_INFORMATION | Threading::PROCESS_SYNCHRONIZE,\n    0, pid)\n'
                            'client.request("diag.kill", &params)\n',
    'crates/h/README.md': 'Never taskkill.\n',
    'tools/smoke.py': 'process.terminate()\nprocess.kill()\n',
    'src/other.rs': 'taskkill; TerminateProcess(PROCESS_ALL_ACCESS)\n',
    ALLOW: '# c\ncrates/h/src/end.rs\treason\ntools/smoke.py\treason\n',
    ALLOW_CRASH: 'crates/h/src/crash.rs\treason\n',
    ALLOW_JOB: 'crates/h/src/job.rs\treason\n',
}


class ProcessEndTests(CheckTest):
    def findings(self, changes=None):
        root = self.scratch()
        for name, text in {**GOOD, **(changes or {})}.items():
            if text is not None:
                (root / name).parent.mkdir(parents=True, exist_ok=True)
                (root / name).write_text(text, encoding='utf-8')
        return [(path, line, code) for path, line, code, _ in check(root, SCOPE).findings]

    def test_good_tree_passes(self):
        self.assertEqual(self.findings(), [])

    def test_ways_that_never_stand_in_the_scope(self):
        # Also in the file that may end processes, and in a comment.
        for text, code in (
                ('Command::new("taskkill")', 'END_BY_NUMBER'), ('# TASKKILL /PID', 'END_BY_NUMBER'),
                ('Stop-Process -Id 1', 'END_BY_NUMBER'), ('os.kill(pid, 9)', 'END_BY_NUMBER'),
                ('os.killpg(pid, 9)', 'END_BY_NUMBER'), ('[Diagnostics.Process]::GetProcessById(1)', 'END_BY_NUMBER'),
                ('GetProcessesByName("a")', 'END_BY_NUMBER'), ('WTSTerminateProcess(s, 1, 1)', 'END_BY_NUMBER'),
                ('RmShutdown(s, 1, f)', 'END_BY_NUMBER'), ('EndTask(w, 0, 1)', 'END_BY_NUMBER'),
                ('tskill 1', 'END_BY_NUMBER'), ('pkill audio', 'END_BY_NUMBER'), ('killall audio', 'END_BY_NUMBER'),
                ('wmic process 1 delete', 'END_BY_NUMBER'),
                ('Invoke-CimMethod -MethodName Terminate', 'END_BY_NUMBER'), ('Invoke-WmiMethod', 'END_BY_NUMBER'),
                ('Get-CimInstance Win32_Process', 'END_BY_NUMBER'), ('OpenJobObjectW(a, 0, n)', 'END_JOB_HANDLE'),
                ('MAXIMUM_ALLOWED', 'END_STRONG_RIGHT'), ('GENERIC_ALL', 'END_STRONG_RIGHT'),
                ('TerminateJobObject(job, 1)', 'END_JOB_HANDLE'), ('CreateJobObjectW(a, b)', 'END_JOB_HANDLE'),
                ('AssignProcessToJobObject(j, p)', 'END_JOB_HANDLE'), ('let r = PROCESS_TERMINATE;', 'END_STRONG_RIGHT'),
                ('let r = PROCESS_ALL_ACCESS;', 'END_STRONG_RIGHT'), ('DUPLICATE_SAME_ACCESS', 'END_STRONG_RIGHT')):
            with self.subTest(text):
                found = self.findings({'crates/h/src/end.rs': END + text + '\n'})
                self.assertIn(('crates/h/src/end.rs', 2, code), found)
                self.assertEqual({path for path, _, _ in found}, {'crates/h/src/end.rs'})

    def test_rights_are_written_at_the_call(self):
        for argument in ('0x1', 'rights', 'PROCESS_SYNCHRONIZE | 1', 'PROCESS_SET_INFORMATION'):
            with self.subTest(argument):
                found = self.findings({'crates/h/src/open.rs': f'\nOpenProcess({argument}, 0, pid)\n'})
                self.assertEqual(found, [('crates/h/src/open.rs', 2, 'END_OPEN_RIGHTS')])
        found = self.findings({'crates/h/src/open.rs': '\nuse threading::OpenProcess as open;\n'})
        self.assertEqual(found, [('crates/h/src/open.rs', 2, 'END_OPEN_RIGHTS')])

    def test_an_end_outside_the_listed_files(self):
        for text in ('child.kill()', 'child.kill ()', 'Child::kill', 'TerminateProcess(h, 1)', 'NtTerminateProcess(h, 1)',
                     'process.terminate()', 'process.send_signal(15)', '$p.Kill()', '[Process]::Kill'):
            with self.subTest(text):
                found = self.findings({'crates/h/tests/t.rs': '\n' + text + '\n'})
                self.assertEqual(found, [('crates/h/tests/t.rs', 2, 'END_OUTSIDE_MODULE')])

    def test_a_remote_thread_and_its_rights_only_in_the_listed_file(self):
        path = 'crates/h/src/open.rs'
        self.assertEqual(self.findings({path: '\n' + CRASH}), [(path, 2, 'END_OPEN_RIGHTS'), (path, 6, 'END_OUTSIDE_MODULE')])
        # The call alone, with a handle that some other code opened with query rights.
        for call in ('CreateRemoteThread(h)', 'CreateRemoteThreadEx(h)', 'NtCreateThreadEx(h)', 'RtlCreateUserThread(h)'):
            with self.subTest(call):
                self.assertEqual(self.findings({path: '\n' + call + '\n'}), [(path, 2, 'END_OUTSIDE_MODULE')])
        # The listed file gets these three rights and no other, by name.
        crash = 'crates/h/src/crash.rs'
        for rights in ('PROCESS_CREATE_THREAD | PROCESS_SET_INFORMATION', 'rights', '0x43a'):
            with self.subTest(rights):
                found = self.findings({crash: f'OpenProcess({rights}, 0, pid)\nCreateRemoteThread(h)\n'})
                self.assertEqual(found, [(crash, 1, 'END_OPEN_RIGHTS')])
        self.assertIn((crash, 1, 'END_STRONG_RIGHT'),
                      self.findings({crash: 'OpenProcess(PROCESS_TERMINATE, 0, pid)\nCreateRemoteThread(h)\n'}))
        # Neither list stands in for the other one.
        end = 'crates/h/src/end.rs'
        self.assertEqual(self.findings({crash: CRASH + 'TerminateProcess(h, 1)\n'}), [(crash, 6, 'END_OUTSIDE_MODULE')])
        self.assertEqual(self.findings({end: END + CRASH}), [(end, 2, 'END_OPEN_RIGHTS'), (end, 6, 'END_OUTSIDE_MODULE')])
        # An entry without its call is stale, so the rights do not outlive it.
        found = self.findings({crash: 'OpenProcess(PROCESS_CREATE_THREAD, 0, pid)\n'})
        self.assertEqual(found, [(ALLOW_CRASH, 1, 'END_ALLOW_STALE')])

    def test_a_job_only_in_the_listed_file_and_only_a_new_one(self):
        job = 'crates/h/src/job.rs'
        text = GOOD[job]
        for name in ('crates/h/src/open.rs', 'crates/h/src/end.rs', 'crates/h/src/crash.rs'):
            with self.subTest(name):
                line = GOOD[name].count('\n') + 1
                self.assertEqual(self.findings({name: GOOD[name] + text}), [(name, line, 'END_JOB_HANDLE')])
        for call in ('TerminateJobObject(job, 1)', 'OpenJobObjectW(a, 0, n)', 'AssignProcessToJobObject(j, p)'):
            with self.subTest(call):
                self.assertEqual(self.findings({job: text + call + '\n'}), [(job, 2, 'END_JOB_HANDLE')])
        self.assertEqual(self.findings({job: text + 'TerminateProcess(h, 1)\n'}), [(job, 2, 'END_OUTSIDE_MODULE')])
        self.assertEqual(self.findings({job: '\n'}), [(ALLOW_JOB, 1, 'END_ALLOW_STALE')])

    def test_an_empty_scope_is_a_finding(self):
        found = self.findings({'tools/smoke.py': None, ALLOW: 'crates/h/src/end.rs\treason\n'})
        self.assertEqual(found, [('tools/smoke.py', 1, 'END_SCOPE_MISSING')])

    def test_the_list(self):
        listed = GOOD[ALLOW]
        self.assertEqual(self.findings({ALLOW: listed + 'crates/h/src/open.rs\treason\n'}), [(ALLOW, 4, 'END_ALLOW_STALE')])
        self.assertEqual(self.findings({ALLOW: listed + 'src/other.rs\treason\n'}), [(ALLOW, 4, 'END_ALLOW_STALE')])
        self.assertIn((ALLOW, 3, 'END_ALLOW_FORMAT'), self.findings({ALLOW: listed.replace('smoke.py\treason', 'smoke.py')}))
