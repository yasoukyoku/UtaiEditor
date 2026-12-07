"""Contrast of every text against the pixels that are really behind it.

The in-page check (mock.js) works on the DOM: it sees the background colours of
a text's ancestors, but not what an overlay, a gradient or a neighbouring layer
paints there. This pass closes that gap on the screenshots themselves.

Input:  shots/<page>-<lang>-<W>x<H>.png and what the check built into its page
        reports: for every text the page shows, its line boxes and the colour it
        was asked to be drawn in (opacity included). This tool runs that check
        itself, for every screenshot that is kept (shoot.kept_text_boxes), so the
        boxes are those of the pages as they are now; nothing is read from an
        earlier run, and the browser profile and the temporary folder are gone
        when it ends.
Method: for each line box, the background is the most frequent colour inside
        the box that is not the text colour and that is also found in the 2 px
        ring around the box (glyph pixels and their anti-aliasing fringes are
        only inside). A second colour that covers at least SHARE of the box and
        of the ring counts as background too (stripes, two-tone fills). The
        text colour is composited on each background and the lowest WCAG ratio
        is the result for that text.
        A text whose box holds no pixel that differs clearly from the background
        is reported as "no ink": it is covered or drawn in its background colour.
Limits: a background that changes from pixel to pixel (a glow, a waveform) has
        no single colour; the most frequent one is used. Text is measured
        against the colour it was asked to be, not against its anti-aliased
        pixels, which is the WCAG definition.
APCA:   the same pair is also measured with APCA (comfort target CT-06): text
        under 24 px must stay at a magnitude of 90 or less, text of 24 px and up
        or bold text of 16 px and up at 85 or less.
Skips:  texts under an open popover (the lint marks them); disabled controls
        are never reported by the lint.
Ghost:  one exception to 4.5:1. The lyric of a ghost note (a note of another
        track shown for reference) is reference content, not a control or a
        label: it needs GHOST_NEED (3:1) against the body of its ghost note.
        The page check marks these texts with the tier "ghost-lyric"; the tier
        is accepted only for a ghost lyric in the grid of a roll (its path ends
        in the grid and the lyric element), and a text that claims it anywhere
        else is a problem. Every other text is measured against NEED as before.
        A ghost lyric that does not fit its note runs past it onto the row, so
        its box can lie on two grounds, the body and the row; both are measured
        and the lower ratio, the one on the body, is the result. Its box is as
        high as its note and so holds the frame of the note: the top and the
        bottom edge, horizontal lines one pixel high in the two top and the two
        bottom rows of the box, which no glyph touches. A colour that is found
        in those rows alone is left out, and nothing else is: that is the only
        narrowing. A line that runs through the rows of the glyphs is measured.
        The design draws none that is lighter than the body (a ghost note gives
        up the side edge a lyric runs over), and this pass holds it to that: a
        colour of the frame that is also found between the frame rows, an edge
        that crosses the lyric, counts as a ground whatever its share of the box.
        The ghost lyrics are counted and their lowest and highest ratio are
        printed.

Usage:  python pixel_contrast.py            every screenshot of the pages and of the states
        python pixel_contrast.py --verbose  also list the lowest passing texts
        python pixel_contrast.py --only mixer-ja
                                            only the screenshots whose name contains the text
Exit code 1 when a text is under 4.5:1, over its APCA limit or has no ink, when a
screenshot is missing or has another size than its page, or when a page check
did not answer.
"""
import os
import sys

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import shoot  # noqa: E402
from pngtool import decode  # noqa: E402
from tokenlib import ROOT, apca, luminance  # noqa: E402

SHOTS = ROOT / "shots"
NEED = 4.5
GHOST_NEED = 3.0   # the lyric of a ghost note against its body: the one exception to NEED
GHOST_TIER, GHOST_PATH = "ghost-lyric", "div.pr-grid > span.ghost-lyric"
APCA_MAX, APCA_MAX_LARGE = 90.0, 85.0   # largest APCA magnitude for text, and for large or bold text
SHARE = 0.12      # a second colour must cover this share of the box to count as background
INK = 1.5         # smallest ratio between some pixel in the box and the background for "ink was drawn"
RING = 2          # width in pixels of the frame around a line box that is sampled as surroundings


def ratio(c1, c2):
    l1, l2 = luminance(c1), luminance(c2)
    return (max(l1, l2) + 0.05) / (min(l1, l2) + 0.05)


