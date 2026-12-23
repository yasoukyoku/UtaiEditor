"""Keep independent Cargo workspaces inside the repository's dependency policy."""
import fnmatch
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import Report, files, parser, run, toml, workspaces

PATH_PACKAGES = {'utai-harness', 'utai-audio-wav', 'utai-ipc', 'utai-protocol'}
REGISTRY_PACKAGES = {'serde_json', 'static_vcruntime', 'wasapi', 'windows', 'windows-sys'}
PACKAGE_FIELDS = ('version', 'edition', 'rust-version', 'publish')


def path_match(name, pattern):
    names = () if name == '.' else tuple(name.split('/'))
    parts = () if pattern == '.' else tuple(pattern.split('/'))
    def match(names, parts):
        if not parts:
            return not names
        if parts[0] == '**':
            return match(names, parts[1:]) or bool(names) and match(names[1:], parts)
        return bool(names) and fnmatch.fnmatchcase(names[0], parts[0]) and match(names[1:], parts[1:])
    return match(names, parts)


def dependencies(document, workspace):
    """All edge kinds, including target-specific and inherited dependencies."""
    tables = [document, *document.get('target', {}).values()]
    for table in tables:
        for kind in ('dependencies', 'build-dependencies', 'dev-dependencies'):
            for alias, value in table.get(kind, {}).items():
                value = {'version': value} if isinstance(value, str) else value
                if value.get('workspace'):
                    value = workspace.get('dependencies', {}).get(alias, {})
                    value = {'version': value} if isinstance(value, str) else value
                    yield alias, value, True
                else:
                    yield alias, value, False


def members(directory, document, manifests):
    workspace = document.get('workspace', {})
    patterns = workspace.get('members', [])
    excluded = workspace.get('exclude', [])
    result = set()
    for manifest in manifests:
        if not manifest.is_relative_to(directory):
            continue
        name = manifest.parent.relative_to(directory).as_posix()
        if any(path_match(name, pattern) for pattern in excluded):
            continue
        if any(path_match(name, pattern) for pattern in patterns):
            result.add(manifest)
    if 'package' in document:
        result.add(directory / 'Cargo.toml')
    # Cargo also enrolls path dependencies below the workspace unless excluded.
    pending = list(result)
    while pending:
        manifest = pending.pop()
        for _, dependency, inherited in dependencies(manifests[manifest], workspace):
            if 'path' not in dependency:
                continue
            base = directory if inherited else manifest.parent
            target = (base / dependency['path'] / 'Cargo.toml').resolve()
            if target not in manifests or target in result or not target.is_relative_to(directory):
                continue
            if 'workspace' in manifests[target] and target.parent != directory:
                continue
            name = target.parent.relative_to(directory).as_posix()
            if any(path_match(name, pattern) for pattern in excluded):
                continue
            result.add(target)
            pending.append(target)
    return result


