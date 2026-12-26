from pathlib import Path
from unittest.mock import patch
from support import CheckTest
from _common import CouldNotRun, files
from _common import print_output


class CommonTests(CheckTest):
    def test_external_output_escapes_only_unencodable_console_text(self):
        import io
        class Console(io.StringIO):
            @property
            def encoding(self):
                return 'ascii'
            def write(self, value):
                value.encode('ascii')
                return super().write(value)
        output = Console()
        with patch('sys.stdout', output):
            print_output('check \u256d passed\n')
        self.assertEqual(output.getvalue(), 'check \\u256d passed\n')
    def test_walk_excludes_build_outputs(self):
        root = self.scratch()
        (root / 'build').mkdir()
        (root / 'build/ignored.txt').write_text('fixture')
        (root / 'source.txt').write_text('fixture')
        (root / '.gitignore').write_text('/build/\n')
        with patch('subprocess.run', side_effect=AssertionError('a tree without a repository needs no program')):
            self.assertEqual(files(root), [Path('.gitignore'), Path('source.txt')])
