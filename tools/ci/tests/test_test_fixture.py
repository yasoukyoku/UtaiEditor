import re

from support import CheckTest

import check_test_fixture as fixture


def write(root, name, content=b''):
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(content)


def findings(result):
    """(path, code) pairs of the check's output, in its order."""
    return re.findall(r'^(\S+):\d+: (FIXTURE_[A-Z]+) ', result.stdout, re.MULTILINE)


class RepositoryTests(CheckTest):
    def tree(self):
        root = self.scratch()
        write(root, fixture.PAGE, b'<meta name="utai-test-fixture">')
        write(root, 'ui/src/main.tsx', b'import "./tripwire"; // docs/dev/drill-kit.md')
        write(root, '.github/workflows/ci.yml', b'Push-Location tools/drill-kit')
        # The checks and the documents may name it.
        for name in ('tools/ci/run_ui.py', 'docs/dev/drill-kit.md'):
            write(root, name, b'tools/drill-kit/pages/gates utai-test-fixture')
        return root

    def test_this_repository_is_clean(self):
        result = self.cli('check_test_fixture.py')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertRegex(result.stdout, r'checked [1-9]\d* files that may not name it')

    def test_a_repository_that_does_not_name_it_elsewhere_is_clean(self):
        result = self.cli('check_test_fixture.py', root=self.tree())
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('checked 2 files that may not name it', result.stdout)

    def test_only_its_checks_and_documents_may_name_it(self):
        root = self.tree()
        named = {
            'Cargo.toml': b'include = ["tools/drill-kit/pages/gates"]',
            'crates/utai-core/src/c.rs': b'// UTAI-test-fixture',
            'installer/files.txt': rb'tools\drill-kit\pages\gates\index.html',
            'shell/tauri/src/b.rs': b'root.join("tools").join("drill-kit").join("pages").join("gates")',
            'tools/dev/pack.py': b'utai-test-fixture',
            'ui/src/a.ts': b'import "../../tools/drill-kit/pages/gates/gates.ts";',
            'ui/vite.config.ts': b'root: "../tools/drill-kit", input: "pages/gates/index.html"',
        }
        for name, content in named.items():
            write(root, name, content)
        result = self.cli('check_test_fixture.py', root=root)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(sorted(findings(result)), sorted((name, 'FIXTURE_NAMED') for name in named))

    def test_a_second_page(self):
        root = self.tree()
        second = [fixture.FIXTURE + 'other.html', 'tools/drill-kit/pages/more/index.htm']
        for name in second:
            write(root, name)
        result = self.cli('check_test_fixture.py', root=root)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(findings(result), [(name, 'FIXTURE_PAGE') for name in second])

    def test_a_fixture_that_moved_is_not_a_pass(self):
        root = self.scratch()
        write(root, 'ui/index.html')
        result = self.cli('check_test_fixture.py', root=root)
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)


class OutputTests(CheckTest):
    def test_the_marker_and_the_name(self):
        tree = self.scratch()
        write(tree, 'index.html', b'<p>')
        write(tree, 'empty.txt')
        write(tree, 'app/assets/navigates.js', b'a gate')
        self.assertEqual(self.cli('check_test_fixture.py', '--tree', str(tree)).returncode, 0)
        shipped = {
            'app/ui.exe': b'\0' * 5000 + 'utai-test-fixture'.encode('utf-16-le'),
            'assets/gates-B1x2.css': b'a{}',
            'assets/index-C3y4.js': b'x("utai-test-fixture")',
            'gates/index.html': b'<p>',
        }
        for name, content in shipped.items():
            write(tree, name, content)
        result = self.cli('check_test_fixture.py', '--tree', str(tree))
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(sorted(findings(result)), [(name, 'FIXTURE_SHIPPED') for name in shipped])

    def test_a_shell_that_does_not_mute_its_windows(self):
        tree = self.scratch()
        write(tree, 'app/utai-ui.exe', b'\0UtaiEditor\0')
        self.assertEqual(self.cli('check_test_fixture.py', '--tree', str(tree)).returncode, 0)
        title = 'UtaiEditor (unmuted control)'
        unmuted = {'app/electron/app.asar': b'title: "' + title.encode() + b'"',
                   'app/utai-ui.exe': b'\0' + title.encode('utf-16-le')}
        for name, content in unmuted.items():
            write(tree, name, content)
        result = self.cli('check_test_fixture.py', '--tree', str(tree))
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(sorted(findings(result)), [(name, 'FIXTURE_UNMUTED') for name in unmuted])

    def test_the_control_needs_the_marker_in_the_page_and_in_a_script(self):
        page, script = b'<meta name="utai-test-fixture">', b'x("utai-test-fixture")'
        for contents, status in (((page, script), 0), ((page, b'x()'), 1), ((b'<p>', script), 1)):
            tree = self.scratch()
            for name, content in zip(('index.html', 'assets/index-C3y4.js'), contents):
                write(tree, name, content)
            result = self.cli('check_test_fixture.py', '--control', str(tree))
            self.assertEqual(result.returncode, status, result.stdout + result.stderr)
            self.assertEqual(len(findings(result)), status)

    def test_an_empty_or_missing_folder_is_not_a_pass(self):
        tree = self.scratch()
        for option in ('--tree', '--control'):
            for folder in (tree, tree / 'missing'):
                self.assertEqual(self.cli('check_test_fixture.py', option, str(folder)).returncode, 2)
