"""Check audio and ML-runtime boundaries, guardian dependencies and licence direction."""
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import Report, command, entries, metadata, parser, run

BANNED = {'cpal', 'wasapi', 'coreaudio-rs', 'symphonia', 'creek', 'asio-sys', 'rodio', 'kira',
          'utai-audio-device', 'utai-audio-decode'}
ML_BANNED = {'utai-ort-sys', 'ort', 'ort-sys', 'onnxruntime', 'onnxruntime-sys'}


def tree_names(text):
    return {match.group(1) for line in text.splitlines()
            if (match := re.match(r'^([\w-]+) v\S+', line))}


def copyleft(license_expression):
    return bool(re.search(r'(?:A|L)?GPL', license_expression or '', re.IGNORECASE))


def check(root):
    report = Report('crate-graph')
    data = metadata(root)
    packages = {p['id']: p for p in data['packages']}
    workspace = set(data['workspace_members'])
    binary_names = {'utai-core', 'utai-guardian'}
    for package in packages.values():
        try:
            under_shell = Path(package['manifest_path']).resolve().relative_to(root).parts[0] == 'shell'
        except ValueError:
            under_shell = False
        if under_shell:
            binary_names.add(package['name'])
    existing_names = {p['name'] for p in packages.values()}
    allowed = {fields[0] for _, fields in entries(root / 'tools/ci/allow/guardian-deps.txt', optional=True)}
    for binary in sorted(binary_names & existing_names):
        result = command(['cargo', 'tree', '--locked', '--offline', '-e', 'normal', '--prefix', 'none',
                          '--target', 'all', '-p', binary], root)
        names = tree_names(result.stdout) - {binary}
        for name in sorted(names):
            if name in BANNED or name.startswith('symphonia-'):
                report.add('Cargo.toml', 1, 'GRAPH_AUDIO', f'{binary} reaches forbidden audio crate {name}')
            if name in ML_BANNED:
                report.add('Cargo.toml', 1, 'GRAPH_ML', f'{binary} reaches forbidden ML runtime crate {name}')
            if binary == 'utai-guardian' and name not in allowed:
                report.add('tools/ci/allow/guardian-deps.txt', 1, 'GRAPH_GUARDIAN', f'unapproved guardian dependency: {name}')
    result = command(['cargo', 'tree', '--locked', '--offline', '--target', 'x86_64-pc-windows-msvc',
                      '-i', 'cpal', '-e', 'normal', '--prefix', 'none'], root, ok=(0, 101))
    if result.returncode:
        if not re.search(r'package ID specification .?cpal.? did not match any packages', result.stderr):
            report.error('Windows cpal tree could not run: ' + result.stderr.strip())
    elif tree_names(result.stdout) - {'cpal'}:
        report.add('Cargo.toml', 1, 'GRAPH_WINDOWS_CPAL', 'Windows normal dependency graph contains a cpal dependent')
    nodes = {node['id']: node for node in data.get('resolve', {}).get('nodes', [])}
    for package_id in sorted(workspace):
        source = packages[package_id]
        if copyleft(source.get('license')):
            continue
        pending, visited = [package_id], {package_id}
        while pending:
            for dependency in nodes.get(pending.pop(), {}).get('deps', []):
                if not any(kind.get('kind') in (None, 'normal', 'build') for kind in dependency.get('dep_kinds', [])):
                    continue
                target = dependency['pkg']
                if target in visited:
                    continue
                visited.add(target)
                pending.append(target)
                reached = packages[target]
                if not reached.get('license') or copyleft(reached['license']):
                    report.add(Path(source['manifest_path']).relative_to(root), 1, 'GRAPH_LICENSE',
                               f'{source["name"]} reaches a copyleft or unlicensed crate: {reached["name"]}')
    return report


if __name__ == '__main__':
    def main():
        return check(parser(__doc__).parse_args().root.resolve()).finish()
    raise SystemExit(run(main))
