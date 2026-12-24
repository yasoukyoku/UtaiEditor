"""Check audio and ML-runtime boundaries, guardian dependencies and licence direction, that no workspace member reaches
the test harness through normal or build dependencies (GRAPH_HARNESS), and that no member has a feature of DIAGNOSTICS
enabled without feature options (GRAPH_DEFAULT_DIAGNOSTICS)."""
import re
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import Report, command, entries, metadata, parser, run

BANNED = {'cpal', 'wasapi', 'coreaudio-rs', 'symphonia', 'creek', 'asio-sys', 'rodio', 'kira',
          'utai-audio-device', 'utai-audio-decode'}
ML_BANNED = {'utai-ort-sys', 'ort', 'ort-sys', 'onnxruntime', 'onnxruntime-sys'}
DIAGNOSTICS = {'diag', 'leak-samples', 'unmuted-control'}


def tree_names(text):
    return {match.group(1) for line in text.splitlines()
            if (match := re.match(r'^([\w-]+) v\S+', line))}


def copyleft(license_expression):
    return bool(re.search(r'(?:A|L)?GPL', license_expression or '', re.IGNORECASE))


def reachable(nodes, package_id):
    pending, visited = [package_id], {package_id}
    while pending:
        for dependency in nodes.get(pending.pop(), {}).get('deps', []):
            if dependency['pkg'] not in visited and any(
                    kind.get('kind') in (None, 'normal', 'build') for kind in dependency.get('dep_kinds', [])):
                visited.add(dependency['pkg'])
                pending.append(dependency['pkg'])
    return visited - {package_id}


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
        manifest = Path(source['manifest_path']).relative_to(root)
        reached = [packages[target] for target in sorted(reachable(nodes, package_id))]
        # Product binaries are copyleft too, so this rule has no licence exemption.
        if any(package['name'] == 'utai-harness' for package in reached):
            report.add(manifest, 1, 'GRAPH_HARNESS',
                       f'{source["name"]} reaches the test-only harness through normal or build dependencies')
        # Metadata without feature options unifies the features that every member's normal, build and development
        # dependencies enable, so this refuses a diagnostic feature enabled by default or through any of them.
        enabled = set(nodes.get(package_id, {}).get('features', [])) & DIAGNOSTICS
        if enabled:
            report.add(manifest, 1, 'GRAPH_DEFAULT_DIAGNOSTICS',
                       f'{source["name"]} has diagnostic features enabled by default or through a dependency: ' + ', '.join(sorted(enabled)))
        if copyleft(source.get('license')):
            continue
        for package in reached:
            if not package.get('license') or copyleft(package['license']):
                report.add(manifest, 1, 'GRAPH_LICENSE', f'{source["name"]} reaches a copyleft or unlicensed crate: {package["name"]}')
    return report


if __name__ == '__main__':
    def main():
        return check(parser(__doc__).parse_args().root.resolve()).finish()
    raise SystemExit(run(main))
