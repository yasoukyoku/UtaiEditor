from support import CheckTest, FIXTURES, ROOT
from check_privacy import check, identity_check
from check_privacy import LOCAL_PATH, allowed_email, check_range
from unittest.mock import patch
from types import SimpleNamespace
import hashlib


class PrivacyTests(CheckTest):
    def test_path(self):
        root = self.scratch()
        (root / 'source.txt').write_text('Z:' + chr(92) + 'private' + chr(92) + 'example')
        self.assert_finding(check(root), 'PRIVACY_PATH')

    def test_private_word(self):
        self.assert_finding(check(FIXTURES / 'privacy', private_words=['private-fixture-word']), 'PRIVACY_WORD')

    def test_identity(self):
        self.assert_finding(identity_check(ROOT, [('fixture-project', 'noreply@github.com')]), 'PRIVACY_IDENTITY')

    def test_missing_file_is_not_pass(self):
        result = self.cli('check_privacy.py', '--private-words', str(ROOT.parent / 'missing-private-list'))
        self.assertEqual(result.returncode, 2)
        self.assertIn('NOT_RUN', result.stdout)

    def test_escaped_drive_path(self):
        self.assertIsNotNone(LOCAL_PATH.search('Z:' + chr(92) * 2 + 'private'))

    def test_contact_hash_and_glob(self):
        root = self.scratch()
        (root / 'tools/ci/allow').mkdir(parents=True)
        notice = root / 'notice.txt'
        notice.write_text('fixture-contact' + '@' + 'example.invalid')
        digest = hashlib.sha256(notice.read_bytes()).hexdigest()
        allow = root / 'tools/ci/allow/privacy.txt'
        allow.write_text('sha256\tnotice.txt\t' + digest + '\treviewed fixture contact\n')
        self.assertEqual(check(root).findings, [])
        notice.write_text(notice.read_text() + '\nChanged')
        self.assert_finding(check(root), 'PRIVACY_ALLOW_STALE')
        allow.write_text('glob\t*.txt\temail\treviewed fixture contact location\n')
        self.assertEqual(check(root).findings, [])

    def test_history_identity_and_private_word(self):
        identity = ('fixture-project', 'noreply@github.com')
        def git(args, root):
            if args[1] == 'log':
                return SimpleNamespace(stdout='\0'.join((*identity, *identity)) + '\n')
            if args[1] == 'rev-list':
                return SimpleNamespace(stdout='fixture-object\n')
            return SimpleNamespace(stdout='')
        with patch('check_privacy.history', return_value=['fix: private-fixture-word']), patch('check_privacy.command', side_effect=git):
            report = check_range(ROOT, 'fixture-range', words=['private-fixture-word'])
        self.assert_finding(report, 'PRIVACY_IDENTITY')
        self.assert_finding(report, 'PRIVACY_WORD')

    def test_annotated_tagger_identity(self):
        def git(args, root):
            if args[1] == 'log':
                return SimpleNamespace(stdout='')
            if args[1] in ('rev-list', 'rev-parse'):
                return SimpleNamespace(stdout='fixture-commit\n')
            return SimpleNamespace(stdout='tag\0fixture-tag\0nested-tag\0fixture-project\0<noreply@github.com>\n')
        with patch('check_privacy.history', return_value=[]), patch('check_privacy.command', side_effect=git):
            report = check_range(ROOT, 'fixture-range')
        self.assert_finding(report, 'PRIVACY_IDENTITY')
