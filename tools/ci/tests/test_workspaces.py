"""Independent workspace controls, each changing one policy fact."""
import contextlib
import io
from pathlib import Path
from support import CheckTest
import check_workspaces as checker
from check_locks import check as locks

PACKAGE = 'version="0.0.0"\nedition="2024"\nrust-version="1.85"\npublish=false\n'
INHERITED = 'version.workspace=true\nedition.workspace=true\nrust-version.workspace=true\npublish.workspace=true\n'
POLICY = '[licenses]\nallow=["MIT"]\n[sources]\nunknown-git="deny"\n'


def write(root, name, text):
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding='utf-8', newline='\n')


def tree(root):
    write(root, 'Cargo.toml', '[workspace]\nmembers=["root-package"]\nresolver="3"\n[workspace.package]\n' + PACKAGE)
    write(root, 'root-package/Cargo.toml', '[package]\nname="fixture-root"\n' + INHERITED)
    write(root, 'root-package/src/lib.rs', '')
    write(root, 'Cargo.lock', 'version=4\n[[package]]\nname="fixture-root"\nversion="0.0.0"\n')
    write(root, 'deny.toml', POLICY)
    write(root, 'tools/drill-kit/Cargo.toml', '[workspace]\nmembers=["."]\nresolver="3"\n[workspace.package]\n' + PACKAGE
          + '[package]\nname="fixture-kit"\n' + INHERITED)
    write(root, 'tools/drill-kit/src/lib.rs', '')
    write(root, 'tools/drill-kit/Cargo.lock', 'version=4\n[[package]]\nname="fixture-kit"\nversion="0.0.0"\n')
    write(root, 'tools/drill-kit/deny.toml', POLICY)
    write(root, 'tools/ci/allow/no-tests.txt', '')
    return root


