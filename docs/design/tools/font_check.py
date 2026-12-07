"""Check the font files of the display face and what the pages draw with them.

The display face (tokens.json, font.family.display) is the one face the mockups load from font files. This check
reads those files with fontinfo.py and holds them to what the design asks of a readout face:

  files     every file the tokens name is in fonts/, with the size and the SHA-256 the tokens give, and is a font of
            the family and weight class the tokens say
  licence   the licence text the tokens name lies beside the files, is the SIL Open Font License 1.1 and carries the
            copyright line of the font; the name table of each file names the same licence
  figures   the ten figures have one advance width without any feature switched on; plus and minus (U+2212) are as
            wide as a figure; colon and point are present
  glyphs    every character a reading is set in is in every file: the figures and the signs of a position, a time,
            a meter, a level and a share (colon, point, slash, plus, the minus sign U+2212, the percent sign, the
            space and the no-break space). Units are not among them: they stand apart from a reading in the
            interface face (font.rules.displayNeverFor). Nor is the infinity sign: a silent level takes the icon
            of the set (font.family.display.infinity)
  kit       mockups/kit.css loads each file with @font-face by a path inside this folder and names no address
            outside it
  pages     with the text boxes the check built into the pages reports, for every screenshot that is kept (this
            tool runs that check itself, shoot.kept_text_boxes): every text a page sets in the display face
            consists of the characters above and of nothing else, so no glyph of a readout comes from a fallback
            face, and no unit, no word, no infinity glyph and no Japanese or Chinese text is set in the display
            face

Usage: python font_check.py              every check
       python font_check.py --no-pages   the checks of the files alone, without starting the browser
Exit status 1 when a check fails.
"""
import re
import sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, str(Path(__file__).resolve().parent))
import fontinfo  # noqa: E402
import shoot  # noqa: E402
from tokenlib import ROOT, load_tokens  # noqa: E402

FIGURES = "0123456789"
NEEDED = FIGURES + ":./+\u2212% \u00a0"   # what a reading is set in; units and the infinity sign are not (see above)
CJK = re.compile("[\u3040-\u30ff\u3400-\u9fff\uff00-\uffef]")


def main(argv):
    tokens = load_tokens()
    display = tokens["font"]["family"]["display"]
    problems = []

    def check(ok, text):
        print("%s %s" % ("ok  " if ok else "FAIL", text))
        if not ok:
            problems.append(text)

    fonts, total = [], 0
    for item in display["files"]:
        path = ROOT / item["file"]
        if not path.exists():
            check(False, "%s is missing" % item["file"])
            continue
        font = fontinfo.Font(path)
        fonts.append(font)
        total += font.size
        check(font.size == item["bytes"] and font.sha256 == item["sha256"], "%s: %d bytes, SHA-256 %s, as the tokens say" % (item["file"], font.size, font.sha256))
        family = font.names.get("typoFamily") or font.names.get("family")
        check(family == display["bundled"] and font.weight == item["weightClass"],
              "%s: family '%s', weight class %s, %s" % (item["file"], family, font.weight, font.names.get("version")))
        check("SIL Open Font License, Version 1.1" in (font.names.get("licence") or ""), "%s: the name table names the SIL Open Font License 1.1" % item["file"])
        widths = set(font.advance(c) for c in FIGURES)
        check(len(widths) == 1 and None not in widths, "%s: the ten figures have one advance width, %.3f em, with no feature switched on" % (item["file"], font.advance("0") or 0))
        check(font.advance("+") == font.advance("0") == font.advance("−"), "%s: plus and minus are as wide as a figure" % item["file"])
        missing = font.missing(NEEDED)
        check(not missing, "%s: every character a reading is set in is present%s" % (item["file"], "" if not missing else "; missing " + " ".join("U+%04X" % ord(c) for c in missing)))
    licence = ROOT / display["licenceFile"]
    if licence.exists():
        words = licence.read_text(encoding="utf-8")
        check("SIL OPEN FONT LICENSE Version 1.1" in words, "%s is the SIL Open Font License 1.1" % display["licenceFile"])
        owners = set((f.names.get("copyright") or "").strip() for f in fonts)
        check(len(owners) == 1 and all(o and o in words for o in owners), "%s carries the copyright line of the font files: %s" % (display["licenceFile"], "; ".join(sorted(owners))))
    else:
        check(False, "%s is missing" % display["licenceFile"])
    print("     the font files of the display face take %d bytes in all" % total)

    kit = (ROOT / "mockups" / "kit.css").read_text(encoding="utf-8")
    faces = re.findall(r"@font-face\s*\{[^}]*\}", kit)
    for item in display["files"]:
        want = 'url("../%s")' % item["file"]
        check(any(want in face and "font-weight: %d;" % item["weight"] in face for face in faces), "kit.css loads %s for weight %d from this folder" % (item["file"], item["weight"]))
    check(len(faces) == len(display["files"]) and not re.search(r"url\(\s*[\"']?(https?:)?//", kit), "kit.css has %d @font-face rules and no address outside this folder" % len(faces))

    if "--no-pages" in argv:
        print("     pages: not run (--no-pages)")
    else:
        found, complete = shoot.kept_text_boxes()
        check(complete and found, "pages: every page check answered (%d) and the working folders are gone" % len(found))
        boxes = shown = 0
        bad = []
        chars = set()
        for stem, data in sorted(found.items()):
            for box in data["boxes"]:
                boxes += 1
                if box.get("face") != "display":
                    continue
                shown += 1
                chars.update(box["t"])
                lost = [c for c in dict.fromkeys(box["t"]) if not all(f.has(c) for f in fonts)]
                other = [c for c in dict.fromkeys(box["t"]) if c not in NEEDED]
                if lost or other or CJK.search(box["t"]):
                    bad.append("%s: '%s' (%s)" % (stem, box["t"], "; ".join(filter(None, [
                        lost and "not in the font files: " + " ".join("U+%04X" % ord(c) for c in lost),
                        other and "not a figure or a sign of a reading: " + " ".join("U+%04X" % ord(c) for c in other)]))))
        check(not bad and shown > 0, "pages: %d of %d text boxes in %d page checks are set in the display face; each consists of figures and the signs of a reading alone, all in the font files (%s)" % (
            shown, boxes, len(found), "".join(sorted(c for c in chars if c.strip()))))
        for item in bad[:12]:
            print("     " + item)
    print("problems: %d" % len(problems))
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
