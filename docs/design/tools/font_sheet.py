"""Render the candidate sheet of the display face and cut its PNG crops.

Input:  fonts/candidates/sheet.html     the sheet: the transport readout and the readout display of the master
                                        strip, drawn with the kit of the design for each candidate face, and once
                                        more for the chosen face as the design draws it ("as built")
        fonts/candidates/candidates.json  the candidates: release, licence, files with size and SHA-256
        fonts/candidates/<family>/       the font files and the licence text of each family
Output: fonts/candidates/sheet.png              the whole sheet at 100%
        fonts/candidates/<id>.png               one block of the sheet at 100%
        fonts/candidates/<id>-transport-x3.png  its transport readout, enlarged three times (pixels repeated)
        fonts/candidates/<id>-mixer-x3.png      its mixer readouts, enlarged three times

The page is rendered with headless Microsoft Edge with the arguments of shoot.py (grayscale antialiasing, no
network), inside a session of shoot.py: the browser profile and the temporary folder are removed when it ends. The page reports where each block lies and whether its face was loaded from its file (the stand-in the
mockups used before is an installed font and is shown for comparison only); a face that was not loaded, a font file that is missing or differs from candidates.json, or a missing licence text is an error.
The facts printed for each file (figures of equal width, missing characters, widths) are read from the font file
by fontinfo.py.

Usage: python font_sheet.py            check the files, render, cut the crops
       python font_sheet.py --check    check the files only
"""
import hashlib
import html
import json
import re
import sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, str(Path(__file__).resolve().parent))
import fontinfo  # noqa: E402
import pngtool  # noqa: E402
import shoot  # noqa: E402

ROOT = shoot.ROOT
SHEET = ROOT / "fonts" / "candidates"
PAGE = SHEET / "sheet.html"
OUT_RE = re.compile(r'<pre id="sheet-out"[^>]*>(.*?)</pre>', re.S)
WIDTH, HEIGHT = 1600, 1900
# what a readout shows: figures, the signs of a position, a time, a meter and a level, and the units
NEEDED = "0123456789:./+\u2212%\u221e BPMdFSTLUG"


def check_files():
    """Compare the font files with candidates.json and print what each file holds. Returns the number of problems."""
    with open(SHEET / "candidates.json", "r", encoding="utf-8") as fh:
        data = json.load(fh)
    bad = 0
    for cand in data["candidates"]:
        folder = SHEET / cand["folder"]
        licence = folder / cand["licenceFile"]
        print("%s %s, %s" % (cand["family"], cand["version"], cand["licence"]))
        if not licence.exists():
            print("  FAIL licence text missing: %s" % cand["licenceFile"])
            bad += 1
        for item in cand["files"]:
            path = folder / item["file"]
            if not path.exists():
                print("  FAIL missing: %s" % item["file"])
                bad += 1
                continue
            font = fontinfo.Font(path)
            same = font.size == item["bytes"] and font.sha256 == item["sha256"]
            digits = set(font.advance(c) for c in "0123456789")
            tabular = "figures of equal width" if len(digits) == 1 and None not in digits else (
                "figures of equal width with tnum" if "tnum" in font.features else "figures NOT of equal width")
            missing = font.missing(NEEDED)
            print("  %s %-34s %6d bytes  weight %s  %s; missing: %s; '11:2:240' at 26 px %.0f px" % (
                "ok  " if same else "FAIL", item["file"], font.size, font.weight, tabular,
                " ".join("U+%04X" % ord(c) for c in missing) or "none", font.width("11:2:240", 26)))
            if not same:
                print("       the file differs from candidates.json (size or SHA-256)")
                bad += 1
            ofl = "SIL Open Font License" in (font.names.get("licence") or "")
            if not ofl:
                print("       the name table carries no SIL Open Font License statement")
                bad += 1
    return bad


def render():
    """Render the sheet and cut the crops. Called inside a session of shoot.py."""
    url = "file:///" + PAGE.as_posix()
    sheet = SHEET / "sheet.png"
    if sheet.exists():
        sheet.unlink()
    args = shoot.base_args(WIDTH, HEIGHT)
    shoot.run_edge(args + ["--screenshot=" + sheet.as_posix(), url], timeout=90)
    if not sheet.exists():
        print("FAIL no screenshot of the sheet")
        return 1
    _, dom = shoot.run_edge(args + ["--dump-dom", url], timeout=90)
    m = OUT_RE.search(dom.decode("utf-8", errors="replace"))
    if not m:
        print("FAIL the sheet reported nothing")
        return 1
    data = json.loads(html.unescape(m.group(1)))
    bad = 0
    if data["height"] > HEIGHT:
        print("FAIL the sheet is %d px high, the window %d" % (data["height"], HEIGHT))
        bad += 1
    else:
        # the window is higher than the sheet: keep the sheet alone
        pngtool.crop(str(sheet), str(sheet), 0, 0, WIDTH, data["height"])
    for block in data["blocks"]:
        x, y, w, h = block["r"]
        how = ("loaded from its font file" if block["loaded"] else "NOT loaded from its font file") if block["fromFile"] else "an installed font, not a file of this folder"
        print("%s %-24s %-9s %s; position %s px wide, transport display %s px" % (
            "ok  " if block["loaded"] else "FAIL", block["id"], block["role"], how, block["positionWidth"], block["readoutWidth"]))
        bad += 0 if block["loaded"] else 1
        pngtool.crop(str(sheet), str(SHEET / (block["id"] + ".png")), x, y, w, h)
        for part in ("transport", "mixer"):
            px, py, pw, ph = block[part]
            pngtool.crop(str(sheet), str(SHEET / ("%s-%s-x3.png" % (block["id"], part))), px, py, pw, ph, 3)
    return bad


def main(argv):
    bad = check_files()
    if "--check" not in argv:
        bad += shoot.run_in_session(render)
    print("problems: %d" % bad)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
