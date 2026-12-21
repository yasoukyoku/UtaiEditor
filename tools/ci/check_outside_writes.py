"""Fail when a command writes outside the app root and the data root (ADR-0014 items 5, 18a, 19 and 19a; docs/dev/ci.md).

Usage: check_outside_writes.py --inside APP_ROOT [--inside DATA_ROOT] -- COMMAND ...

It looks before and after the command at the user's profile, ProgramData, the temp folders and the keys of
HKEY_CURRENT_USER, and, without their subfolders, at the folders that hold the --inside folders and at the root of the system
drive. It compares sizes and times, so it needs no rights, and the time of a folder shows even a file that came and went.
It cannot tell who wrote: what moves in a quiet time before the command counts as noise and is not judged. At the end it
writes two files and a key itself and removes them again. If it does not see all three, or if it could read something in one
look but not in the next, the run proves nothing (exit 2).
"""
import fnmatch
import os
import re
import subprocess
import sys
import time
import uuid
import winreg
from pathlib import Path
from typing import NamedTuple
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, entries, parser, run

ALLOW = 'tools/ci/allow/outside-writes.txt'
KEYS = winreg.HKEY_CURRENT_USER
KEYS_NAME = 'HKCU'
LONG = '\\\\?\\'
# Longer than a step of the clock that gives files their times, 16 ms at most.
TICK = 0.05
# How often a look tries to read something, and the pause between two tries.
TRIES = 3
PAUSE = 0.2


class Places(NamedTuple):
    names: dict  # Folder, or the root of the keys, to its name in the output.
    profile: str
    temp: str
    deep: set
    flat: list  # Looked at without their subfolders.
    inside: set


class Look(NamedTuple):
    seen: dict  # Path to its kind, with size and last write time.
    closed: set  # What could not be read at any try.
    links: set  # Junctions and symbolic links in the deep places. They are not followed.


def folder(path):
    """The path without links and short names, in the form that may be longer than 260 characters."""
    try:
        real = str(Path(path).resolve(strict=True))
    except OSError as error:
        raise CouldNotRun(f'a folder to look at cannot be opened: OS {error.winerror}') from error
    if real.startswith(LONG):
        return real
    return LONG + 'UNC' + real[1:] if real.startswith('\\\\') else LONG + real


def variable(name, end=''):
    if not os.environ.get(name):
        raise CouldNotRun(f'%{name}% is not set')
    return folder(os.environ[name] + end)


def under(path, folders):
    """Whether the path is one of the folders or lies below one."""
    while path not in folders:
        parent = os.path.dirname(path)
        if parent == path or not parent:
            return False
        path = parent
    return True


def without_user(text, profile):
    for user in {os.environ.get('USERNAME'), os.path.basename(profile)} - {None, ''}:
        text = re.sub(re.escape(user), '%USERNAME%', text, flags=re.IGNORECASE)
    return text


def places(inside):
    inside = [folder(path) for path in inside]
    profile, temp = variable('USERPROFILE'), variable('TEMP')
    deep = {variable('TMP'): '%TMP%', variable('PROGRAMDATA'): '%PROGRAMDATA%', profile: '%USERPROFILE%', temp: '%TEMP%'}
    flat = {os.path.dirname(path): f'<beside {without_user(os.path.basename(path), profile)}>' for path in inside}
    flat[variable('SystemDrive', '\\')] = '%SystemDrive%'
    # A temp folder is usually in the profile already.
    tops = {path for path in deep if not under(path, inside) and not under(os.path.dirname(path), deep)}
    return Places({KEYS_NAME: KEYS_NAME, **flat, **deep}, profile, temp, tops, list(flat), set(inside))


def shown(place, path, user=False):
    """The path for the output, with the place by its name and, unless asked for, without the name of the user."""
    known = max((top for top in place.names if under(path, {top})), key=len, default='')
    name, rest = place.names.get(known, ''), path[len(known):].replace('\\', '/')
    if known and rest and not rest.startswith('/'):  # The root of a drive ends with its separator.
        rest = '/' + rest
    return name + (rest if user else without_user(rest, place.profile))


