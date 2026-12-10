from pathlib import Path
from unittest.mock import patch
from support import CheckTest
from _common import CouldNotRun, files


class CommonTests(CheckTest):
    def test_walk_excludes_build_outputs(self):
        root = self.scratch()
        (root / 'build').mkdir()
        (root / 'build/ignored.txt').write_text('fixture')
        (root / 'source.txt').write_text('fixture')
        (root / '.gitignore').write_text('/build/\n')
        self.assertEqual(files(root), [Path('.gitignore'), Path('source.txt')])
