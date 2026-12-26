from support import CheckTest, FIXTURES
from check_realtime import findings, lex

# Every finding the must-fail fixture is meant to produce, in report order,
# relative to crates/utai-audio-fixture/src/rt/.
MUST_FAIL = [
    'child.rs:3: RT_GLOB glob import',  # glob after an inner attribute at the file start
    'child.rs:4: RT_WORKSPACE workspace path outside rt: super::super::project::render',
    'mod.rs:2: RT_IO import std::fs',  # nested use tree
    'mod.rs:2: RT_LOCK forbidden name Mutex',
    'mod.rs:3: RT_GLOB glob import',
    'mod.rs:3: RT_WORKSPACE workspace import outside rt: crate::allowed::*',
    'mod.rs:4: RT_ALLOC Vec::new',  # turbofish
    'mod.rs:4: RT_LOG macro println',
    'mod.rs:4: RT_PANIC macro panic',
    'mod.rs:6: RT_IMPORT renamed import',
    'mod.rs:7: RT_IMPORT renamed import',
    'mod.rs:8: RT_IMPORT extern crate',
    'mod.rs:9: RT_ALIAS type alias with forbidden type',
    'mod.rs:11: RT_PANIC method unwrap',  # Option::unwrap(x) and .map(Option::unwrap)
    'mod.rs:12: RT_ALLOC method collect',
    'mod.rs:12: RT_ALLOC method to_owned',
    'mod.rs:12: RT_ALLOC method to_string',
    'mod.rs:13: RT_ALLOC Box::new',  # qualified calls
    'mod.rs:13: RT_ALLOC Vec::new',
    'mod.rs:14: RT_PANIC macro debug_assert',
    'mod.rs:14: RT_PANIC macro debug_assert_eq',
    'mod.rs:14: RT_PANIC macro debug_assert_ne',
    'mod.rs:14: RT_PANIC panic_any',
    'mod.rs:15: RT_LOCK thread::Builder',
    'mod.rs:15: RT_LOCK thread::scope',
    'mod.rs:15: RT_LOCK thread::sleep',
    'mod.rs:16: RT_LOG macro println',  # after a quote character literal
    'mod.rs:18: RT_ESCAPE path attribute',
    'mod.rs:19: RT_ESCAPE include macro',
    'mod.rs:20: RT_WORKSPACE workspace import outside rt: crate::project::render',
    'mod.rs:20: RT_WORKSPACE workspace path outside rt: crate::project::render',
    'mod.rs:21: RT_GLOB glob import',  # inner attributes in inline modules
    'mod.rs:22: RT_IO import std::fs',
    'mod.rs:23: RT_IMPORT renamed import',
    'mod.rs:24: RT_WORKSPACE workspace path outside rt: ::utai_audio_engine::project::render',
    'mod.rs:25: RT_ESCAPE path attribute',  # through cfg_attr
    'mod.rs:26: RT_WORKSPACE workspace path outside rt: crate::project::rt::helper',
    'mod.rs:27: RT_WORKSPACE workspace path outside rt: utai_audio_engine::project::rt::helper',
    'mod.rs:28: RT_WORKSPACE workspace path outside rt: super::project::render',
    'mod.rs:29: RT_WORKSPACE workspace path outside rt: crate::OutputFormat',  # plain data of another crate
    'mod.rs:30: RT_LOCK method lock',
]


def codes(source, **options):
    return {item[1] for item in findings(source, **options)}