def look(place):
    """Everything in the places. It tries again when something cannot be read, since programs may hold it for a moment."""
    seen, links = {}, set()

    def listed(path):
        # Asked of the folder itself, because the entry in its parent may be older. A folder that cannot be listed has it too.
        seen[path] = ('folder', os.stat(path).st_mtime_ns)
        with os.scandir(path) as found:
            return list(found)

    def file(entry):
        facts = entry.stat(follow_symlinks=False)
        return 'file', facts.st_size, facts.st_mtime_ns

    def flat(path):
        for entry in listed(path):
            # What is also in a deep place is known better from there.
            seen.setdefault(entry.path, ('folder',) if entry.is_dir(follow_symlinks=False) else file(entry))
        return []

    def deep(path):
        below = []
        for entry in listed(path):
            if entry.path in place.inside:
                continue
            link = entry.is_junction() or entry.is_symlink()
            if entry.is_dir(follow_symlinks=False) and not link:
                below.append((deep, entry.path))
            else:
                seen[entry.path] = file(entry)
                if link:
                    links.add(entry.path)
        return below

    def keys(path):
        with winreg.OpenKey(KEYS, path[len(KEYS_NAME) + 1:]) as key:
            facts = winreg.QueryInfoKey(key)
            # A key that goes meanwhile makes the last of these fail, and one that comes changes the facts.
            names = [winreg.EnumKey(key, index) for index in range(facts[0])]
            if winreg.QueryInfoKey(key) != facts:
                raise OSError('the key changed, so a name may be missing')
        seen[path] = ('key', facts[2])
        return [(keys, f'{path}\\{name}') for name in names]

    rest = [(deep, path) for path in place.deep] + [(flat, path) for path in place.flat] + [(keys, KEYS_NAME)]
    for tries in range(1, TRIES + 1):
        failed = []
        while rest:
            kind, path = rest.pop()
            try:
                rest += kind(path)
            except FileNotFoundError:  # Gone since its parent was listed.
                seen.pop(path, None)
            except OSError:
                failed.append((kind, path))
        if not failed or tries == TRIES:
            return Look(seen, {path for _, path in failed}, links)
        rest = failed
        time.sleep(PAUSE)


def differences(before, after):
    """Path to what happened and the kind of what it happened to."""
    found = {path: ('gone', was[0]) for path, was in before.items() if path not in after}
    for path, now in after.items():
        was = before.get(path)
        if was != now:
            found[path] = ('new' if was is None else 'changed', now[0])
    return found


def half_seen(one, two):
    """What one of two looks could read and the other could not. Nothing below it can be compared."""
    return {path for blind, other in ((one, two), (two, one)) for path in blind.closed - other.closed if path in other.seen}


def control(report, place, before, judged):
    """Writes in the places and looks. Reports what it does not see, and what it cannot remove again."""
    mark = f'utai-outside-writes-{uuid.uuid4().hex}'
    passing, left, key = os.path.join(place.temp, mark), os.path.join(place.profile, mark), f'{KEYS_NAME}\\Software\\{mark}'
    wanted = {left: 'a file that stayed', key: 'a key in the registry'}

    def removed(path):
        """Tries for a second, since a scanner may hold what is new."""
        until = time.monotonic() + 1
        while True:
            try:
                if path == key:
                    winreg.DeleteKey(KEYS, f'Software\\{mark}')
                else:
                    os.remove(path)
                return True
            except FileNotFoundError:
                return True
            except OSError:
                if time.monotonic() > until:
                    return False
            time.sleep(TICK)

    time.sleep(TICK)  # Or a write of the command just now would have the same time.
    try:
        for path in (passing, left):
            open(path, 'x').close()
        if removed(passing):
            wanted[place.temp] = 'a file that came and went in the temp folder'
        else:
            report.error('the file of the control did not go away in the temp folder, so that was not checked')
        winreg.CreateKey(KEYS, f'Software\\{mark}').Close()
        found = differences(before, look(place).seen)
        for path, what in wanted.items():
            if path not in found or not judged(path):
                report.error(f'the control was not seen: {what}')
    except OSError as error:
        report.error(f'the control could not write: OS {error.winerror}')
    finally:
        for path in (passing, left, key):
            if not removed(path):
                report.error(f'the control could not remove what it wrote; remove it by hand: {shown(place, path)}')