def over(fg, alpha, bg):
    return tuple(round(fg[i] * alpha + bg[i] * (1 - alpha)) for i in range(3))


def near(c1, c2, tol=40):
    return max(abs(c1[i] - c2[i]) for i in range(3)) <= tol


def count(rows, bpp, x0, y0, x1, y1, skip=None):
    """Count exact pixel colours in a rectangle, leaving out the rectangle 'skip'."""
    counts = {}
    for yy in range(y0, y1):
        line = rows[yy]
        for xx in range(x0, x1):
            if skip and skip[0] <= xx < skip[2] and skip[1] <= yy < skip[3]:
                continue
            i = xx * bpp
            px = (line[i], line[i + 1], line[i + 2])
            counts[px] = counts.get(px, 0) + 1
    return counts


def backgrounds(inner, ring, drawn):
    """Background colours of one line box.

    A background colour is found inside the box and also in the 2 px ring around
    it; the glyph pixels and their anti-aliasing fringes are only inside. The
    first colour returned is the main background. A further colour counts when
    it covers at least SHARE of the box and of the ring.
    """
    inner_total, ring_total = sum(inner.values()), sum(ring.values())
    free = [(n, c) for c, n in inner.items() if not near(c, drawn)]
    if sum(n for n, _ in free) < inner_total * 0.15:
        return []
    shared = [(n, c) for n, c in free if ring.get(c, 0) >= max(2, ring_total * 0.04)]
    main = max(shared or free)[1]
    more = [c for n, c in free if c != main and n >= inner_total * SHARE and ring.get(c, 0) >= ring_total * SHARE]
    return [main] + more


FRAME_ROWS = 2    # the frame of a ghost note lies in this many rows at the top and at the bottom of the box of its lyric
FRAME_RUN = 4     # a horizontal run of this many pixels in those rows is a line of the frame


def frame_and_between(rows, bpp, x0, y0, x1, y1):
    """(colours of the frame, colours between the frame rows) of the box of a ghost lyric.

    A colour of the frame forms a horizontal run of FRAME_RUN px or more in the FRAME_ROWS top or bottom rows."""
    frame, between = set(), set()
    for yy in range(y0, y1):
        line, edge = rows[yy], yy < y0 + FRAME_ROWS or yy >= y1 - FRAME_ROWS
        prev, run = None, 0
        for xx in range(x0, x1):
            i = xx * bpp
            px = (line[i], line[i + 1], line[i + 2])
            if not edge:
                between.add(px)
                continue
            run = run + 1 if px == prev else 1
            prev = px
            if run >= FRAME_RUN:
                frame.add(px)
    return frame, between


def measure(rows, bpp, width, height, box, ghost=False):
    """Return (lowest ratio, background colour, ink ratio, largest APCA magnitude) for one text, or None when it is off the image.
    ghost: the text is a ghost lyric: the frame of its note is no ground, an edge that crosses the lyric is one (see the docstring)."""
    fg, alpha = tuple(box["fg"][:3]), box["fg"][3]
    worst, worst_bg, ink, seen, lc = None, None, 0.0, False, 0.0
    for x, y, w, h in box["r"]:
        x0, y0, x1, y1 = max(0, x), max(0, y), min(width, x + w), min(height, y + h)
        if x1 - x0 < 1 or y1 - y0 < 1:
            continue
        seen = True
        inner = count(rows, bpp, x0, y0, x1, y1)
        ring = count(rows, bpp, max(0, x0 - RING), max(0, y0 - RING), min(width, x1 + RING), min(height, y1 + RING), skip=(x0, y0, x1, y1))
        found = backgrounds(inner, ring, fg)
        if found and alpha < 1:
            found = backgrounds(inner, ring, over(fg, alpha, found[0]))
        if not found:
            return 0.0, (0, 0, 0), 0.0, 0.0
        if ghost:
            frame, between = frame_and_between(rows, bpp, x0, y0, x1, y1)
            # the frame alone is no ground; a colour of the frame between the frame rows is an edge across the lyric
            found = [c for n, c in enumerate(found) if n == 0 or not (c in frame and c not in between)]
            found += [c for c in frame if c in between and c not in found and not near(c, fg)]
        for bg in found:
            r = ratio(over(fg, alpha, bg), bg)
            lc = max(lc, abs(apca(over(fg, alpha, bg), bg)))
            if worst is None or r < worst:
                worst, worst_bg = r, bg
        ink = max(ink, max(ratio(c, found[0]) for c in inner))
    if not seen:
        return None
    return worst, worst_bg, ink, lc