class RealtimeTests(CheckTest):
    def assert_codes(self, cases):
        for source, code, options in cases:
            with self.subTest(source=source, options=options):
                self.assertEqual(codes(source, **options), {code} if code else set())

    def test_must_fail_has_every_kind_and_correct_lines(self):
        result = self.cli('check_realtime.py', root=FIXTURES / 'realtime-bad', timeout=30)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        prefix = 'crates/utai-audio-fixture/src/rt/'
        reported = [line[len(prefix):] for line in result.stdout.replace('\\', '/').splitlines() if line.startswith(prefix)]
        self.assertEqual(reported, MUST_FAIL)
        self.assertIn(f'realtime: {len(MUST_FAIL)} findings, 0 operational errors; FAIL', result.stdout)

    def test_clean_modules(self):
        result = self.cli('check_realtime.py', root=FIXTURES / 'realtime-good', timeout=60)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn('realtime: checked 3 Rust files', result.stdout)

    def test_literals_comments_and_lifetimes(self):
        result = self.cli('check_realtime.py', root=FIXTURES / 'realtime-literals')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        tokens = lex("fn copy<'a>(a: &'a [f32]) { let quote = '\\''; } println!();")
        self.assertIn('println', [t.value for t in tokens])
        self.assertEqual(findings("/* outer /* nested */ */\nlet x = r###\"panic!()\"###;\nprintln!();")[0][:2], (3, 'RT_LOG'))

    def test_every_forbidden_form_and_turbofish(self):
        cases = {
            'RT_LOG': ['utai_log', *[m + '!()' for m in ('trace', 'debug', 'info', 'warn', 'error', 'log', 'println', 'eprintln', 'print', 'eprint', 'dbg')], 'log::trace!()'],
            'RT_PANIC': [*[m + '!()' for m in ('panic', 'todo', 'unimplemented', 'unreachable', 'assert', 'assert_eq', 'assert_ne')], *['x.' + m + '()' for m in ('unwrap', 'expect', 'unwrap_err', 'expect_err')]],
            'RT_LOCK': [*[m for m in ('Mutex', 'RwLock', 'Condvar', 'Barrier', 'mpsc', 'Once', 'OnceLock', 'LazyLock', 'parking_lot', 'AcquireSRWLock', 'EnterCriticalSection')], 'x.lock()', 'thread::spawn()', 'use std::{thread::{spawn}};'],
            'RT_ALLOC': ['format!()', 'vec![]', *[f'{kind}::{method}()' for kind, methods in {'Box': ('new', 'pin', 'from'), 'Arc': ('new',), 'Rc': ('new',), 'Vec': ('new', 'with_capacity'), 'String': ('new', 'from', 'with_capacity')}.items() for method in methods], 'Vec::<f32>::new()', 'Box::<Vec<T>>::new()', *['x.' + m + '::<T>()' for m in ('to_string', 'to_owned', 'to_vec', 'collect', 'into_boxed_slice')]],
            'RT_IO': ['std::fs', 'std::io', 'std::net', 'std::process', 'utai_ipc', 'Storage::FileSystem', 'System::Pipes', 'use std::{fs as disk, io::{Write}, net};', 'use windows_sys::{Win32::{Storage::{FileSystem}}};'],
            'RT_GLOB': ['use allowed::*;', 'use allowed::{nested::{*}};'],
        }
        for code, sources in cases.items():
            for source in sources:
                with self.subTest(source=source):
                    self.assertIn(code, {item[1] for item in findings(source)})
        self.assertEqual(findings('MutexBuffer; OnceMore; x.unwrap_or(0); x.lock_free();'), [])

    def test_unterminated_literals_fail_and_no_files_fails(self):
        for source in ('r##"unterminated', '"unterminated', '/* unterminated'):
            self.assertEqual(findings(source)[0][1], 'RT_LEX')
        result = self.cli('check_realtime.py', root=FIXTURES / 'realtime-good/crates')
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn('RT_MISSING', result.stdout)
        # Fixture trees outside root/crates never participate in a repository run.
        result = self.cli('check_realtime.py')
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_generic_arguments_remain_visible_and_raw_keywords_are_names(self):
        for source, code in [('pass::<Mutex<()>>()', 'RT_LOCK'), ('pass::<std::fs::File>()', 'RT_IO'), ('pass::<utai_ipc::Connection>()', 'RT_IO'), ('Box::<fn() -> u8>::new(value)', 'RT_ALLOC'), ('Vec::<[u8; {if 1 < 2 {1} else {0}}]>::new()', 'RT_ALLOC')]:
            with self.subTest(source=source):
                self.assertIn(code, {f[1] for f in findings(source)})
        self.assertEqual(findings('fn f() { x.r#use() * 2; }'), [])

    def test_names_are_whole_unicode_identifiers(self):
        self.assertEqual(findings(chr(0x3bc) + 'Mutex;'), [])
        self.assertEqual(findings('e' + chr(0x301) + 'Mutex;'), [])
        self.assertIn('RT_LOCK', {f[1] for f in findings('r#Mutex;')})

    def test_renames_aliases_qualified_calls_and_escapes(self):
        self.assert_codes([(source, code, {}) for source, code in [
            ('use std::println as say; say!();', 'RT_IMPORT'), ('use std::vec::Vec as V; V::new();', 'RT_IMPORT'),
            ('use std as s; s::fs::write();', 'RT_IMPORT'), ('extern crate std;', 'RT_IMPORT'),
            ('type V = Vec<f32>;', 'RT_ALIAS'), ('type A = std::sync::Arc<u8>;', 'RT_ALIAS'),
            ('Option::unwrap(x)', 'RT_PANIC'), ('.map(Option::unwrap)', 'RT_PANIC'),
            ('type AfterConst = Wrapper<{ let n = 1; n }, Vec<f32>>;', 'RT_ALIAS'),
            ('Iterator::collect::<Vec<_>>(it)', 'RT_ALLOC'), ('ToString::to_string(&x)', 'RT_ALLOC'),
            ('.map(str::to_owned)', 'RT_ALLOC'), ('<Vec<f32>>::new()', 'RT_ALLOC'), ('<Box<_>>::new(x)', 'RT_ALLOC'),
            ('<std::vec::Vec<f32>>::new()', 'RT_ALLOC'), ('debug_assert!(true)', 'RT_PANIC'),
            ('debug_assert_eq!(x,y)', 'RT_PANIC'), ('debug_assert_ne!(x,y)', 'RT_PANIC'), ('panic_any(x)', 'RT_PANIC'),
            ('thread::sleep(x)', 'RT_LOCK'), ('thread::Builder::new()', 'RT_LOCK'), ('thread::scope(f)', 'RT_LOCK'),
            ('#[path = "other.rs"] mod other;', 'RT_ESCAPE'), ('include!("other.rs");', 'RT_ESCAPE'),
            ('crate::project::render()', 'RT_WORKSPACE'), ('super::helper()', 'RT_WORKSPACE'),
            ('self::super::helper()', 'RT_WORKSPACE'), ('utai_audio_engine::project::render()', 'RT_WORKSPACE'),
            ('use crate::{project::{render}};', 'RT_WORKSPACE'),
        ]])
        for kind in ('Box','Vec','String','Arc','Rc','Mutex','RwLock','Condvar','Barrier','Once','OnceLock','LazyLock'):
            self.assertIn('RT_ALIAS', {f[1] for f in findings('type Hidden = ' + kind + '<u8>;')})

    def test_inner_attributes_do_not_hide_imports(self):
        self.assert_codes([(source, code, {}) for source, code in [
            ('#![allow(unused)] use std::sync::*;', 'RT_GLOB'),
            ('#![allow(unused)] use std::{fs};', 'RT_IO'),
            ('#![allow(unused)] use std::vec::Vec as V;', 'RT_IMPORT'),
            ('mod m { #![allow(unused)] use std::sync::*; }', 'RT_GLOB'),
            ('mod m { #![allow(unused)] use std::{fs}; }', 'RT_IO'),
            ('mod m { #![allow(unused)] use std as s; }', 'RT_IMPORT'),
            ('fn f() { #![allow(unused)] use std::sync::Arc as A; }', 'RT_IMPORT'),
            ('#![allow(unused)] use crate::{project::render};', 'RT_WORKSPACE'),
            ('#![allow(unused)] use std::sync::atomic::{AtomicU64, Ordering};', None),
        ]])

    def test_absolute_paths_start_at_a_leading_separator(self):
        self.assert_codes([(source, code, {}) for source, code in [
            ('::utai_audio_engine::project::render()', 'RT_WORKSPACE'),
            ('fn f() { ::utai_audio_engine::project::render(); }', 'RT_WORKSPACE'),
            ('fn f() -> u8 { return ::utai_audio_engine::project::level(); }', 'RT_WORKSPACE'),
            ('for x in ::utai_audio_engine::project::clips() {}', 'RT_WORKSPACE'),
            ('use ::utai_audio_engine::project::render;', 'RT_WORKSPACE'),
            ('::utai_audio_device::rt::poll(); ::std::hint::spin_loop();', None),
            # Segments after a name, a generic list or a call are not path starts.
            ('<T as Trait>::utai_method(); Vec::<u8>::utai_len(); f()::crate_x;', None),
        ]])

    def test_path_attribute_keys_anywhere_in_an_attribute(self):
        self.assert_codes([(source, code, {}) for source, code in [
            ('#[cfg_attr(all(), path = "other.rs")] mod other;', 'RT_ESCAPE'),
            ('#[cfg_attr(all(), cfg_attr(all(), path = "other.rs"))] mod other;', 'RT_ESCAPE'),
            ('#[cfg_attr(all(), allow(unused), path = "other.rs")] mod other;', 'RT_ESCAPE'),
            ('#![cfg_attr(all(), path = "other.rs")]', 'RT_ESCAPE'),
            ('#[cfg_attr(all(), allow(unused))] mod other {} fn f(path: u8) -> u8 { path }', None),
            ('#[doc = "path = x"] struct S { path: u8 } fn g(s: &S) -> u8 { s.path }', None),
        ]])

    def test_listed_names_after_a_dot_need_a_call(self):
        self.assert_codes([(source, code, {}) for source, code in [
            ('s.lock; x.collect; s.expect; (s.unwrap)(1);', None),
            ('x.lock()', 'RT_LOCK'),
            ('let f = Option::unwrap;', 'RT_PANIC'),
            ('x.collect::<Vec<_>>()', 'RT_ALLOC'),
        ]])

    def test_rt_must_follow_the_crate_root_and_super_resolves_per_file(self):
        child, grandchild = {'module': ('rt', 'x')}, {'module': ('rt', 'a', 'b')}
        device, engine = {'crate': 'utai_audio_device'}, {'crate': 'utai_audio_engine'}
        self.assert_codes([
            ('crate::project::rt::helper()', 'RT_WORKSPACE', {}),
            ('use crate::project::rt::helper;', 'RT_WORKSPACE', {}),
            ('crate::rt::helper()', None, {}),
            ('utai_audio_engine::project::rt::helper()', 'RT_WORKSPACE', {}),
            ('utai_core::rt::helper()', 'RT_WORKSPACE', {}),
            ('utai_audio_device::rt::WaitResult', None, {}),
            # In src/rt/mod.rs super is the crate root.
            ('super::project::render()', 'RT_WORKSPACE', {}),
            ('super::rt::helper()', None, {}),
            # In src/rt/x.rs super stays in rt.
            ('super::helper(); self::helper();', None, child),
            ('super::super::project::render()', 'RT_WORKSPACE', child),
            ('use super::super::{rt::helper};', None, child),
            ('use super::super::{project::render};', 'RT_WORKSPACE', child),
            ('super::super::rt::helper()', None, grandchild),
            ('use crate::rt::{self, helper};', None, {}),
            # Plain data is allowed only as the exact item of the crate that defines it.
            ('use crate::OutputFormat; fn f(x: crate::OutputFormat) {}', None, device),
            ('fn f(x: super::OutputFormat) {}', None, device),
            ('use utai_audio_device::OutputFormat;', None, engine),
            ('crate::OutputFormat', 'RT_WORKSPACE', engine),
            ('crate::OutputFormat', 'RT_WORKSPACE', {}),
            ('crate::OutputFormat::describe()', 'RT_WORKSPACE', device),
        ])

    def test_precise_capture_inequality_and_quote_char(self):
        source = "fn f<'a>(x: &'a [f32]) -> impl Iterator<Item = &'a f32> + use<'a> { let n = 1; x.iter().skip(n) }"
        # The fixture contains this precise capture and is checked in a child
        # with a timeout above, so a parser regression cannot hang this process.
        self.assertIn('use', [token.value for token in lex(source)])
        self.assertEqual(findings('error != 0; info != x;'), [])
        quote = chr(34)
        self.assertIn('RT_LOG', {f[1] for f in findings("let q = '" + quote + "'; println!();")})
        self.assertIn('RT_ALLOC', {f[1] for f in findings("fn f<'a>(x: &'a u8) -> char { '" + quote + "' } fn g() { Vec::new(); }")})
        self.assertIn('RT_LOG', {f[1] for f in findings("let q = '\"'; println!();")})
        self.assertIn('RT_ALLOC', {f[1] for f in findings("fn f<'a>(x: &'a u8) -> char { '\"' } fn g() { Vec::new(); }")})
        self.assertEqual(findings('use crate::OutputFormat; utai_audio_device::rt::WaitResult;', crate='utai_audio_device'), [])
        self.assertEqual(findings('self::copy(); super::helper();', module=('rt', 'x')), [])
        self.assert_codes([
            ('crate::rt::super::project::render();', 'RT_WORKSPACE', {}),
            ('use crate::{rt::{super::project::render}};', 'RT_WORKSPACE', {}),
            ('#[allow(unused)] pub(crate) use std as alias;', 'RT_IMPORT', {}),
        ])

    def test_missing_root_cannot_check(self):
        result = self.cli('check_realtime.py', root=FIXTURES / 'realtime-root-absent', timeout=60)
        self.assertEqual(result.returncode, 2)
        self.assertIn('check_realtime: 0 findings, 1 operational errors; NOT RUN', result.stdout + result.stderr)

    def test_existing_audio_crates_require_root_modules(self):
        result = self.cli('check_realtime.py', root=FIXTURES / 'realtime-missing', timeout=60)
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        for crate in ('utai-audio-engine', 'utai-audio-device'):
            self.assertIn(crate + '/src/rt/mod.rs:1: RT_MISSING', result.stdout.replace('\\','/'))
