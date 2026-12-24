# SPDX-License-Identifier: GPL-3.0-or-later
"""Assemble shell B as electron_package.py does, but with windows that are not muted (docs/dev/drill-kit.md).

Only the control of the drill kit that plays a tone needs it, and somebody can hear it, so the title of its windows says
what it is. The source of shell B has no switch for this: the script changes a copy of the bundled scripts in WORK, and
stops if it does not find exactly the places that it knows. The program goes to WORK/electron, for app_root.py
--unmuted-control. A packed program cannot be changed, because it holds the hash of its scripts.
"""
import shutil
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
from app_root import UNMUTED
from electron_checks import parser
from electron_package import assemble

# Texts of main.cjs, and what takes their place.
CHANGES = {'setAudioMuted(true)': 'setAudioMuted(false)', 'title: "UtaiEditor"': f'title: "{UNMUTED}"'}


def unmuted(script):
    for old, new in CHANGES.items():
        if (found := script.count(old)) != 1:
            raise SystemExit(f'electron unmuted: main.cjs holds {old} {found} times and not once')
        script = script.replace(old, new)
    return script


def main():
    args = parser(__doc__).parse_args()
    script = unmuted((args.build / 'main.cjs').read_text(encoding='utf-8'))
    work = args.work.resolve()
    work.mkdir(parents=True)
    build = work / 'build'
    shutil.copytree(args.build, build)
    (build / 'main.cjs').write_text(script, encoding='utf-8', newline='\n')
    assemble(args.electron.resolve(), args.package.resolve(), build, work / 'electron', args.module.resolve())
    return 0


if __name__ == '__main__':
    sys.exit(main())
