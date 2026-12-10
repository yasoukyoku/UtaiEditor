"""Check or update copies of the workspace version (ADR-0018 items 9, 10)."""
import glob
import json
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, exempt_test, files, json_file, parser, run, toml


def version(root):
    try:
        return toml(root / 'Cargo.toml')['workspace']['package']['version']
    except KeyError as exc:
        raise CouldNotRun('workspace.package.version is missing') from exc


def member_manifests(root):
    workspace = toml(root / 'Cargo.toml')['workspace']
    excluded = set(workspace.get('exclude', []))
    result = []
    for pattern in workspace.get('members', []):
        for name in glob.glob(str(root / pattern)):
            path = Path(name) / 'Cargo.toml'
            if path.parent.relative_to(root).as_posix() not in excluded:
                result.append(path)
    if 'package' in toml(root / 'Cargo.toml'):
        result.append(root / 'Cargo.toml')
    return sorted(set(result))


def check(root, write=False):
    expected = version(root)
    report = Report('version')
    for path in member_manifests(root):
        own = toml(path).get('package', {}).get('version')
        if own != {'workspace': True}:
            report.add(path.relative_to(root), 1, 'VERSION_INHERIT', 'workspace member must use version.workspace = true')
    for path in files(root):
        if exempt_test(path):
            continue
        is_package = path.parts[0] in ('ui', 'shell') and path.name in ('package.json', 'package-lock.json')
        if not is_package and path.name != 'tauri.conf.json':
            continue
        document = json_file(root / path)
        targets = [(document, 'version')]
        if path.name == 'package-lock.json':
            targets.append((document.setdefault('packages', {}).setdefault('', {}), 'version'))
        changed = False
        for parent, key in targets:
            if parent.get(key) != expected:
                if write:
                    parent[key] = expected
                    changed = True
                else:
                    report.add(path, 1, 'VERSION_COPY', 'version differs from workspace.package.version')
        if changed:
            (root / path).write_text(json.dumps(document, indent=2, ensure_ascii=False) + '\n', encoding='utf-8', newline='\n')
    return report


def main():
    ap = parser(__doc__)
    ap.add_argument('--write', action='store_true')
    args = ap.parse_args()
    return check(args.root.resolve(), args.write).finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
