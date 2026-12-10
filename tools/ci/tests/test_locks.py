from support import CheckTest, FIXTURES


class LockTests(CheckTest):
    def test_prerelease(self):
        self.assert_cli_finding(self.cli('check_locks.py', root=FIXTURES / 'npm-prerelease'), 'LOCK_PRERELEASE')

    def test_range(self):
        self.assert_cli_finding(self.cli('check_locks.py', root=FIXTURES / 'npm-range'), 'NPM_EXACT')

    def test_lock_sync(self):
        self.assert_cli_finding(self.cli('check_locks.py', root=FIXTURES / 'npm-sync'), 'LOCK_SYNC')

    def test_updater(self):
        self.assert_cli_finding(self.cli('check_locks.py', root=FIXTURES / 'npm-updater'), 'NPM_UPDATER')

    def test_clean(self):
        result = self.cli('check_locks.py', root=FIXTURES / 'npm-clean')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
