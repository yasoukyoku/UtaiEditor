import json
import re
import shutil
import subprocess
import sys
from pathlib import Path
from unittest import mock
from support import CheckTest, ROOT

sys.path.insert(0, str(ROOT / 'tools/dev'))
import app_root

SCRIPT = ROOT / 'tools/dev/app_root.py'
sys.path.insert(0, str(SCRIPT.parent))
from app_root import UNMUTED, UNMUTED_FILE, assemble, launch_plan

PROGRAMS = ('UtaiEditor.exe', 'utai-core.exe', 'audio.exe', 'utai-ui.exe')


class AppRootTests(CheckTest):
    def inputs(self):
        base = self.scratch()
        for name in (*(f'build/{program}' for program in PROGRAMS), 'runtime/msedgewebview2.exe', 'ui/index.html'):
            (base / name).parent.mkdir(exist_ok=True)
            (base / name).write_text(name, encoding='utf-8')
        return base

    def assemble(self, base, *more, runtime='runtime', script=SCRIPT):
        arguments = ['--out', base / 'root', '--programs', base / 'build', '--runtime', base / runtime,
                     '--ui', base / 'ui', *more]
        return subprocess.run([sys.executable, '-I', '-B', script, *arguments], capture_output=True, text=True,
                              encoding='utf-8', errors='replace', timeout=60)

    def folder(self, base):
        """The folder of the version that a start without arguments takes. Nothing else lies beside it."""
        app = base / 'root/app'
        current = json.loads((app / 'current.json').read_text(encoding='utf-8'))
        self.assertEqual(list(current), ['version'])
        self.assertEqual({path.name for path in app.iterdir()}, {'current.json', current['version']})
        return app / current['version']

    def engine(self, base, *names):
        """The folder that electron_package.py makes, with these of its files."""
        (base / 'electron/resources').mkdir(parents=True)
        for name in names:
            (base / 'electron' / name).write_text(name, encoding='utf-8')

    def test_the_plan_names_the_programs_that_were_copied(self):
        base = self.inputs()
        kept = base / 'root/logs/kept.jsonl'
        kept.parent.mkdir(parents=True)
        kept.write_text('{}', encoding='utf-8')
        # The second run replaces the first one's program folder.
        for _ in range(2):
            result = self.assemble(base)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            folder = self.folder(base)
            (folder / 'old.txt').write_text('old', encoding='utf-8')
        self.assemble(base)
        self.assertFalse((folder / 'old.txt').exists())
        self.assertTrue(kept.is_file())
        self.assertEqual((base / 'root/UtaiEditor.exe').read_text(encoding='utf-8'), 'build/UtaiEditor.exe')
        self.assertTrue((folder / 'webview2/msedgewebview2.exe').is_file())
        self.assertTrue((folder / 'ui/index.html').is_file())
        children = json.loads((folder / 'plan.json').read_text(encoding='utf-8'))['children']
        self.assertEqual([child['role'] for child in children], ['core', 'audio', 'shell'])
        self.assertEqual([child['connects'] for child in children], [True, True, True])
        self.assertEqual([child.get('restart') for child in children], [None, 'onFailure', 'onFailure'])
        self.assertEqual(children[2]['readyTimeoutMs'], 300000)
        copied = [(base / 'root' / child['exe']).read_text(encoding='utf-8') for child in children]
        self.assertEqual(copied, [f'build/{program}' for program in PROGRAMS[1:]])

    def test_no_version_is_current_while_its_folder_is_not_whole(self):
        base = self.inputs()

        def ends_at(name):
            """A run that ends at this call."""
            with mock.patch(name, side_effect=PermissionError), self.assertRaises(PermissionError):
                app_root.assemble(base / 'root', base / 'build', 'tauri', base / 'runtime', base / 'ui')

        for name in ('shutil.rmtree', 'app_root.launch_plan', 'pathlib.Path.replace'):
            self.assertEqual(self.assemble(base).returncode, 0)
            folder = self.folder(base)
            # The guardian of this root still runs, so its program cannot be replaced, and nothing changes.
            ends_at('shutil.copy2')
            self.assertEqual(self.folder(base), folder)
            ends_at(name)
            self.assertFalse((base / 'root/app/current.json').exists(), name)
        # The rename is the last step: the plan, the last file of the folder, is there before it.
        self.assertTrue((folder / 'plan.json').is_file())

    def test_shell_b_lies_in_the_folder_of_its_engine(self):
        base = self.inputs()
        # A cargo build has the program of shell A or not; shell B does not need it.
        (base / 'build/utai-ui.exe').unlink()
        (base / 'electron/resources').mkdir(parents=True)
        (base / 'electron/utai-ui.exe').write_text('electron', encoding='utf-8')
        result = self.assemble(base, '--shell', 'electron', runtime='electron')
        self.assertIn('app.asar is missing', result.stderr)
        self.assertFalse((base / 'root').exists())
        (base / 'electron/resources/app.asar').write_text('code', encoding='utf-8')
        result = self.assemble(base, '--shell', 'electron', runtime='electron')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        folder = self.folder(base)
        self.assertEqual(sorted(path.name for path in folder.iterdir()),
                         ['audio.exe', 'electron', 'plan.json', 'ui', 'utai-core.exe'])
        # The folder of the engine is several hundred MB; on the volume of its source it is linked, not copied.
        self.assertTrue((folder / 'electron/utai-ui.exe').samefile(base / 'electron/utai-ui.exe'))
        shell = json.loads((folder / 'plan.json').read_text(encoding='utf-8'))['children'][2]
        self.assertEqual((base / 'root' / shell.pop('exe')).read_text(encoding='utf-8'), 'electron')
        self.assertEqual(shell, {'role': 'shell', 'instance': 'shell', 'connects': True, 'restart': 'onFailure',
                                 'readyTimeoutMs': 300000, 'stdout': 'jsonLines',
                                 'args': ['--user-data-dir=webview/electron-45']})

    def test_shell_b_needs_its_program_in_the_folder_of_its_engine(self):
        base = self.inputs()
        # The program of shell A in the build does not stand in for it.
        self.engine(base, 'resources/app.asar')
        result = self.assemble(base, '--shell', 'electron', runtime='electron')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(f'{Path("electron", "utai-ui.exe")} is missing', result.stderr)
        self.assertFalse((base / 'root').exists())

    def test_the_data_folder_of_shell_b_follows_the_version_of_electron_in_its_package(self):
        base = self.inputs()
        self.engine(base, 'utai-ui.exe', 'resources/app.asar')
        # A repository of its own, whose package of shell B pins another major version of Electron.
        repository = base / 'repository'
        package = {'devDependencies': {'electron': '46.0.1'}}
        for name, text in {'Cargo.toml': '[workspace.package]\nversion = "1.2.3"\n',
                           'shell/electron/package.json': json.dumps(package)}.items():
            (repository / name).parent.mkdir(parents=True, exist_ok=True)
            (repository / name).write_text(text, encoding='utf-8')
        (repository / 'tools/dev').mkdir(parents=True)
        shutil.copy2(SCRIPT, repository / 'tools/dev/app_root.py')
        result = self.assemble(base, '--shell', 'electron', runtime='electron',
                               script=repository / 'tools/dev/app_root.py')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        shell = json.loads((base / 'root/app/1.2.3/plan.json').read_text(encoding='utf-8'))['children'][2]
        self.assertEqual(shell['args'], ['--user-data-dir=webview/electron-46'])

    def test_a_shell_that_can_be_heard_needs_its_option_and_a_folder_of_its_own(self):
        for shell, runtime, code in (('tauri', 'runtime', 'build/utai-ui.exe'),
                                     ('electron', 'electron', 'electron/resources/app.asar')):
            with self.subTest(shell):
                base = self.inputs()
                self.engine(base, 'utai-ui.exe', 'resources/app.asar')

                def attempt(*more):
                    return self.assemble(base, '--shell', shell, *more, runtime=runtime)

                result = attempt('--unmuted-control')
                self.assertIn('this shell mutes its windows', result.stderr)
                (base / code).write_bytes(b'\0' + UNMUTED.encode() + b'\0')
                result = attempt()
                self.assertIn('this shell does not mute its windows', result.stderr)
                self.assertFalse((base / 'root').exists())

                (base / 'root').mkdir()
                result = attempt('--unmuted-control')
                self.assertIn('exists already', result.stderr)
                self.assertEqual(list((base / 'root').iterdir()), [])
                (base / 'root').rmdir()
                result = attempt('--unmuted-control')
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                folder = next((base / 'root/app').iterdir())
                self.assertTrue((folder / UNMUTED_FILE).is_file())

    def test_a_shell_that_can_be_heard_is_never_there_without_its_mark(self):
        base = self.inputs()
        (base / 'build/utai-ui.exe').write_bytes(UNMUTED.encode())
        # The disk is full after the guardian.
        with mock.patch('shutil.copy2', side_effect=[None, OSError]), self.assertRaises(OSError):
            assemble(base / 'root', base / 'build', 'tauri', base / 'runtime', base / 'ui', unmuted=True)
        folder = next((base / 'root/app').iterdir())
        self.assertEqual([path.name for path in folder.iterdir()], [UNMUTED_FILE])

    def test_all_that_look_for_a_shell_that_can_be_heard_know_its_name(self):
        for name in ('shell/tauri/src/views.rs', 'tools/ci/check_test_fixture.py',
                     'tools/drill-kit/src/shell_layout.rs'):
            self.assertRegex((ROOT / name).read_text(encoding='utf-8'), '["\']' + re.escape(UNMUTED) + '["\']', name)
        kit = (ROOT / 'tools/drill-kit/src/shell_layout.rs').read_text(encoding='utf-8')
        self.assertIn(f'"{UNMUTED_FILE}"', kit)

    def test_the_guardian_is_tested_with_the_plans_that_it_writes(self):
        # The guardian's test of these plans reads this file.
        tested = ROOT / 'crates/utai-guardian/tests/fixtures/app-root-plans.json'
        self.assertEqual({shell: app_root.launch_plan('app/0.0.0', shell) for shell in ('tauri', 'electron')},
                         json.loads(tested.read_text(encoding='utf-8')))

    def test_a_missing_program_changes_nothing(self):
        base = self.inputs()
        (base / 'build/audio.exe').unlink()
        result = self.assemble(base)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('audio.exe is missing', result.stderr)
        self.assertFalse((base / 'root').exists())