def check(report, place, allowed, command, quiet, limit):
    def accepted(path):
        # A name of a user can be a part of a usual name, so the list is asked with both.
        names = shown(place, path), shown(place, path, user=True)
        return any(fnmatch.fnmatch(name, pattern) for name in names for pattern in allowed)

    started = time.monotonic()
    first = look(place)
    print(f'looked at {len(first.seen)} files, folders and keys in {time.monotonic() - started:.1f} s; now {quiet:g} s of quiet', flush=True)
    time.sleep(quiet)
    before = look(place)
    noise, half, closed = differences(first.seen, before.seen), half_seen(first, before), first.closed | before.closed
    del first  # A look at a whole profile is large.
    for path in sorted(noise):
        if not under(path, half):
            print(f'noise, not judged: {shown(place, path)} ({noise[path][0]})')
    sys.stdout.flush()
    try:
        code = subprocess.run(command, stdin=subprocess.DEVNULL, timeout=limit).returncode
        if code:
            report.error(f'the command exited {code}, so it may not have done all its work')
    except subprocess.TimeoutExpired:
        report.error(f'the command did not end within {limit:g} s')
    except OSError as error:
        raise CouldNotRun(f'the command cannot be started: OS {error.winerror}') from error
    after = look(place)
    found = differences(before.seen, after.seen)
    half |= half_seen(before, after)
    closed |= after.closed
    del before

    for path in sorted(closed - half):
        print(f'cannot be read, not judged: {shown(place, path)}')
    for path in sorted(half):
        report.error(f'one look could read this and another could not, so it was not judged: {shown(place, path)}')
    for path in sorted(after.links):
        try:
            followed = under(folder(path), place.deep | place.inside)
        except CouldNotRun:
            followed = False
        if not followed:
            print(f'a link leads to a place that is not looked at: {shown(place, path)}')

    # The time of a folder says nothing more when something in it is new or gone itself.
    explained = {os.path.dirname(path) for path, (what, _) in found.items() if what != 'changed'}
    reported = set()
    for path, (what, kind) in sorted(found.items()):
        if path in noise or under(path, half) or (what == 'changed' and path in explained):
            continue
        if accepted(path):
            print(f'allowed: {shown(place, path)} ({what})')
            continue
        report.add(shown(place, path), 0, 'OUTSIDE_WRITE', f'{what} {kind}')
        reported.add(os.path.dirname(path))
    if place.temp in noise or place.temp in explained - reported:
        report.error('the temp folder moved with something that is not judged, so nothing else that came and went there can be seen')
    control(report, place, after.seen, lambda path: path not in noise and not under(path, half) and not accepted(path))


def main():
    ap = parser(__doc__)
    ap.add_argument('--inside', type=Path, action='append', required=True, help='a folder that the command may write to: the app root, the data root')
    ap.add_argument('--quiet', type=float, default=15, metavar='SECONDS', help='how long to watch what moves by itself (default: %(default)s)')
    ap.add_argument('--limit', type=float, default=1800, metavar='SECONDS', help='the time that the command may take (default: %(default)s)')
    ap.add_argument('command', nargs='+')
    args = ap.parse_args()
    report, allowed = Report('outside-writes'), []
    for number, fields in entries(args.root / ALLOW):
        if len(fields) == 2 and all(field.strip() for field in fields):
            allowed.append(fields[0])
        else:
            report.add(ALLOW, number, 'OUTSIDE_ALLOW_FORMAT', 'expected a pattern and a reason')
    check(report, places(args.inside), allowed, args.command, args.quiet, args.limit)
    return report.finish()


if __name__ == '__main__':
    sys.stdout.reconfigure(errors='backslashreplace')
    raise SystemExit(run(main))
