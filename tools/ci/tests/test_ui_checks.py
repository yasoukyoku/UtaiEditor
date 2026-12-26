import contextlib
import io
import json
import re
import shutil
import sys

from support import CheckTest, FIXTURES, ROOT


def findings(result):
    """(path, code) pairs of a check's output."""
    return {(m.group(1), m.group(2)) for m in re.finditer(r'^(\S+?):\d+: ([A-Z_]+) ', result.stdout, re.MULTILINE)}


class CspTests(CheckTest):
    def test_good_pages(self):
        # Custom elements whose names start with meta, link, style or script; title, base, noscript and template
        # before the policy do not end the head.
        result = self.cli('check_ui_csp.py', root=FIXTURES / 'ui-csp-good')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('checked 3 pages', result.stdout)

    def test_each_defect(self):
        result = self.cli('check_ui_csp.py', root=FIXTURES / 'ui-csp-bad')
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        found = findings(result)
        expected = {
            'missing.html': 'CSP_MISSING',
            'no-media.html': 'CSP_DIRECTIVE',
            'https-image.html': 'CSP_REMOTE',
            'wildcard.html': 'CSP_WILDCARD',
            'blob-script.html': 'CSP_SCRIPT_SOURCE',
            'connect-dev.html': 'CSP_REMOTE',
            'host.html': 'CSP_REMOTE',
            'data-image.html': 'CSP_SOURCE',
            'worker-blob.html': 'CSP_DIRECTIVE',
            'duplicate.html': 'CSP_DUPLICATE',
            'late.html': 'CSP_LATE',
            'default-none.html': 'CSP_DIRECTIVE',
            'frame-missing.html': 'CSP_DIRECTIVE',
            'script-no-self.html': 'CSP_DIRECTIVE',
            'script-data.html': 'CSP_SCRIPT_SOURCE',
            'link-first.html': 'CSP_LATE',
            'style-first.html': 'CSP_LATE',
            'script-src-elem.html': 'CSP_DIRECTIVE',     # would override script-src for scripts and worklets
            'trusted-types.html': 'CSP_DIRECTIVE',       # not part of the policy; not a host source either
            'body-meta.html': 'CSP_PLACEMENT',
            'noscript-meta.html': 'CSP_PLACEMENT',
            'template-meta.html': 'CSP_PLACEMENT',
            'equiv-space.html': 'CSP_MISSING',           # browsers do not trim the http-equiv value
            'nbsp.html': 'CSP_DIRECTIVE',                # U+00A0 does not separate tokens
            'duplicate-content.html': 'CSP_WILDCARD',    # the first of two content attributes counts
            # Browsers end the head at an element or text that does not belong there, and then drop the policy.
            'head-element.html': 'CSP_PLACEMENT',
            'head-custom.html': 'CSP_PLACEMENT',
            'head-img.html': 'CSP_PLACEMENT',
            'head-text.html': 'CSP_PLACEMENT',
            'head-nbsp.html': 'CSP_PLACEMENT',           # a no-break space is not white space here
            'text-before-head.html': 'CSP_PLACEMENT',
            'body-head.html': 'CSP_PLACEMENT',           # a <head> after <body> is ignored
            # </body>, </html> and </br> end the head, in it or before it.
            'end-br-in-head.html': 'CSP_PLACEMENT',
            'end-body-in-head.html': 'CSP_PLACEMENT',
            'end-br-before-head.html': 'CSP_PLACEMENT',
            'end-body-before-head.html': 'CSP_PLACEMENT',
            'end-html-before-head.html': 'CSP_PLACEMENT',
            # What the standard library parser cannot read as browsers do fails the page.
            'cdata.html': 'CSP_PARSE',
            'svg-script.html': 'CSP_PARSE',
            'pi.html': 'CSP_PARSE',
            'meta-comment.html': 'CSP_PARSE',            # each counted tag on its own
            'link-comment.html': 'CSP_PARSE',
            'style-comment.html': 'CSP_PARSE',
            'src/tests/page.html': 'CSP_MISSING',        # only the top-level tests folder is exempt
        }
        for page, code in expected.items():
            self.assertIn(('ui/' + page, code), found, result.stdout)
        # img-src and connect-src also fail their allow-lists.
        self.assertIn(('ui/https-image.html', 'CSP_SOURCE'), found)
        self.assertIn(('ui/connect-dev.html', 'CSP_SOURCE'), found)
        # A misread policy must not pass for another reason: the trusted-types names are not read as hosts, and
        # the U+00A0 page also loses media-src.
        self.assertNotIn(('ui/trusted-types.html', 'CSP_REMOTE'), found)
        self.assertIn('media-src is missing', [line for line in result.stdout.splitlines() if 'nbsp.html' in line][-1])
        # Every bad page fails; no page passes by accident.
        self.assertEqual({path for path, _ in found}, {'ui/' + page for page in expected})

    def test_the_pages_of_the_drill_kit_are_checked(self):
        root = self.scratch()
        page = root / 'tools/drill-kit/pages/gates/index.html'
        page.parent.mkdir(parents=True)
        shutil.copy(FIXTURES / 'ui-csp-bad/ui/missing.html', page)
        result = self.cli('check_ui_csp.py', root=root)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(findings(result), {('tools/drill-kit/pages/gates/index.html', 'CSP_MISSING')})

    def test_build_output_tree(self):
        tree = self.scratch()
        shutil.copy(FIXTURES / 'ui-csp-good/ui/index.html', tree / 'index.html')
        shutil.copy(FIXTURES / 'ui-csp-bad/ui/no-media.html', tree / 'page.html')
        result = self.cli('check_ui_csp.py', '--tree', str(tree))
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertEqual(findings(result), {('page.html', 'CSP_DIRECTIVE')})

    def test_empty_build_output_is_not_a_pass(self):
        result = self.cli('check_ui_csp.py', '--tree', str(self.scratch()))
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)


