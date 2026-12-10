from pathlib import Path
import os
from unittest.mock import patch
from support import CheckTest, FIXTURES
from check_reserved_names import check, invalid_name


class ReservedNameTests(CheckTest):
    def test_file_and_folder(self):
        with patch('check_reserved_names.files', return_value=[Path('aux.txt'), Path('con/file.txt')]):
            report = check(FIXTURES / 'reserved')
        self.assert_finding(report, 'RESERVED_NAME')
        self.assertEqual(len(report.findings), 2)

    def test_packaged_folders(self):
        root = self.scratch()
        if os.name == 'nt':
            root = Path(chr(92) * 2 + '?' + chr(92) + str(root))
        (root / 'con').mkdir()
        (root / 'aux.txt').write_text('fixture')
        report = check(root, tree=True)
        self.assert_finding(report, 'RESERVED_NAME')
        self.assertEqual(len(report.findings), 2)

    def test_other_invalid_names(self):
        for name in ('COM0', 'lpt9.log', 'COM\u00b9.txt', 'x.', 'x ', 'a' + chr(1), 'a:b'):
            self.assertTrue(invalid_name(name), name)
        self.assertFalse(invalid_name('console.txt'))
