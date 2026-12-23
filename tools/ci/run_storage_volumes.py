"""Run the file tests of utai-storage on small virtual disks with NTFS, FAT32 and exFAT (docs/dev/storage.md)."""
import ctypes
import os
import re
import sys
import uuid
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from _common import CouldNotRun, Report, parser, run
from run_ipc_smoke import BUILD_LIMIT, TEST_LIMIT, prepare, step

MARKER = '.utai-storage-volumes-work'
MARKER_TEXT = 'Work folder of tools/ci/run_storage_volumes.py.\n'
FILE_SYSTEMS = ('ntfs', 'fat32', 'exfat')
DISK_LIMIT = 120
# The tests that the crate ignores without a volume of its own. The last one detaches the disk.
SPECIAL = ('tests::a_full_disk_refuses_an_append_and_a_cut_removes_what_was_written_of_it',
           'tests::a_full_disk_refuses_the_write_and_the_old_file_stays',
           'tests::a_drive_that_goes_away_is_unreadable_and_nothing_is_written')


def reason_not_to_run(work, listed):
    if os.name != 'nt':
        return 'virtual disks are made with diskpart, which only Windows has'
    if not ctypes.windll.shell32.IsUserAnAdmin():
        return 'making a virtual disk needs administrator rights'
    if not str(work).isascii():
        return 'diskpart reads its script in the code page of the machine; choose a work folder with an ASCII path'
    if free_letter(listed) is None:
        return 'no drive letter is free'
    return None


def free_letter(listed):
    """From the end, because a USB stick that is put in takes the first free one; the last ones are usual for shares."""
    return next((letter for letter in 'VUTSRQPONMLKJIHG' if letter + ':\\' not in listed), None)


def attach_script(image, file_system, letter):
    # 300 MB is above the smallest FAT32. On Windows Server a new disk can start offline or read-only.
    return '\n'.join([f'create vdisk file="{image}" maximum=300 type=expandable', f'select vdisk file="{image}"',
                      'attach vdisk', 'online disk noerr', 'attributes disk clear readonly noerr',
                      'create partition primary', f'format fs={file_system} quick', f'assign letter={letter}', ''])


def detach_script(image):
    """Also for a disk that the last test has detached already."""
    return '\n'.join([f'select vdisk file="{image}"', 'detach vdisk noerr', ''])


def passed(text):
    """The number of tests that passed; none when one failed or the output holds no result."""
    result = re.search(r'^test result: ok\. (\d+) passed; 0 failed;', text, re.MULTILINE)
    return int(result[1]) if result else 0


def check_volume(report, execute, tests, work, file_system, letter):
    image, attach, detach = (work / f'{file_system}.{uuid.uuid4().hex}{suffix}' for suffix in ('.vhdx', '.attach.txt', '.detach.txt'))
    attach.write_text(attach_script(image, file_system, letter), encoding='ascii')
    detach.write_text(detach_script(image), encoding='ascii')
    try:
        code, _ = execute(file_system + '-attach', ['diskpart', '/s', str(attach)], DISK_LIMIT, {})
        if code:
            report.error(f'no {file_system} volume could be made, diskpart exited {code}')
            return
        folder = Path(f'{letter}:\\{file_system}')
        folder.mkdir()
        environment = {'UTAI_STORAGE_VOLUME': str(folder), 'UTAI_STORAGE_DETACH': str(detach)}
        shown = ['--nocapture', '--test-threads=1']
        for name, arguments in [('all', shown), *((test, [test, '--exact', '--ignored', *shown]) for test in SPECIAL)]:
            code, text = execute(f'{file_system}-{name.split("::")[-1]}', [*tests, *arguments], TEST_LIMIT, environment)
            if code or not passed(text):
                report.add('crates/utai-storage/src/tests.rs', 1, 'STORAGE_VOLUME', f'{name} on {file_system}: exit {code}, no test or a failed one')
    finally:
        execute(file_system + '-detach', ['diskpart', '/s', str(detach)], DISK_LIMIT, {})
        try:
            image.unlink(missing_ok=True)
        except OSError as error:
            report.error(f'the {file_system} disk image stays in the work folder and may still be attached: {error.strerror}')


def main(run_step=step):
    arguments = parser(__doc__)
    arguments.add_argument('--work', required=True, type=Path)
    arguments.add_argument('--tests', type=Path, help='a built test program of utai-storage; without it cargo builds one')
    args = arguments.parse_args()
    root, work = args.root.resolve(), args.work.resolve()
    reason = reason_not_to_run(work, os.listdrives() if os.name == 'nt' else [])
    if reason:
        raise CouldNotRun(reason)
    prepare(root, work, marker=MARKER, marker_text=MARKER_TEXT)
    report = Report('storage-volumes')
    identifier = uuid.uuid4().hex
    roots = [(root, '<repository>'), (work, '<work>'), (Path.home(), '<home>'), (root.parent, '<workspace>')]

    def execute(name, command, limit, environment):
        output = work / f'step.{identifier}.{name}.log'
        code, expired = run_step(command, work if args.tests else root, output, dict(os.environ, **environment), limit, roots)
        if expired:
            report.error(f'{name} exceeded its deadline')
        return code, output.read_text(encoding='utf-8', errors='replace')

    if args.tests:
        tests = [str(args.tests.resolve())]
    else:
        tests = ['cargo', 'test', '--locked', '--offline', '-p', 'utai-storage', '--lib', '--']
        code, _ = execute('build', [*tests, '--list'], BUILD_LIMIT, {})
        if code:
            report.error('the tests could not be built')
            return report.finish()
    for file_system in FILE_SYSTEMS:
        check_volume(report, execute, tests, work, file_system, free_letter(os.listdrives()))
    return report.finish()


if __name__ == '__main__':
    raise SystemExit(run(main))
