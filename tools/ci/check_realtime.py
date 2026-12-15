"""Reject non-real-time operations in the audio crates' real-time modules."""
from dataclasses import dataclass
from pathlib import Path
import re
import sys
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, parser, read, run


@dataclass(frozen=True)
class Token:
    value: str
    line: int
    raw: bool = False


RAW = re.compile(r'(?:br|cr|r)(#*)"')
CHAR = re.compile(r"(?:b)?'(?:[^'\\\r\n]|\\(?:[nrt0'\"\\]|x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}))'")


def lex(source):
    """Keep token lines while discarding literals and nested comments, never lifetimes."""
    tokens = []
    at, line, length = 0, 1, len(source)
    while at < length:
        ch = source[at]
        if ch.isspace():
            line += ch == '\n'
            at += 1
            continue
        if source.startswith('//', at):
            end = source.find('\n', at)
            at = length if end < 0 else end
            continue
        if source.startswith('/*', at):
            start, depth = at, 1
            at += 2
            while at < length and depth:
                if source.startswith('/*', at):
                    depth += 1
                    at += 2
                elif source.startswith('*/', at):
                    depth -= 1
                    at += 2
                else:
                    at += 1
            if depth:
                raise ValueError((line, 'unterminated block comment'))
            line += source[start:at].count('\n')
            continue
        raw = RAW.match(source, at)
        if raw:
            end = source.find('"' + raw.group(1), raw.end())
            if end < 0:
                raise ValueError((line, 'unterminated raw string'))
            end += 1 + len(raw.group(1))
            line += source[at:end].count('\n')
            at = end
            continue
        char = CHAR.match(source, at)
        if char:
            at = char.end()
            continue
        prefix = 1 if ch == '"' else 2 if source.startswith(('b"', 'c"'), at) else 0
        if prefix:
            start = at
            at += prefix
            closed = False
            while at < length:
                if source[at] == '\\':
                    at += 2
                elif source[at] == '"':
                    at += 1
                    closed = True
                    break
                else:
                    at += 1
            if not closed:
                raise ValueError((line, 'unterminated string'))
            line += source[start:at].count('\n')
            continue
        begin = at + 2 if source.startswith('r#', at) else at
        if begin < length and source[begin].isidentifier():
            end = begin + 1
            while end < length and ('a' + source[end]).isidentifier():
                end += 1
            tokens.append(Token(source[begin:end], line, begin != at))
            at = end
        elif source.startswith(('::', '->', '=>', '!='), at):
            tokens.append(Token(source[at:at + 2], line))
            at += 2
        else:
            tokens.append(Token(ch, line))
            at += 1
    return tokens


def without_turbofish(tokens):
    result = []
    at = 0
    while at < len(tokens):
        if tokens[at].value == '::' and at + 1 < len(tokens) and tokens[at + 1].value == '<':
            depth = 1
            end = at + 2
            groups = []
            closing = {')': '(', ']': '[', '}': '{'}
            while end < len(tokens) and depth:
                value = tokens[end].value
                if value in ('(', '[', '{'):
                    groups.append(value)
                elif value in closing and groups and groups[-1] == closing[value]:
                    groups.pop()
                elif not groups:
                    depth += (value == '<') - (value == '>')
                end += 1
            if depth == 0:
                at = end
                continue
        result.append(tokens[at])
        at += 1
    return result


def use_declarations(tokens):
    """Every use keyword declares an import except an edition-2024 precise capture (use<..>).

    Whatever precedes the keyword (outer or inner attributes, visibility) is
    irrelevant, so an inner attribute cannot hide the declaration after it.
    """
    for at, token in enumerate(tokens):
        if token.value != 'use' or token.raw or at + 1 == len(tokens) or tokens[at + 1].value == '<':
            continue
        end = at + 1
        while end < len(tokens) and tokens[end].value != ';':
            end += 1
        yield tokens[at + 1:end]