class TripwireTests(CheckTest):
    def test_good_tree(self):
        result = self.cli('check_ui_tripwire.py', root=FIXTURES / 'ui-tripwire-good')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        # The help page outside ui/src and its worker count; the Node tooling under ui/scripts and the top-level
        # ui/tests are not scanned.
        self.assertIn('checked 2 window entries and 3 workers', result.stdout)

    def tree(self, files):
        root = self.scratch()
        for relative, content in files.items():
            (root / relative).parent.mkdir(parents=True, exist_ok=True)
            (root / relative).write_text(content, encoding='utf-8')
        return root

    def test_a_second_file_that_vite_could_load_is_not_the_tripwire(self):
        page = '<html><head><title>t</title></head><body><script type="module" src="/src/main.ts"></script></body></html>'
        for extra in ('ui/src/tripwire/index.js', 'ui/src/tripwire.json'):
            root = self.tree({'ui/index.html': page, 'ui/src/main.ts': 'import "./tripwire";\n',
                              'ui/src/tripwire/index.ts': 'export {};\n', extra: '{}\n'})
            result = self.cli('check_ui_tripwire.py', root=root)
            self.assertEqual(findings(result), {('ui/src/main.ts', 'TRIPWIRE_NOT_FIRST')}, result.stdout)

    def test_long_comment_runs_do_not_stall_the_check(self):
        # A comment that ends with "import" followed by a banner of slashes, and "import" followed by many empty
        # comments: a gap pattern that could split comments again would take exponential time on either.
        page = '<html><head><title>t</title></head><body><script type="module" src="/src/main.ts"></script></body></html>'
        main = ('import "./tripwire";\n// Start the editor after the import\n' + '/' * 120 + '\n'
                + '// see import' + ' /**/' * 120 + '\n')
        root = self.tree({'ui/index.html': page, 'ui/src/main.ts': main, 'ui/src/tripwire/index.ts': 'export {};\n'})
        result = self.cli('check_ui_tripwire.py', root=root, timeout=60)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('checked 1 window entries and 0 workers', result.stdout)

    def test_bad_tree(self):
        result = self.cli('check_ui_tripwire.py', root=FIXTURES / 'ui-tripwire-bad')
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn('checked 4 window entries and 15 workers', result.stdout)
        # Every spelling of import.meta in an entry is found, and a comment that ends a sentence with "import." is not.
        self.assertEqual(len(re.findall(r'^ui/src/meta-entry\.ts:\d+: TRIPWIRE_IMPORT_META ', result.stdout, re.MULTILINE)), 5)
        self.assertEqual(findings(result), {
            ('ui/index.html', 'TRIPWIRE_SCRIPT'),               # an inline classic script
            ('ui/classic.html', 'TRIPWIRE_SCRIPT'),             # a classic script with src
            ('ui/index.html', 'TRIPWIRE_UNRESOLVED'),           # an entry module that does not exist
            ('ui/src/evil.ts', 'TRIPWIRE_NOT_FIRST'),           # the first of two src attributes counts
            ('ui/src/main.tsx', 'TRIPWIRE_NOT_FIRST'),          # another import comes first
            ('ui/src/start.ts', 'TRIPWIRE_UNRESOLVED'),         # new Worker(url) cannot be checked
            ('ui/src/start.ts', 'TRIPWIRE_IMPORT_SCRIPTS'),
            ('ui/src/workers/plain.ts', 'TRIPWIRE_NOT_FIRST'),  # a worker without the tripwire
            ('ui/src/workers/reexport.ts', 'TRIPWIRE_NOT_FIRST'),  # a re-export is evaluated first
            ('ui/src/workers/late.ts', 'TRIPWIRE_NOT_FIRST'),   # a ?worker import
            ('ui/src/workers/commented.ts', 'TRIPWIRE_NOT_FIRST'),  # a worker named in a comment is checked too
            ('ui/src/workers/glob.ts', 'TRIPWIRE_IMPORT_META'),  # Vite hoists eager glob imports above the tripwire
            ('ui/src/meta-entry.ts', 'TRIPWIRE_IMPORT_META'),   # glob spellings with comments, parentheses, escapes
            ('ui/foreign.html', 'TRIPWIRE_PARSE'),              # a script in svg content
            ('ui/cdata.html', 'TRIPWIRE_PARSE'),                # a CDATA section
            ('ui/pi.html', 'TRIPWIRE_PARSE'),                   # a processing instruction
            ('ui/src/workers/gl.ts', 'TRIPWIRE_NOT_FIRST'),     # after a string compared on the same line
            ('ui/src/workers/vk.ts', 'TRIPWIRE_NOT_FIRST'),     # after optional chaining on the same line
            ('ui/src/workers/query-a.ts', 'TRIPWIRE_NOT_FIRST'),  # a ?worker import in a template literal
            ('ui/src/workers/query-b.ts', 'TRIPWIRE_NOT_FIRST'),  # worker as a later query parameter
            ('ui/src/queries.ts', 'TRIPWIRE_UNRESOLVED'),       # a worker path built at run time
            ('ui/src/queries.ts', 'TRIPWIRE_AMBIGUOUS'),        # two files that Vite could load
            ('ui/src/tests/unguarded.ts', 'TRIPWIRE_NOT_FIRST'),  # only the top-level ui/tests is exempt
            ('ui/src/workers/typed.ts', 'TRIPWIRE_NOT_FIRST'),  # a type-only import before the tripwire
            ('ui/src/workers/template.ts', 'TRIPWIRE_NOT_FIRST'),   # import text inside a template literal
            ('ui/src/workers/regex.ts', 'TRIPWIRE_NOT_FIRST'),  # a quote in a regex literal, then a comment
            ('ui/src/workers/same-line.ts', 'TRIPWIRE_NOT_FIRST'),  # an import that does not start its line
            ('ui/help/search.ts', 'TRIPWIRE_NOT_FIRST'),        # a worker of a page outside ui/src
        }, result.stdout)


