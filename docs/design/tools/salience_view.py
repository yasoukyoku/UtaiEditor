"""List the most salient elements of a screenshot as comfort_lint.py ranks them (CT-08), with the share each of the
four maps (lightness and colour, surrounds of 34 and 66 px) has in the peak, and the same for the selection.

Usage: python salience_view.py <shot name, e.g. main-window-en-1600x1000> [count]
The page of that screenshot is probed here, in a browser, inside a session of shoot.py; nothing is left afterwards.
"""
import math
import os
import sys

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import comfort_lint as cl  # noqa: E402
import shoot  # noqa: E402
import styles_view  # noqa: E402
import tokenlib as tl  # noqa: E402


def maps(shot, probe):
    """The four normalised maps of comfort_lint.salience(), kept apart."""
    w, h, P = shot.w, shot.h, shot.P
    w2, h2 = w // 2, h // 2
    plain = list(P)
    grey = len(shot.pal)
    for t, r in cl.text_boxes(probe):
        if t["fg"]:
            _, c, _ = tl.lch_ab(tl.hex_of(t["fg"]))
            if c < 12:
                cl.fill(plain, w, h, r, [grey])
    L, A, B = shot.L, shot.A + [0.0], shot.B + [0.0]
    Lh, Ah, Bh = [], [], []
    for y in range(h2):
        r0, r1 = P[2 * y * w:2 * y * w + 2 * w2], P[(2 * y + 1) * w:(2 * y + 1) * w + 2 * w2]
        Lh.append([(L[a] + L[b] + L[c] + L[d]) / 4 for a, b, c, d in zip(r0[0::2], r0[1::2], r1[0::2], r1[1::2])])
        q0, q1 = plain[2 * y * w:2 * y * w + 2 * w2], plain[(2 * y + 1) * w:(2 * y + 1) * w + 2 * w2]
        quad = list(zip(q0[0::2], q0[1::2], q1[0::2], q1[1::2]))
        Ah.append([(A[a] + A[b] + A[c] + A[d]) / 4 for a, b, c, d in quad])
        Bh.append([(B[a] + B[b] + B[c] + B[d]) / 4 for a, b, c, d in quad])
    ints = [cl.integral_of(p) for p in (Lh, Ah, Bh)]
    centre = [cl.box_mean(i, w2, h2, 1) for i in ints]
    out = []
    for r in (8, 16):
        sur = [cl.box_mean(i, w2, h2, r) for i in ints]
        inten = [[abs(a - b) for a, b in zip(ra, rb)] for ra, rb in zip(centre[0], sur[0])]
        col = [[math.hypot(a - b, c - d) for a, b, c, d in zip(ra, rb, rc, rd)] for ra, rb, rc, rd in zip(centre[1], sur[1], centre[2], sur[2])]
        for name, m in (("L%d" % (r * 4 + 2), inten), ("C%d" % (r * 4 + 2), col)):
            raw_max = max(max(row) for row in m)
            nm = cl.normalise(m, w2, h2)
            out.append((name, nm, raw_max, max(max(row) for row in nm)))
    return out, w2, h2


def main(argv):
    return shoot.run_in_session(lambda: view(argv))


def view(argv):
    name = argv[0]
    count = int(argv[1]) if len(argv) > 1 else 12
    png = shoot.STATE_SHOTS / (name + ".png")
    shot = cl.Shot(png if png.exists() else cl.ROOT / "shots" / (name + ".png"))
    probe = styles_view.probe_of(name)
    if not probe:
        print("FAIL no probe data for " + name)
        return 1
    ms, w2, h2 = maps(shot, probe)
    S = [[sum(v) for v in zip(*rows)] for rows in zip(*[m[1] for m in ms])]
    mx = max(max(row) for row in S)
    print("maps: " + "  ".join("%s raw max %.1f weight %.2f" % (n, raw, top) for n, _, raw, top in ms) + "  | peak of the sum %.2f" % mx)
    findings = []
    groups = cl.check_salience(shot, probe, lambda *a: findings.append(a))

    def best(box):
        x0, y0, x1, y1 = [v // 2 for v in box]
        pts = [(S[y][x], x, y) for y in range(max(0, y0), min(h2, y1 + 1)) for x in range(max(0, x0), min(w2, x1 + 1))]
        v, x, y = max(pts)
        return v, x, y

    for i, g in enumerate(groups[:count], 1):
        v, x, y = best(g["box"])
        px = shot.hex(shot.P[(2 * y) * shot.w + 2 * x])
        print("%2d  %.2f  box %s  pane %s  at (%d, %d) %s  parts %s" % (i, g["peak"], g["box"], cl.pane_at(probe, (g["box"][0] + g["box"][2]) / 2, (g["box"][1] + g["box"][3]) / 2),
              2 * x, 2 * y, px, " ".join("%s %.2f" % (n, m[y][x] / mx) for n, m, _, _ in ms)))
    for s in probe["selected"]:
        v, x, y = best([s[0], s[1], s[0] + s[2], s[1] + s[3]])
        print("selected %s  peak %.2f at (%d, %d)  parts %s" % (s, v / mx, 2 * x, 2 * y, " ".join("%s %.2f" % (n, m[y][x] / mx) for n, m, _, _ in ms)))
    for f in findings:
        if f[0] == "selection-rank":
            print("rank", f[1])
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