def check(root):
    root = root.resolve()
    report = Report('workspaces')
    listed = {directory.resolve(): relative for relative, directory in workspaces(root)}
    manifests = {root / path: toml(root / path) for path in files(root)
                 if path.name == 'Cargo.toml' and not any(
                     path.parts[index:index + 2] == ('tests', 'fixtures') for index in range(len(path.parts) - 1))}
    found = {path.parent for path, document in manifests.items() if 'workspace' in document}
    for directory in sorted(found - listed.keys()):
        report.add(directory.relative_to(root) / 'Cargo.toml', 1, 'WORKSPACE_UNLISTED', 'workspace is not in the shared list')
    for directory in sorted(listed.keys() - found):
        report.add(listed[directory] / 'Cargo.toml', 1, 'WORKSPACE_MISSING', 'listed workspace is missing')
    if root not in found:
        return report
    baseline = manifests[root / 'Cargo.toml']['workspace']
    root_policy = toml(root / 'deny.toml') if (root / 'deny.toml').is_file() else {}
    root_lock = toml(root / 'Cargo.lock') if (root / 'Cargo.lock').is_file() else {}
    registry = {(p['name'], p['version'], p.get('source'), p.get('checksum')) for p in root_lock.get('package', [])
                if p.get('source', '').startswith(('registry+', 'sparse+', 'git+'))}
    # The root TOML toolchain is the pin itself; no nested override may shadow it.
    inspected = set()
    for directory in listed:
        for parent in [directory, *directory.parents]:
            if not parent.is_relative_to(root):
                break
            for name in ('rust-toolchain', 'rust-toolchain.toml', '.cargo/config', '.cargo/config.toml'):
                path = parent / name
                if path in inspected or path == root / 'rust-toolchain.toml':
                    continue
                inspected.add(path)
                if path.is_file():
                    report.add(path.relative_to(root), 1, 'WORKSPACE_TOOLCHAIN_OVERRIDE', 'workspace must inherit the root toolchain without Cargo overrides')
    owners = {}
    workspace_members = {}
    for directory in sorted(found, key=lambda path: len(path.parts)):
        workspace_members[directory] = members(directory, manifests[directory / 'Cargo.toml'], manifests)
        for manifest in workspace_members[directory]:
            owners[manifest] = directory
    for directory in sorted(found & listed.keys()):
        relative = listed[directory]
        for name, code in (('Cargo.lock', 'WORKSPACE_LOCK_MISSING'), ('deny.toml', 'WORKSPACE_DENY_MISSING')):
            if not (directory / name).is_file():
                report.add(relative / name, 1, code, 'listed workspace must have its own ' + name)
        if directory == root:
            continue
        workspace = manifests[directory / 'Cargo.toml']['workspace']
        if (root / 'deny.toml').is_file() and (directory / 'deny.toml').is_file():
            policy = toml(directory / 'deny.toml')
            for field in sorted((root_policy.keys() | policy.keys() | {'licenses', 'sources'}) - {'bans', 'advisories'}):
                if field == 'graph' and field not in policy:
                    continue
                if policy.get(field) != root_policy.get(field):
                    report.add(relative / 'deny.toml', 1, 'WORKSPACE_' + field.upper(), field + ' differs from the root policy')
        for field in PACKAGE_FIELDS:
            if workspace.get('package', {}).get(field) != baseline.get('package', {}).get(field):
                report.add(relative / 'Cargo.toml', 1, 'WORKSPACE_PACKAGE_' + field.upper().replace('-', '_'), field + ' differs from the root workspace')
        for manifest in sorted(workspace_members[directory]):
            document = manifests[manifest]
            package = document.get('package', {})
            for field in PACKAGE_FIELDS:
                value = package.get(field)
                if isinstance(value, dict) and value.get('workspace') is True:
                    value = workspace.get('package', {}).get(field)
                if value != baseline.get('package', {}).get(field):
                    # A workspace-level mismatch already explains an inherited mismatch.
                    if package.get(field) != {'workspace': True}:
                        report.add(manifest.relative_to(root), 1, 'WORKSPACE_PACKAGE_' + field.upper().replace('-', '_'), field + ' differs from the root workspace')
            for alias, dependency, _ in dependencies(document, workspace):
                name = dependency.get('package', alias)
                if 'registry' in dependency:
                    report.add(manifest.relative_to(root), 1, 'WORKSPACE_REGISTRY_OVERRIDE', 'direct dependency may not override its registry')
                if 'path' in dependency:
                    if name not in PATH_PACKAGES:
                        report.add(manifest.relative_to(root), 1, 'WORKSPACE_PATH_DEP', 'unapproved path dependency: ' + name)
                elif name not in REGISTRY_PACKAGES or 'git' in dependency:
                    report.add(manifest.relative_to(root), 1, 'WORKSPACE_REGISTRY_DEP', 'unapproved registry or Git dependency: ' + name)
        if (root / 'Cargo.lock').is_file() and (directory / 'Cargo.lock').is_file():
            for package in toml(directory / 'Cargo.lock').get('package', []):
                if package.get('source', '').startswith(('registry+', 'sparse+', 'git+')) and (
                        package['name'], package['version'], package.get('source'), package.get('checksum')) not in registry:
                    report.add(relative / 'Cargo.lock', 1, 'WORKSPACE_LOCK_PACKAGE', 'registry package differs from the root lock: ' + package['name'])
    # Follow all local edges, including optional, build, development and target edges.
    # Crossing a workspace boundary always enters a local manifest. Do not ask Cargo
    # to resolve an invalid cross-workspace member before diagnosing that boundary.
    pending = list(workspace_members[root])
    patches = {}
    for table in manifests[root / 'Cargo.toml'].get('patch', {}).values():
        for alias, dependency in table.items():
            if isinstance(dependency, dict) and 'path' in dependency:
                patches[dependency.get('package', alias)] = (root / dependency['path'] / 'Cargo.toml').resolve()
    lock_edges = {}
    for package in root_lock.get('package', []):
        lock_edges.setdefault(package['name'], set()).update(edge.split()[0] for edge in package.get('dependencies', []))

    def registry_paths(name):
        seen = set()
        queue = [name]
        while queue:
            dependency = queue.pop()
            if dependency in seen:
                continue
            seen.add(dependency)
            if dependency in patches:
                yield patches[dependency]
            queue.extend(lock_edges.get(dependency, set()))

    visited = set()
    while pending:
        manifest = pending.pop()
        if manifest in visited or manifest not in manifests:
            continue
        visited.add(manifest)
        owner = owners.get(manifest, root)
        if owner != root:
            report.add(manifest.relative_to(root), 1, 'WORKSPACE_ROOT_REACH', 'a root member reaches a package of another workspace')
            continue
        for alias, dependency, inherited in dependencies(manifests[manifest], baseline):
            if 'path' in dependency:
                base = root if inherited else manifest.parent
                pending.append((base / dependency['path'] / 'Cargo.toml').resolve())
            else:
                pending.extend(registry_paths(dependency.get('package', alias)))
    return report


if __name__ == '__main__':
    def main():
        return check(parser(__doc__).parse_args().root.resolve()).finish()
    raise SystemExit(run(main))