class WorkspaceTests(CheckTest):
    def test_intermediate_and_workspace_toolchain_overrides_are_refused(self):
        for folder in ['tools', 'tools/drill-kit']:
            for name in ['rust-toolchain', 'rust-toolchain.toml', '.cargo/config', '.cargo/config.toml']:
                with self.subTest(folder=folder,name=name):
                    root=self.clean()
                    write(root,folder+'/'+name,'# unexpected override\n')
                    self.only(root,'WORKSPACE_TOOLCHAIN_OVERRIDE')

    def test_graph_and_other_shared_deny_tables_must_match(self):
        root=self.clean()
        self.assertEqual(checker.check(root).findings,[])
        write(root,'tools/drill-kit/deny.toml',POLICY+'\n[graph]\nexclude=["serde_json"]\n')
        self.only(root,'WORKSPACE_GRAPH')
        root=self.clean()
        write(root,'tools/drill-kit/deny.toml',POLICY+'\n[output]\nfeature-depth=1\n')
        self.only(root,'WORKSPACE_OUTPUT')

    def test_all_lock_sources_and_their_identity_are_compared(self):
        for source in ['registry+https://example.invalid/index','sparse+https://example.invalid/index/','git+https://example.invalid/crate#abc']:
            root=self.clean()
            entry=f'\n[[package]]\nname="serde_json"\nversion="1.0.0"\nsource="{source}"\n'
            for name in ['Cargo.lock','tools/drill-kit/Cargo.lock']:
                write(root,name,(root/name).read_text()+entry)
            self.assertEqual(checker.check(root).findings,[])
            write(root,'tools/drill-kit/Cargo.lock',(root/'tools/drill-kit/Cargo.lock').read_text().replace(source,source+'changed'))
            self.only(root,'WORKSPACE_LOCK_PACKAGE')

    def test_direct_dependency_cannot_select_another_registry(self):
        root=self.clean()
        name='tools/drill-kit/Cargo.toml'
        write(root,name,(root/name).read_text()+'\n[dependencies]\nserde_json={version="=1.0.0",registry="elsewhere"}\n')
        self.only(root,'WORKSPACE_REGISTRY_OVERRIDE')

    def test_root_test_allowance_knows_the_kit_package(self):
        from unittest import mock
        import run_tests
        import sys
        import subprocess
        # run_tests resolves --root: a short (8.3) or linked TEMP has another form.
        root=self.clean().resolve()
        write(root,'tools/ci/allow/no-tests.txt','fixture-kit\n')
        (root/'tools/ci/tests').mkdir(parents=True)
        def data(directory):
            name='fixture-root' if directory==root else 'fixture-kit'
            return {'workspace_members':[name],'packages':[{'id':name,'name':name,'targets':[{'name':name}]}]}
        log='Running unittests src/lib.rs (target/fixture_root-abcd.exe)\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
        with mock.patch.object(sys,'argv',['run_tests.py','--root',str(root)]), mock.patch.object(run_tests,'metadata',side_effect=data), mock.patch.object(run_tests.subprocess,'run',return_value=subprocess.CompletedProcess([],0,log)), mock.patch('unittest.defaultTestLoader.discover',return_value=__import__('unittest').TestSuite([__import__('unittest').FunctionTestCase(lambda:None)])), contextlib.redirect_stdout(io.StringIO()) as output:
            self.assertEqual(run_tests.main(),0)
        self.assertNotIn('TEST_ALLOW_STALE',output.getvalue())

    def clean(self):
        return tree(self.scratch())

    def change(self, root, name, old, new):
        path = root / name
        self.assertIn(old, path.read_text(encoding='utf-8'))
        write(root, name, path.read_text(encoding='utf-8').replace('\n' + old, '\n' + new))

    def only(self, root, code):
        report = checker.check(root)
        self.assertEqual(report.errors, [])
        self.assertEqual([item[2] for item in report.findings], [code], report.findings)

    def test_clean_and_fixture_workspaces(self):
        root = self.clean()
        write(root, 'tools/ci/tests/fixtures/extra/Cargo.toml', '[workspace]\n')
        self.assertEqual(checker.check(root).findings, [])

    def test_unlisted(self):
        root = self.clean()
        write(root, 'extra/Cargo.toml', '[workspace]\n')
        self.only(root, 'WORKSPACE_UNLISTED')

    def test_missing_listed(self):
        root = self.clean()
        write(root, 'tools/drill-kit/Cargo.toml', '[package]\nname="fixture-kit"\n' + INHERITED)
        self.only(root, 'WORKSPACE_MISSING')

    def test_missing_lock_and_deny(self):
        for name, code in [('Cargo.lock', 'WORKSPACE_LOCK_MISSING'), ('deny.toml', 'WORKSPACE_DENY_MISSING')]:
            with self.subTest(name=name):
                root = self.clean()
                (root / 'tools/drill-kit' / name).unlink()
                self.only(root, code)

    def test_policy_sections(self):
        for old, new, code in [('allow=["MIT"]', 'allow=["Apache-2.0"]', 'WORKSPACE_LICENSES'),
                               ('unknown-git="deny"', 'unknown-git="allow"', 'WORKSPACE_SOURCES')]:
            with self.subTest(code=code):
                root = self.clean()
                self.change(root, 'tools/drill-kit/deny.toml', old, new)
                self.only(root, code)

    def test_policy_is_compared_as_values(self):
        root = self.clean()
        write(root, 'tools/drill-kit/deny.toml', '# different formatting\n[sources]\nunknown-git = "deny"\n[licenses]\nallow = ["MIT",]\n')
        self.assertEqual(checker.check(root).findings, [])

    def test_package_fields_in_workspace_and_package(self):
        for field, old, new in [('version', '"0.0.0"', '"0.1.0"'), ('edition', '"2024"', '"2021"'),
                                 ('rust-version', '"1.85"', '"1.84"'), ('publish', 'false', 'true')]:
            code = 'WORKSPACE_PACKAGE_' + field.upper().replace('-', '_')
            for inherited in (True, False):
                with self.subTest(field=field, inherited=inherited):
                    root = self.clean()
                    self.change(root, 'tools/drill-kit/Cargo.toml', field + ('=' + old if inherited else '.workspace=true'), field + '=' + new)
                    self.only(root, code)

    def test_registry_lock_version_and_checksum(self):
        entry = '\n[[package]]\nname="serde_json"\nversion="1.0.0"\nsource="registry+https://github.com/rust-lang/crates.io-index"\nchecksum="abc"\n'
        for old, new in [('version="1.0.0"', 'version="1.0.1"'), ('checksum="abc"', 'checksum="def"')]:
            with self.subTest(field=old):
                root = self.clean()
                for name in ['Cargo.lock', 'tools/drill-kit/Cargo.lock']:
                    write(root, name, (root / name).read_text(encoding='utf-8') + entry)
                self.assertEqual(checker.check(root).findings, [])
                self.change(root, 'tools/drill-kit/Cargo.lock', old, new)
                self.only(root, 'WORKSPACE_LOCK_PACKAGE')

    def test_registry_package_absent_from_root(self):
        root = self.clean()
        write(root, 'tools/drill-kit/Cargo.lock', 'version=4\n[[package]]\nname="new"\nversion="1.0.0"\nsource="registry+test"\nchecksum="abc"\n')
        self.only(root, 'WORKSPACE_LOCK_PACKAGE')

    def test_dependency_types_and_aliases(self):
        for dependency, code in [('other={path="../other"}', 'WORKSPACE_PATH_DEP'),
                                  ('other="=1.0.0"', 'WORKSPACE_REGISTRY_DEP'),
                                  ('alias={package="other",version="=1.0.0"}', 'WORKSPACE_REGISTRY_DEP'),
                                  ('alias={package="other",path="../other"}', 'WORKSPACE_PATH_DEP')]:
            for header in ['dependencies', 'build-dependencies', 'dev-dependencies', "target.'cfg(windows)'.dependencies"]:
                with self.subTest(dependency=dependency, header=header):
                    root = self.clean()
                    name = 'tools/drill-kit/Cargo.toml'
                    write(root, name, (root / name).read_text(encoding='utf-8') + '\n[' + header + ']\n' + dependency + '\n')
                    self.only(root, code)

    def test_allowed_dependencies_including_inheritance(self):
        root = self.clean()
        name = 'tools/drill-kit/Cargo.toml'
        text = (root / name).read_text(encoding='utf-8')
        text += '\n[workspace.dependencies]\nserde_json="=1.0.0"\n[dependencies]\nserde_json.workspace=true\n'
        text += 'wasapi="=1.0.0"\nwindows="=1.0.0"\nwindows-sys="=1.0.0"\n'
        text += '\n'.join(f'{name}={{path="../{name}"}}' for name in sorted(checker.PATH_PACKAGES))
        write(root, name, text)
        self.assertEqual(checker.check(root).findings, [])

    def test_root_cannot_reach_another_workspace_on_any_edge(self):
        for header in ['dependencies', 'dev-dependencies', 'build-dependencies', "target.'cfg(windows)'.dependencies"]:
            with self.subTest(header=header):
                root = self.clean()
                name = 'root-package/Cargo.toml'
                write(root, name, (root / name).read_text(encoding='utf-8') + f'\n[{header}]\nfixture-kit={{path="../tools/drill-kit"}}\n')
                self.only(root, 'WORKSPACE_ROOT_REACH')

    def test_transitive_root_edge(self):
        root = self.clean()
        name = 'root-package/Cargo.toml'
        write(root, name, (root / name).read_text(encoding='utf-8') + '\n[dependencies]\nhelper={path="../helper"}\n')
        write(root, 'helper/Cargo.toml', '[package]\nname="helper"\nversion="0.0.0"\n[dev-dependencies]\nfixture-kit={path="../tools/drill-kit"}\n')
        self.only(root, 'WORKSPACE_ROOT_REACH')

    def test_inherited_and_registry_patch_edges(self):
        root = self.clean()
        name = 'Cargo.toml'
        write(root, name, (root / name).read_text(encoding='utf-8') + '\n[workspace.dependencies]\nfixture-kit={path="tools/drill-kit"}\n')
        name = 'root-package/Cargo.toml'
        write(root, name, (root / name).read_text(encoding='utf-8') + '\n[dev-dependencies]\nfixture-kit.workspace=true\n')
        self.only(root, 'WORKSPACE_ROOT_REACH')
        root = self.clean()
        name = 'Cargo.toml'
        write(root, name, (root / name).read_text(encoding='utf-8') + '\n[patch.crates-io]\nfixture-kit={path="tools/drill-kit"}\n')
        self.assertEqual(checker.check(root).findings, [])
        name = 'root-package/Cargo.toml'
        write(root, name, (root / name).read_text(encoding='utf-8') + '\n[dependencies]\nfixture-kit="=0.0.0"\n')
        self.only(root, 'WORKSPACE_ROOT_REACH')

    def test_implicit_member_dependencies_are_checked(self):
        root = self.clean()
        name = 'tools/drill-kit/Cargo.toml'
        write(root, name, (root / name).read_text(encoding='utf-8') + '\n[dependencies]\nutai-audio-wav={path="local"}\n')
        write(root, 'tools/drill-kit/local/Cargo.toml', '[package]\nname="utai-audio-wav"\n' + INHERITED + '\n[dependencies]\nother="=1.0.0"\n')
        self.only(root, 'WORKSPACE_REGISTRY_DEP')

    def test_second_locked_resolution_is_checked(self):
        root = self.clean()
        name = 'tools/drill-kit/Cargo.toml'
        write(root, name, (root / name).read_text(encoding='utf-8') + '\n[dependencies]\nfixture-local={path="local"}\n')
        write(root, 'tools/drill-kit/local/Cargo.toml', '[package]\nname="fixture-local"\nversion="0.0.0"\n')
        write(root, 'tools/drill-kit/local/src/lib.rs', '')
        with contextlib.redirect_stdout(io.StringIO()) as output:
            report = locks(root)
        self.assertEqual([item[2] for item in report.findings], ['LOCK_SYNC'], report.errors)
        self.assertIn('locks[tools/drill-kit]: FAIL', output.getvalue())

    def test_selected_workspace_without_tests(self):
        root = self.clean()
        # An exception for a package in the other workspace is still live.
        write(root, 'tools/ci/allow/no-tests.txt', 'fixture-root\n')
        result = self.cli('run_tests.py', '--workspace', 'tools/drill-kit', root=root)
        self.assert_cli_finding(result, 'TEST_ZERO')
        self.assertNotIn('TEST_ALLOW_STALE', result.stdout)
        self.assertNotIn('Python', result.stdout)

    def test_programs_after_a_failed_one_still_run(self):
        root = self.clean()
        write(root, 'tools/drill-kit/tests/a_fails.rs', '#[test]\nfn first() {\n    panic!();\n}\n')
        write(root, 'tools/drill-kit/tests/b_passes.rs', '#[test]\nfn second() {}\n')
        result = self.cli('run_tests.py', '--workspace', 'tools/drill-kit', root=root)
        self.assert_cli_finding(result, 'TEST_CARGO')
        self.assertIn('test first ... FAILED', result.stdout)
        self.assertIn('test second ... ok', result.stdout)

    def test_kana_in_powershell(self):
        root = self.clean()
        write(root, 'driver.ps1', '# ' + chr(0x3042) + '\n')
        result = self.cli('check_han_kana.py', root=root)
        self.assert_cli_finding(result, 'HAN_KANA')
