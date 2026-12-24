"""Check that the test fixture of the shell gates stays out of the product (docs/dev/ui-audio-lint.md; ADR-0015 item 11).

The page in FIXTURE does on purpose what the UI must not do: it makes a sound, and it commits a lyric on any Enter. Its
page and its script hold MARKER, which the build keeps. Without an option this checks the tracked files: only the
folders in MAY_NAME name the fixture, by its marker or by its folder, and the folders of the product (PRODUCT) do not
even name the drill kit, because a path can be put together from its parts. The fixture stays one page, because the
exception to the lint is for one. A path that names neither, such as a pattern, is not found here but by --tree.

--tree DIR checks a built UI or an app root instead: no file there holds the marker, as UTF-8 or as UTF-16, and no file
or folder has the name of the fixture. A shell that does not mute its windows, for which the fixture is made too, tells
by the title of its windows, UNMUTED. Every file is read, the programs too, but a compressed one is not unpacked, so DIR
is checked before it is packed. --control DIR is the control of --tree: DIR is the build of the fixture itself, and
the marker must be found in its page and in a script of it.
"""
import mmap
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, files, parser, run

FIXTURE = 'tools/drill-kit/pages/gates/'
PAGE = FIXTURE + 'index.html'
# Every page of the drill kit is of the fixture, so one in a sibling folder counts as a second page.
PAGES = 'tools/drill-kit/pages/'
PRODUCT = ('ui/', 'shell/', 'crates/')
# Its documents, its checks and the drill kit itself.
MAY_NAME = ('docs/', 'tools/ci/', 'tools/drill-kit/')
MARKER = 'utai-test-fixture'
UNMUTED = 'UtaiEditor (unmuted control)'
NAMED = re.compile(re.escape(MARKER).encode() + rb'|drill-kit[\\/]+pages', re.IGNORECASE)
# A comment of the product may point to the document drill-kit.md.
KIT_NAMED = re.compile(re.escape(MARKER).encode() + rb'|drill-kit(?!\.md)', re.IGNORECASE)
# What a copy of the fixture's folder, of its script or of the folder of its build is called. The files that a build
# writes are called index, so among those only the marker tells.
SHIPPED_NAME = re.compile(r'gates(?:[-.].*)?', re.IGNORECASE)


def holds(path, text):
    if path.stat().st_size == 0:
        return False  # an empty file cannot be mapped
    with path.open('rb') as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as content:
        return any(content.find(text.encode(encoding)) >= 0 for encoding in ('utf-8', 'utf-16-le'))


def check(root):
    report = Report('test-fixture')
    pages, checked = [], 0
    for path in files(root):
        name = path.as_posix()
        if name.startswith(PAGES) and path.suffix.lower() in ('.html', '.htm'):
            pages.append(name)
        if not name.startswith(MAY_NAME):
            checked += 1
            pattern = KIT_NAMED if name.startswith(PRODUCT) else NAMED
            found = pattern.search((root / path).read_bytes())
            if found:
                report.add(name, 1, 'FIXTURE_NAMED', f'may not name the test fixture or its folder: {found[0].decode()}')
    if PAGE not in pages:
        report.error(f'{PAGE} is not there; this check looks for the wrong fixture')
    for name in pages:
        if name != PAGE:
            report.add(name, 1, 'FIXTURE_PAGE', 'a second page of the drill kit; the exception is for one')
    print(f'test-fixture: checked {checked} files that may not name it')
    return report


def check_tree(tree, control=False):
    report = Report('test-fixture')
    paths = [path for path in sorted(tree.rglob('*')) if path.is_file()]
    if not paths:
        report.error(f'no file in {tree.name}')
    marked = [path.relative_to(tree) for path in paths if holds(path, MARKER)]
    if control:
        for kind, suffix in (('page', '.html'), ('script', '.js')):
            if not any(path.suffix == suffix for path in marked):
                report.add(tree.name, 1, 'FIXTURE_CONTROL', f'the marker was found in no {kind} of the fixture itself')
        print(f'test-fixture: found the marker in {len(marked)} files of the fixture')
        return report
    for path in marked:
        report.add(path, 1, 'FIXTURE_SHIPPED', 'holds the marker of the test fixture')
    for path in paths:
        if holds(path, UNMUTED):
            report.add(path.relative_to(tree), 1, 'FIXTURE_UNMUTED', 'is of a shell that does not mute its windows')
    for path in (path.relative_to(tree) for path in paths):
        if any(SHIPPED_NAME.fullmatch(part) for part in path.parts):
            report.add(path, 1, 'FIXTURE_SHIPPED', 'has the name of the test fixture')
    print(f'test-fixture: checked {len(paths)} files of the output')
    return report


def main():
    ap = parser(__doc__)
    output = ap.add_mutually_exclusive_group()
    output.add_argument('--tree', type=Path, help='check this built UI or app root instead')
    output.add_argument('--control', type=Path, help='find the marker in this build of the fixture itself')
    args = ap.parse_args()
    folder = args.tree or args.control
    if folder is None:
        return check(args.root.resolve()).finish()
    if not folder.is_dir():
        raise CouldNotRun('the folder does not exist')
    return check_tree(folder.resolve(), control=args.control is not None).finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
