import json
import subprocess
import sys
from support import CheckTest, ROOT

SCRIPT = ROOT / 'tools/dev/app_root.py'
PROGRAMS = ('UtaiEditor.exe', 'utai-core.exe', 'audio.exe', 'utai-ui.exe')


class AppRootTests(CheckTest):
    def inputs(self):
        base = self.scratch()
        for name in (*(f'build/{program}' for program in PROGRAMS), 'runtime/msedgewebview2.exe', 'ui/index.html'):
            (base / name).parent.mkdir(exist_ok=True)
            (base / name).write_text(name, encoding='utf-8')
        return base

    def assemble(self, base):
        arguments = ['--out', base / 'root', '--programs', base / 'build', '--runtime', base / 'runtime',
                     '--ui', base / 'ui']
        return subprocess.run([sys.executable, '-I', '-B', SCRIPT, *arguments], capture_output=True, text=True,
                              encoding='utf-8', errors='replace', timeout=60)

    def test_the_plan_names_the_programs_that_were_copied(self):
        base = self.inputs()
        kept = base / 'root/logs/kept.jsonl'
        kept.parent.mkdir(parents=True)
        kept.write_text('{}', encoding='utf-8')
        # The second run replaces the first one's program folder.
        for _ in range(2):
            result = self.assemble(base)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            folder = next((base / 'root/app').iterdir())
            (folder / 'old.txt').write_text('old', encoding='utf-8')
        self.assemble(base)
        self.assertFalse((folder / 'old.txt').exists())
        self.assertTrue(kept.is_file())
        self.assertEqual((base / 'root/UtaiEditor.exe').read_text(encoding='utf-8'), 'build/UtaiEditor.exe')
        self.assertTrue((folder / 'webview2/msedgewebview2.exe').is_file())
        self.assertTrue((folder / 'ui/index.html').is_file())
        children = json.loads((folder / 'plan.json').read_text(encoding='utf-8'))['children']
        self.assertEqual([child['role'] for child in children], ['core', 'audio', 'shell'])
        self.assertEqual([child['connects'] for child in children], [True, True, False])
        copied = [(base / 'root' / child['exe']).read_text(encoding='utf-8') for child in children]
        self.assertEqual(copied, [f'build/{program}' for program in PROGRAMS[1:]])

    def test_a_missing_program_changes_nothing(self):
        base = self.inputs()
        (base / 'build/audio.exe').unlink()
        result = self.assemble(base)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('audio.exe is missing', result.stderr)
        self.assertFalse((base / 'root').exists())
