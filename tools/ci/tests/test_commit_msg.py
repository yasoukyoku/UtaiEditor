from support import CheckTest
from commit_msg import check_message


class CommitTests(CheckTest):
    def test_length(self):
        self.assert_finding(check_message('fix: ' + 'a' * 68), 'COMMIT_LENGTH')

    def test_session_link(self):
        self.assert_finding(check_message('fix: check\n\nClaude-Session: https://claude.ai/code/example'), 'COMMIT_INTERNAL')

    def test_decision(self):
        self.assert_finding(check_message('fix: implement D-12'), 'COMMIT_INTERNAL')

    def test_subject(self):
        self.assert_finding(check_message('Make a change'), 'COMMIT_SUBJECT')

    def test_other_identifiers(self):
        for token in ('WP-12a', 'D-12.2', 'wf12', 'workflow 12', 's12', 'sessions 12 and 13',
                      'session two', 'second session', 'session\n12', 'workflow\n12',
                      'G99', 'R99', 'C9', 'P1', 'Session-Id: example'):
            with self.subTest(token=token):
                self.assert_finding(check_message('fix: change\n\n' + token), 'COMMIT_INTERNAL')

    def test_language_and_body(self):
        self.assert_finding(check_message('fix: ' + '\u30ab'), 'COMMIT_LANGUAGE')
        self.assert_finding(check_message('fix: change\nBody'), 'COMMIT_BLANK')

    def test_allowed(self):
        for subject in ('fix: use s16 s24 s32 sample formats', 'fix: use Amazon S3 and AWS S3',
                        'fix: use v1.2.3 and ADR-0018', 'chore(release): v1.2.3',
                        'Merge branch example', 'Revert "example"', 'fixup! example', 'squash! example',
                        'fix: change\n\nUse Amazon\nS3'):
            self.assertEqual(check_message(subject).findings, [], subject)
