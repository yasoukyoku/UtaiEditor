"""Self-test of the checks that hold the rule "nothing light crosses a ghost lyric" (layout.references.lyricEdges).

A ghost lyric that does not fit its note runs over the end of its note and over the start of the next one. The
design takes the side edges of the ghost notes away where a lyric runs over them, so the checks never see one.
This test shows that they would: it renders the detached roll with the reference whose lyrics do not fit and
with ?edges=keep, which leaves the edges in place, and runs the two checks on that page.

  page check   (mock.js, ?lint=1)        must report "ghost-lyric-crossed" for the lyrics an edge runs through
  pixel pass   (pixel_contrast.measure)  must find ghost lyrics under their floor of 3:1: an edge of a ghost note on
                                         the lit stage stands at about 2.8:1 against the ink of a ghost lyric

Then the same page without the switch must give neither. The screenshots of the test are written to tmp/edge-test,
inside a session of shoot.py, and are gone with that folder when the test ends; nothing in shots/ is touched.

Usage: python ghost_edge_test.py
Exit status 1 when a check does not see the edges, or reports one on the page as designed.
"""
import html
import json
import sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, str(Path(__file__).resolve().parent))
import pixel_contrast  # noqa: E402
import pngtool  # noqa: E402
import shoot  # noqa: E402

OUT = shoot.TMP / "edge-test"
PAGE, QUERY, LANG, SIZE = "piano-roll-window", "refs=1&sample=short-lead", "en", (1280, 800)


def run(extra):
    """(issues of kind ghost-lyric-crossed, ghost lyrics under the floor) for the page with an extra query."""
    query = QUERY + extra
    url = "file:///" + (shoot.MOCKUPS / (PAGE + ".html")).as_posix() + "?lang=" + LANG + "&" + query
    args = shoot.base_args(*SIZE)
    _, dom = shoot.run_edge(args + ["--dump-dom", url + "&lint=1&vw=%d&vh=%d" % SIZE])
    m = shoot.LINT_RE.search(dom.decode("utf-8", errors="replace"))
    if not m:
        raise SystemExit("FAIL no lint output for " + query)
    data = json.loads(html.unescape(m.group(1)))
    crossed = [i for i in data["issues"] if i.get("kind") == "ghost-lyric-crossed"]
    shot = OUT / ("edges%s.png" % ("-keep" if extra else "-as-designed"))
    if shot.exists():
        shot.unlink()
    shoot.run_edge(args + ["--screenshot=" + shot.as_posix(), url])
    if not shot.exists():
        raise SystemExit("FAIL no screenshot for " + query)
    width, height, bpp, rows = pngtool.decode(str(shot))
    low = []
    for box in data["boxes"]:
        if box.get("tier") != pixel_contrast.GHOST_TIER:
            continue
        got = pixel_contrast.measure(rows, bpp, width, height, box, ghost=True)
        if got and got[0] < pixel_contrast.GHOST_NEED:
            low.append((got[0], box["t"]))
    return crossed, low


def main():
    return shoot.run_in_session(test)


def test():
    OUT.mkdir(parents=True, exist_ok=True)
    bad = 0
    crossed, low = run("&edges=keep")
    print("with the edges left under the lyrics: page check reports %d crossings, pixel pass finds %d ghost lyrics under %.1f%s" % (
        len(crossed), len(low), pixel_contrast.GHOST_NEED, (" (lowest %.2f)" % min(low)[0]) if low else ""))
    if not crossed:
        print("FAIL the page check does not see an edge across a ghost lyric")
        bad += 1
    if not low:
        print("FAIL the pixel pass does not see an edge across a ghost lyric")
        bad += 1
    crossed, low = run("")
    print("as designed: page check reports %d crossings, pixel pass finds %d ghost lyrics under %.1f" % (len(crossed), len(low), pixel_contrast.GHOST_NEED))
    if crossed or low:
        print("FAIL an edge crosses a ghost lyric on the page as designed")
        bad += 1
    print("problems: %d" % bad)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