class TokenTests(CheckTest):
    def tree(self):
        root = self.scratch()
        for relative in ('docs/design/tokens.json', 'docs/design/tools/build_kit.py', 'docs/design/tools/tokenlib.py',
                         'ui/src/generated/tokens.css'):
            (root / relative).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(ROOT / relative, root / relative)
        return root

    def test_checked_in_file_is_current(self):
        result = self.cli('gen_ui_tokens.py', '--check')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_token_change_without_regeneration_fails(self):
        root = self.tree()
        path = root / 'docs/design/tokens.json'
        tokens = json.loads(path.read_text(encoding='utf-8'))
        tokens['meta']['version'] = tokens['meta']['version'] + '-changed'
        path.write_text(json.dumps(tokens), encoding='utf-8')
        self.assert_cli_finding(self.cli('gen_ui_tokens.py', '--check', root=root), 'UI_TOKENS_DRIFT')

    def test_hand_edit_fails(self):
        root = self.tree()
        path = root / 'ui/src/generated/tokens.css'
        path.write_text(path.read_text(encoding='utf-8').replace('--c-pane-well: #', '--c-pane-well: #0', 1), encoding='utf-8')
        self.assert_cli_finding(self.cli('gen_ui_tokens.py', '--check', root=root), 'UI_TOKENS_DRIFT')

    def test_generator_header_and_values(self):
        text = (ROOT / 'ui/src/generated/tokens.css').read_text(encoding='utf-8')
        self.assertTrue(text.startswith('/* GENERATED FILE. Do not edit.\n   Source: tokens.json'))
        kit = (ROOT / 'docs/design/mockups/kit.css').read_text(encoding='utf-8')
        # The colour variables of the UI and of the design kit come from the same code and the same tokens.
        colour = re.compile(r'^\s*(--c-[\w-]+):\s*([^;]+);', re.MULTILINE)
        ui_colours = dict(colour.findall(text))
        self.assertGreater(len(ui_colours), 100)
        self.assertEqual(ui_colours, {k: v for k, v in colour.findall(kit) if k in ui_colours})