def use_paths(tokens):
    """Expand bounded use trees; a malformed child can never stall a group."""
    def tree(items, at, prefix):
        path = list(prefix)
        while at < len(items):
            token = items[at]
            if token.value == '{':
                at += 1
                while at < len(items) and items[at].value != '}':
                    previous = at
                    at = yield from tree(items, at, path)
                    if at < len(items) and items[at].value == ',':
                        at += 1
                    if at <= previous:
                        break
                return min(at + 1, len(items))
            if token.value in (',', '}', ';'):
                yield path
                return at
            if token.value == 'as' and not token.raw:
                yield path
                at += 1
                while at < len(items) and items[at].value not in (',', '}', ';'):
                    at += 1
                return at
            if token.value != '::':
                path.append(token)
            at += 1
        yield path
        return at
    for declaration in use_declarations(tokens):
        yield from tree(declaration, 0, [])


LOG = {'trace', 'debug', 'info', 'warn', 'error', 'log', 'println', 'eprintln', 'print', 'eprint', 'dbg'}
PANIC = {'panic', 'todo', 'unimplemented', 'unreachable', 'assert', 'assert_eq', 'assert_ne', 'debug_assert', 'debug_assert_eq', 'debug_assert_ne'}
LOCK = {'Mutex', 'RwLock', 'Condvar', 'Barrier', 'mpsc', 'Once', 'OnceLock', 'LazyLock', 'parking_lot',
        'AcquireSRWLock', 'AcquireSRWLockExclusive', 'AcquireSRWLockShared', 'EnterCriticalSection'}
METHODS = {'unwrap': 'RT_PANIC', 'expect': 'RT_PANIC', 'unwrap_err': 'RT_PANIC', 'expect_err': 'RT_PANIC',
           'lock': 'RT_LOCK', 'to_string': 'RT_ALLOC', 'to_owned': 'RT_ALLOC', 'to_vec': 'RT_ALLOC',
           'collect': 'RT_ALLOC', 'into_boxed_slice': 'RT_ALLOC'}
ALLOC = {'Box': {'new', 'pin', 'from'}, 'Arc': {'new'}, 'Rc': {'new'}, 'Vec': {'new', 'with_capacity'},
         'String': {'new', 'from', 'with_capacity'}}
PATHS = {('std', 'fs'): 'RT_IO', ('std', 'io'): 'RT_IO', ('std', 'net'): 'RT_IO',
         ('std', 'process'): 'RT_IO', ('Storage', 'FileSystem'): 'RT_IO', ('System', 'Pipes'): 'RT_IO',
         ('thread', 'spawn'): 'RT_LOCK', ('thread', 'sleep'): 'RT_LOCK',
         ('thread', 'Builder'): 'RT_LOCK', ('thread', 'scope'): 'RT_LOCK'}


ALIAS_TYPES = set(ALLOC) | {'Mutex', 'RwLock', 'Condvar', 'Barrier', 'Once', 'OnceLock', 'LazyLock'}
# Plain data reachable from real-time code, keyed by the crate that defines it.
# Each entry is an exact item path from that crate's root.
PLAIN_DATA = {
    'utai_audio_device': {
        ('OutputFormat',),  # Copy-only numeric fields; no code or owned resources.
    },
}
# Keywords are not path segments, so a :: after one starts an absolute path
# (return ::x, in ::x). The path keywords self, super, crate and Self are
# segments and are absent here.
KEYWORDS = {'as', 'async', 'await', 'break', 'const', 'continue', 'dyn', 'else', 'enum', 'extern', 'false', 'fn',
            'for', 'if', 'impl', 'in', 'let', 'loop', 'match', 'mod', 'move', 'mut', 'pub', 'ref', 'return',
            'static', 'struct', 'trait', 'true', 'type', 'unsafe', 'use', 'where', 'while', 'abstract', 'become',
            'box', 'do', 'final', 'gen', 'macro', 'override', 'priv', 'try', 'typeof', 'unsized', 'virtual', 'yield'}


def ends_path_segment(token):
    """True when a following :: continues a path instead of starting an absolute one."""
    if token.value in ('>', ')'):
        return True
    return token.value.isidentifier() and (token.raw or token.value not in KEYWORDS)


def workspace_target(names, module, crate):
    """Resolve a workspace path to (crate, segments from that crate's root).

    module is the checked file's module path below src (('rt',) for
    src/rt/mod.rs, ('rt', 'x') for src/rt/x.rs). None means the path leaves
    a crate root or uses self, super or crate after its first segments.
    """
    first, rest = names[0], list(names[1:])
    if first == 'crate':
        owner, base = crate, []
    elif first in ('self', 'super'):
        owner, base, rest = crate, list(module), list(names)
        while rest and rest[0] in ('self', 'super'):
            if rest.pop(0) == 'super':
                if not base:
                    return None
                base.pop()
    else:
        owner, base = first, []
    if any(name in ('crate', 'self', 'super') for name in rest):
        return None
    return owner, tuple(base + rest)


