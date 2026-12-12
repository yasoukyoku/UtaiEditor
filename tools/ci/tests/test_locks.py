from support import CheckTest, FIXTURES


class LockTests(CheckTest):
    def test_prerelease(self):
        self.assert_cli_finding(self.cli('check_locks.py', root=FIXTURES / 'npm-prerelease'), 'LOCK_PRERELEASE')

    def test_build_metadata(self):
        # wasi 0.11.1+wasi-snapshot-preview1 is a release; a pre-release stays one whatever follows its plus sign.
        self.assertNotIn('LOCK_PRERELEASE', self.cli('check_locks.py', root=FIXTURES / 'npm-build-metadata').stdout)
        result = self.cli('check_locks.py', root=FIXTURES / 'npm-prerelease-metadata')
        self.assert_cli_finding(result, 'LOCK_PRERELEASE')

    def test_range(self):
        self.assert_cli_finding(self.cli('check_locks.py', root=FIXTURES / 'npm-range'), 'NPM_EXACT')

    def test_lock_sync(self):
        self.assert_cli_finding(self.cli('check_locks.py', root=FIXTURES / 'npm-sync'), 'LOCK_SYNC')

    def test_updater(self):
        self.assert_cli_finding(self.cli('check_locks.py', root=FIXTURES / 'npm-updater'), 'NPM_UPDATER')

    def test_audio_package(self):
        # UI lint rule 6: a direct audio library dependency.
        self.assert_cli_finding(self.cli('check_locks.py', root=FIXTURES / 'npm-audio'), 'NPM_AUDIO')

    def test_audio_package_pattern(self):
        # UI lint rule 6: a transitive package matched by a name pattern (@ffmpeg/*), nested in the lock.
        result = self.cli('check_locks.py', root=FIXTURES / 'npm-audio-pattern')
        self.assert_cli_finding(result, 'NPM_AUDIO')
        self.assertIn('@ffmpeg/ffmpeg', result.stdout)

    def test_clean(self):
        result = self.cli('check_locks.py', root=FIXTURES / 'npm-clean')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