class UiWorkFolderTests(CheckTest):
    """run_ui.py clears only folders outside the repository that carry its marker."""

    def prepare(self, work, **options):
        import run_ui
        from _common import CouldNotRun
        try:
            run_ui.prepare(ROOT, work, **options)
        except CouldNotRun as exc:
            return str(exc)
        return None

    def test_a_step_that_hangs_is_ended_with_its_processes(self):
        import run_ui
        started, over = (self.scratch() / name for name in ('started', 'over'))
        # The child holds the output pipe open, as a hanging test file does, so the step would wait until it is over if
        # only the parent were ended.
        child = (f'import pathlib, time; pathlib.Path({str(started)!r}).touch(); time.sleep(60); '
                 f'pathlib.Path({str(over)!r}).touch()')
        parent = f'import subprocess, sys; print("started", flush=True); subprocess.run([sys.executable, "-c", {child!r}])'
        with contextlib.redirect_stdout(io.StringIO()) as shown, self.popen_until(started):
            status, output = run_ui.step('hanging step', [sys.executable, '-c', parent], ROOT, None, limit=1)
        self.assertFalse(over.exists())
        self.assertEqual(status, 1)
        self.assertIn('started', output)
        self.assertIn('hanging step did not end within 1 s', shown.getvalue())

    def test_a_step_reports_its_status_and_its_output(self):
        import run_ui
        program = 'import sys; print("out", flush=True); print("err", file=sys.stderr); sys.exit(3)'
        with contextlib.redirect_stdout(io.StringIO()) as shown:
            result = run_ui.step('step', [sys.executable, '-c', program], ROOT, None)
        self.assertEqual(result, (3, 'out\nerr\n'))
        # The findings refer to the output above them.
        self.assertTrue(shown.getvalue().endswith('\nout\nerr\n'), shown.getvalue())

    def test_cmd_special_characters_are_refused_on_windows(self):
        # cmd.exe would cut "R&D" at the & and hand npm another folder.
        for name in ('R&D', 'a^b', 'x%OS%y', 'a!b', 'a(b)'):
            work = self.scratch() / name
            self.assertIn('cmd.exe', self.prepare(work, windows=True) or '', name)
            self.assertFalse(work.exists(), name)
        self.assertIsNone(self.prepare(self.scratch() / 'plain-name', windows=True))

    def test_inside_the_repository_is_refused(self):
        self.assertIn('outside the repository', self.prepare(ROOT / 'ui' / 'work'))
        self.assertFalse((ROOT / 'ui' / 'work').exists())

    def test_a_folder_that_holds_the_repository_is_refused(self):
        self.assertIn('outside the repository', self.prepare(ROOT.parent))

    def test_unmarked_folder_with_files_is_refused(self):
        work = self.scratch()
        (work / 'keep.txt').write_text('user data', encoding='utf-8')
        self.assertIn('no .utai-ui-work marker', self.prepare(work))
        self.assertEqual((work / 'keep.txt').read_text(encoding='utf-8'), 'user data')

    def test_empty_or_marked_folder_is_accepted(self):
        work = self.scratch() / 'new'
        self.assertIsNone(self.prepare(work))
        self.assertTrue((work / '.utai-ui-work').is_file())
        (work / 'tree').mkdir()
        self.assertIsNone(self.prepare(work))
