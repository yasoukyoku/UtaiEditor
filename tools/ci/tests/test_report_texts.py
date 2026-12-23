import shutil
from support import CheckTest
from _common import ROOT
from gen_report_texts import LANGUAGES, TARGET, plain

SCRIPT = 'gen_report_texts.py'


class ReportTextTests(CheckTest):
    def tree(self):
        """The catalogues and the generated texts of the repository in a folder that a test can change."""
        root = self.scratch()
        for language in LANGUAGES:
            (root / 'locales' / language).mkdir(parents=True)
            for name in ('report.ftl', 'errors.ftl'):
                shutil.copyfile(ROOT / 'locales' / language / name, root / 'locales' / language / name)
        (root / TARGET).parent.mkdir(parents=True)
        shutil.copyfile(ROOT / TARGET, root / TARGET)
        return root

    def replace(self, root, name, old, new):
        path = root / 'locales' / name
        text = path.read_text(encoding='utf-8')
        self.assertEqual(text.count(old), 1)
        path.write_text(text.replace(old, new), encoding='utf-8', newline='\n')

    def test_generated_copy(self):
        self.assertEqual(self.cli(SCRIPT, '--check').returncode, 0)
        self.assertEqual(self.cli(SCRIPT, '--check', root=self.tree()).returncode, 0)

    def test_changed_text_is_stale_until_it_is_generated(self):
        root = self.tree()
        self.replace(root, 'en/report.ftl', 'It is opening again.', 'It opens again.')
        self.assert_cli_finding(self.cli(SCRIPT, '--check', root=root), 'REPORT_TEXTS_STALE')
        self.assertEqual(self.cli(SCRIPT, root=root).returncode, 0)
        self.assertIn('\tIt opens again.\t', (root / TARGET).read_text(encoding='utf-8'))
        self.assertEqual(self.cli(SCRIPT, '--check', root=root).returncode, 0)

    def test_selector_in_the_subset(self):
        root = self.tree()
        before = (root / TARGET).read_bytes()
        self.replace(root, 'en/errors.ftl', 'error-shell-window-failed = UtaiEditor could not open a window.',
                     'error-shell-window-failed = { $component ->\n    [shell] No window.\n   *[other] Nothing.\n    }')
        lines = (root / 'locales/en/errors.ftl').read_text(encoding='utf-8').splitlines()
        line = lines.index('error-shell-window-failed = { $component ->') + 1
        for arguments in (['--check'], []):
            self.assert_cli_finding(self.cli(SCRIPT, *arguments, root=root),
                                    f'locales/en/errors.ftl:{line}: REPORT_TEXT_FORM error-shell-window-failed:')
        self.assertEqual((root / TARGET).read_bytes(), before)

    def test_selector_outside_the_subset(self):
        root = self.tree()
        with (root / 'locales/en/errors.ftl').open('a', encoding='utf-8', newline='\n') as file:
            file.write('\nerror-other = { $component ->\n    [shell] No window.\n   *[other] Nothing.\n    }\n')
        self.assertEqual(self.cli(SCRIPT, '--check', root=root).returncode, 0)

    def test_missing_text(self):
        for name, message in (('zh/report.ftl', 'report-ending ='), ('ja/errors.ftl', 'error-storage-corrupt =')):
            root = self.tree()
            self.replace(root, name, message, 'other =')
            self.assert_cli_finding(self.cli(SCRIPT, '--check', root=root), 'REPORT_TEXT_MISSING')

    def test_forms(self):
        self.assertEqual(plain('\nIt tried { $starts } times ({$other}).'), 'It tried {starts} times ({other}).')
        for text in ('\n', '\nA { "quoted" } text', '\nA { -term }', '\nA { NUMBER($starts) }', '\nA } brace',
                     '\nA { $starts', '\nTwo\nlines', '\nA\ttab'):
            self.assertIsNone(plain(text), text)
