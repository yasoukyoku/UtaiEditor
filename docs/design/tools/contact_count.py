"""Count saturated contacts on screenshots with nothing left out (comfort target CT-09).

A second count beside comfort_lint.py. It shares no code with the lint except the
colour maths (tokenlib.py) and the PNG reader (pngtool.py), reads no page geometry
and knows no masks: every pixel of every screenshot is counted. It exists because
the lint once hid contacts behind the areas it left out; a count without any
exemption cannot do that.

Rule: a contact is a pixel with C*ab >= SAT that touches, over its eight
neighbours, a pixel with C*ab >= MID whose hue angle (CIELAB) is more than HUE
degrees away. The number printed for a screenshot is the number of such pixels.

What to expect: the lint leaves out the pixels of text glyphs and icons and the
meters (see its docstring). This count leaves out nothing, so a lit meter whose
zones stand on one another shows here, and so does coloured text on a coloured
ground. The lint reports the same total: its check "open-contact" plus the
"inside meters" figure in the detail of that check.

Usage:
  python contact_count.py                   all screenshots in shots/ and shots/states/
  python contact_count.py --detail          also list every contact: pixel, colour, neighbour, colour
  python contact_count.py <file.png> [...]  the given screenshots
Exit status 0: this tool measures; comfort_lint.py judges.
"""
import math
import sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import pngtool  # noqa: E402
import tokenlib as tl  # noqa: E402

ROOT = HERE.parent
SAT, MID, HUE = 40.0, 30.0, 40.0


def contacts(path):
    """[(x, y, colour, neighbour x, neighbour y, neighbour colour)] for one screenshot."""
    w, h, bpp, rows = pngtool.decode(str(path))
    index, pal, P = {}, [], []
    for row in rows:
        px = list(zip(row[0::bpp], row[1::bpp], row[2::bpp]))
        for rgb in set(px):
            if rgb not in index:
                index[rgb] = len(pal)
                pal.append(rgb)
        P.extend(map(index.__getitem__, px))
    chroma, hue = [], []
    for rgb in pal:
        _, a, b = tl.lab(tl.hex_of(rgb))
        chroma.append(math.hypot(a, b))
        hue.append(math.degrees(math.atan2(b, a)) % 360)
    sat = set(i for i, c in enumerate(chroma) if c >= SAT)
    mid = set(i for i, c in enumerate(chroma) if c >= MID)
    found = []
    for k, i in enumerate(P):
        if i not in sat:
            continue
        y, x = divmod(k, w)
        hit = None
        for yy in range(max(0, y - 1), min(h, y + 2)):
            for xx in range(max(0, x - 1), min(w, x + 2)):
                j = P[yy * w + xx]
                if j in mid and (xx, yy) != (x, y):
                    d = abs(hue[i] - hue[j]) % 360
                    if min(d, 360 - d) > HUE:
                        hit = (x, y, tl.hex_of(pal[i]), xx, yy, tl.hex_of(pal[j]))
                        break
            if hit:
                break
        if hit:
            found.append(hit)
    return found


def main(argv):
    detail = "--detail" in argv
    files = [Path(a) for a in argv if not a.startswith("--")]
    if not files:
        files = sorted((ROOT / "shots").glob("*.png")) + sorted((ROOT / "shots" / "states").glob("*.png"))
    total = clean = 0
    for path in files:
        found = contacts(path)
        total += len(found)
        clean += not found
        print("%-52s %d" % (path.name, len(found)))
        if detail:
            for item in found:
                print("    (%d, %d) %s touches (%d, %d) %s" % item)
    print("screenshots: %d, without a contact: %d, contact pixels in all: %d" % (len(files), clean, total))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