def workspace_path_allowed(names, module, crate):
    target = workspace_target(names, module, crate)
    if target is None:
        return False
    owner, segments = target
    if segments in PLAIN_DATA.get(owner, set()):
        return True
    # rt must be the first segment below this crate's root or below the root
    # of another audio crate; only those trees are scanned.
    local = names[0] in ('crate', 'self', 'super')
    return bool(segments) and segments[0] == 'rt' and (local or owner.startswith('utai_audio_'))


def findings(source, module=('rt',), crate=None):
    """Findings for one real-time file; module and crate as in workspace_target."""
    try:
        original = lex(source)
    except ValueError as exc:
        line, detail = exc.args[0]
        return [(line, 'RT_LEX', detail)]
    found = set()
    def add(token, code, detail):
        found.add((token.line, code, detail))
    def scan(tokens):
        values = [t.value for t in tokens]
        for at, token in enumerate(tokens):
            word = token.value
            after = values[at + 1] if at + 1 < len(values) else None
            before = values[at - 1] if at else None
            if word in LOCK:
                add(token, 'RT_LOCK', 'forbidden name ' + word)
            if word == 'panic_any':
                add(token, 'RT_PANIC', 'panic_any')
            if word == 'extern' and after == 'crate':
                add(token, 'RT_IMPORT', 'extern crate')
            if word == 'include' and after == '!':
                add(token, 'RT_ESCAPE', 'include macro')
            if word == 'type' and not token.raw:
                end = at + 1
                groups = []
                closing = {')': '(', ']': '[', '}': '{'}
                while end < len(values):
                    value = values[end]
                    if value == ';' and not groups:
                        break
                    if value in ('(', '[', '{'):
                        groups.append(value)
                    elif value in closing and groups and groups[-1] == closing[value]:
                        groups.pop()
                    end += 1
                definition = values[at + 1:end]
                if '=' in definition and any(name in ALIAS_TYPES for name in definition[definition.index('=') + 1:]):
                    add(token, 'RT_ALIAS', 'type alias with forbidden type')
            if word == 'utai_log':
                add(token, 'RT_LOG', 'logging crate')
            if word == 'utai_ipc':
                add(token, 'RT_IO', 'IPC crate')
            if after == '!':
                if word in LOG:
                    add(token, 'RT_LOG', 'macro ' + word)
                if word in PANIC:
                    add(token, 'RT_PANIC', 'macro ' + word)
                if word in {'format', 'vec'}:
                    add(token, 'RT_ALLOC', 'macro ' + word)
            # A listed name after . is a call only with ( (s.lock is a field
            # read); after :: it is a call or a function value.
            if word in METHODS and (before == '::' or (before == '.' and after == '(')):
                add(token, METHODS[word], 'method ' + word)
            if at + 2 < len(values) and after == '::':
                target = values[at + 2]
                if target in ALLOC.get(word, set()):
                    add(token, 'RT_ALLOC', word + '::' + target)
                if (word, target) in PATHS:
                    add(token, PATHS[word, target], word + '::' + target)
    # Normalizing call syntax must never hide forbidden code in generic arguments.
    scan(original)
    normalized = without_turbofish(original)
    scan(normalized)
    # Qualified inherent calls, such as <Vec<f32>>::new, retain the outer brackets.
    for at, token in enumerate(normalized):
        if token.value != '<' or at + 1 >= len(normalized):
            continue
        depth, end = 1, at + 1
        while end < len(normalized) and depth:
            depth += (normalized[end].value == '<') - (normalized[end].value == '>')
            end += 1
        if depth == 0 and end + 1 < len(normalized) and normalized[end].value == '::':
            kind_at = at + 1
            while kind_at + 2 < end and normalized[kind_at + 1].value == '::' and normalized[kind_at + 2].value.isidentifier():
                kind_at += 2
            kind = normalized[kind_at].value
            method = normalized[end + 1].value
            if method in ALLOC.get(kind, set()):
                add(token, 'RT_ALLOC', kind + '::' + method)
    for declaration in use_declarations(original):
        for token in declaration:
            if token.value == 'as' and not token.raw:
                add(token, 'RT_IMPORT', 'renamed import')
    # path as an attribute key anywhere in an outer or inner attribute,
    # including through cfg_attr, can load a file the lint never sees.
    for at, token in enumerate(original):
        if token.value != '#':
            continue
        start = at + 1
        if start < len(original) and original[start].value == '!':
            start += 1
        if start >= len(original) or original[start].value != '[':
            continue
        depth, end = 0, start
        while end < len(original):
            depth += (original[end].value == '[') - (original[end].value == ']')
            end += 1
            if not depth:
                break
        for inner in range(start + 1, end):
            if original[inner].value != 'path':
                continue
            previous = original[inner - 1].value
            following = original[inner + 1].value if inner + 1 < len(original) else None
            if inner == start + 1 or (previous in ('(', ',') and following == '='):
                add(original[inner], 'RT_ESCAPE', 'path attribute')
    # Workspace calls must stay within the audited real-time trees. Plain data
    # exceptions have no callable behavior and are deliberately exact paths.
    for at, token in enumerate(original):
        if token.value not in ('crate', 'super', 'self') and not token.value.startswith('utai_'):
            continue
        absolute = at >= 1 and original[at - 1].value == '::'
        # An inner segment follows a :: that ends a name, a generic list or a
        # call; any other :: starts an absolute path (::utai_x::f()).
        if absolute and at >= 2 and ends_path_segment(original[at - 2]):
            continue
        path = [token.value]
        end = at + 1
        while end + 1 < len(original) and original[end].value == '::' and original[end + 1].value.isidentifier():
            path.append(original[end + 1].value)
            end += 2
        # A use group or glob continues the path; the use-tree check below covers it.
        if end + 1 < len(original) and original[end].value == '::' and original[end + 1].value in ('{', '*'):
            continue
        if len(path) > 1 and not workspace_path_allowed(tuple(path), module, crate):
            add(token, 'RT_WORKSPACE', 'workspace path outside rt: ' + '::' * absolute + '::'.join(path))
    for path in use_paths(original):
        names = tuple(t.value for t in path)
        # use a::b::{self} imports a::b itself.
        if len(names) > 1 and names[-1] == 'self':
            names = names[:-1]
        if names and (names[0] in ('crate', 'super', 'self') or names[0].startswith('utai_')) and not workspace_path_allowed(names, module, crate):
            add(path[0], 'RT_WORKSPACE', 'workspace import outside rt: ' + '::'.join(names))
        for token in path:
            if token.value == '*':
                add(token, 'RT_GLOB', 'glob import')
        for left, right in zip(path, path[1:]):
            pair = left.value, right.value
            if pair in PATHS:
                add(left, PATHS[pair], 'import ' + '::'.join(pair))
            if right.value in ALLOC.get(left.value, set()):
                add(left, 'RT_ALLOC', 'import ' + '::'.join(pair))
    return sorted(found)


def main():
    args = parser(__doc__).parse_args()
    root = args.root.resolve()
    if not root.is_dir():
        raise CouldNotRun('repository root does not exist')
    report = Report('realtime')
    paths = sorted(root.glob('crates/utai-audio-*/src/rt/**/*.rs'))
    if not paths:
        report.add('crates', 1, 'RT_MISSING', 'no audio real-time modules found')
    for crate in ('utai-audio-engine', 'utai-audio-device'):
        module = root / 'crates' / crate / 'src' / 'rt' / 'mod.rs'
        if (root / 'crates' / crate).is_dir() and not module.is_file():
            report.add(module.relative_to(root), 1, 'RT_MISSING', 'required real-time root module missing')
    for path in paths:
        crate = path.relative_to(root / 'crates').parts[0]
        relative = path.relative_to(root / 'crates' / crate / 'src')
        # src/rt/mod.rs is module rt; src/rt/x.rs is rt::x; src/rt/a/mod.rs is rt::a.
        module = relative.parent.parts if path.name == 'mod.rs' else relative.with_suffix('').parts
        for line, code, detail in findings(read(path), module, crate.replace('-', '_')):
            report.add(path.relative_to(root), line, code, detail)
    print(f'realtime: checked {len(paths)} Rust files')
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
