"""Generate the UI's CSS variables from the design tokens, or check them (ADR-0016 item 2, ADR-0023 item 3).

The variables come from build_variables() of docs/design/tools/build_kit.py, the same code that writes the theme
variables of the design kit (docs/design/mockups/kit.css), so the tokens have one generator. The UI uses the
"bundled" font stacks, which start with the fonts the product bundles. The output starts with the generator header
that the colour-literal rule of the UI Stylelint configuration requires of a token source.
"""
import importlib.util
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, parser, read, run

OUTPUT = Path('ui/src/generated/tokens.css')
DESIGN_TOOLS = Path('docs/design/tools')


def load_build_kit(root):
    tools = root / DESIGN_TOOLS
    if not (tools / 'build_kit.py').is_file() or not (tools / 'tokenlib.py').is_file():
        raise CouldNotRun('docs/design/tools/build_kit.py or tokenlib.py is missing')
    # build_kit imports tokenlib from its own folder; drop modules of another tree loaded earlier in this process.
    for name in ('build_kit', 'tokenlib'):
        sys.modules.pop(name, None)
    sys.path.insert(0, str(tools))
    try:
        spec = importlib.util.spec_from_file_location('build_kit', tools / 'build_kit.py')
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
    except Exception as exc:  # the design tool raises anything from a bad token file
        raise CouldNotRun(f'cannot load the design token generator: {type(exc).__name__}: {exc}') from exc
    finally:
        sys.path.remove(str(tools))
    return module


def generate(root):
    kit = load_build_kit(root)
    try:
        tokens = kit.load_tokens()
        variables = kit.build_variables(tokens, 'bundled')
    except Exception as exc:
        raise CouldNotRun(f'cannot generate the token variables: {type(exc).__name__}: {exc}') from exc
    meta = tokens['meta']
    header = [
        '/* GENERATED FILE. Do not edit.',
        f'   Source: tokens.json (theme {meta["id"]} {meta["version"]})',
        '   Generator: tools/ci/gen_ui_tokens.py, with build_variables() of docs/design/tools/build_kit.py (fonts: bundled) */',
        '',
    ]
    return '\n'.join(header + variables).rstrip('\n') + '\n'


def main():
    ap = parser(__doc__)
    ap.add_argument('--check', action='store_true', help='fail when the checked-in file differs from the generator output')
    args = ap.parse_args()
    root = args.root.resolve()
    text = generate(root)
    report = Report('ui-tokens')
    target = root / OUTPUT
    if args.check:
        if not target.is_file():
            report.add(OUTPUT.as_posix(), 1, 'UI_TOKENS_MISSING', 'generated token variables are missing; run gen_ui_tokens.py')
        elif read(target) != text:
            report.add(OUTPUT.as_posix(), 1, 'UI_TOKENS_DRIFT', 'differs from the output of gen_ui_tokens.py; regenerate it')
        return report.finish()
    target.parent.mkdir(parents=True, exist_ok=True)
    with open(target, 'w', encoding='utf-8', newline='\n') as handle:
        handle.write(text)
    print(f'wrote {OUTPUT.as_posix()}: {text.count(chr(10))} lines')
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