def main(argv):
    verbose = "--verbose" in argv
    only = argv[argv.index("--only") + 1] if "--only" in argv else None
    boxes, complete = shoot.kept_text_boxes(only)
    if not boxes:
        print("FAIL no page check answered")
        return 1
    bad = 0 if complete else 1
    if not complete:
        print("FAIL a page check did not answer, or a working folder could not be removed (see above)")
    total_texts = 0
    lowest_all = None
    strongest_all = None
    ghost_all = []
    for stem, data in sorted(boxes.items()):
        png = SHOTS / (stem + ".png")
        if not png.exists():
            png = SHOTS / "states" / (stem + ".png")
        if not png.exists():
            print("FAIL %s: screenshot missing" % png.name)
            bad += 1
            continue
        width, height, bpp, rows = decode(str(png))
        if (width, height) != (data["width"], data["height"]):
            print("FAIL %s: screenshot is %dx%d, lint data is %dx%d" % (png.name, width, height, data["width"], data["height"]))
            bad += 1
            continue
        results, covered, off, problems, ghosts = [], 0, 0, [], []
        for box in data["boxes"]:
            if box.get("cov"):
                covered += 1
                continue
            got = measure(rows, bpp, width, height, box, ghost=box.get("tier") == GHOST_TIER and GHOST_PATH in box["w"])
            if got is None:
                off += 1
                continue
            r, bg, ink, lc = got
            # the one exception: a ghost lyric, and only the lyric element of a ghost note in the grid of a roll
            ghost = box.get("tier") == GHOST_TIER
            if ghost and GHOST_PATH not in box["w"]:
                problems.append("ghost tier outside the ghost lyrics of a roll  %s | %s" % (box["w"], box["t"]))
                ghost = False
            need = GHOST_NEED if ghost else NEED
            if ghost:
                ghosts.append(r)
            else:
                results.append((r, box, bg))
            large = box.get("px", 0) >= 24 or (box.get("px", 0) >= 16 and box.get("wt", 400) >= 600)
            limit = APCA_MAX_LARGE if large else APCA_MAX
            if strongest_all is None or lc > strongest_all[0]:
                strongest_all = (lc, stem, box["t"])
            if ink < INK:
                problems.append("no ink      %s | %s" % (box["w"], box["t"]))
            elif r < need:
                problems.append("%.2f (needs %.1f) on #%02X%02X%02X  %s | %s" % ((r, need) + bg + (box["w"], box["t"])))
            elif lc > limit:
                problems.append("APCA %.1f over %.0f on #%02X%02X%02X  %s | %s" % ((lc, limit) + bg + (box["w"], box["t"])))
        results.sort(key=lambda item: item[0])
        low = results[0] if results else None
        total_texts += len(results) + len(ghosts)
        ghost_all += ghosts
        if low and (lowest_all is None or low[0] < lowest_all[0]):
            lowest_all = (low[0], stem, low[1]["t"])
        print("%s %s: %d texts measured, %d under a popover, %d off screen, lowest %.2f (%s)%s, problems %d" % (
            "ok  " if not problems else "FAIL", stem, len(results) + len(ghosts), covered, off,
            low[0] if low else 0, low[1]["t"][:24] if low else "",
            (", %d ghost lyrics %.2f to %.2f" % (len(ghosts), min(ghosts), max(ghosts))) if ghosts else "", len(problems)))
        for item in problems:
            print("     " + item)
        if verbose:
            for r, box, bg in results[:5]:
                print("     %.2f on #%02X%02X%02X  %s | %s" % ((r,) + bg + (box["w"], box["t"])))
        bad += len(problems)
    print("screenshots: %d, texts measured: %d, problems: %d" % (len(boxes), total_texts, bad))
    if lowest_all:
        print("lowest ratio of a text held to %.1f: %.2f in %s (%s)" % ((NEED,) + lowest_all))
    if ghost_all:
        print("ghost lyrics (held to %.1f, the one exception): %d measured, %.2f to %.2f" % (GHOST_NEED, len(ghost_all), min(ghost_all), max(ghost_all)))
    if strongest_all:
        print("largest APCA magnitude: %.1f in %s (%s)" % strongest_all)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
