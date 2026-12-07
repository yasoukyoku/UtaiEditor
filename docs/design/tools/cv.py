"""Colour helper for the designer (standard library only).

  python cv.py info  #hex [...]            L*, C*ab, hab, Y, OKLCH of each colour
  python cv.py pair  #fg #bg [...pairs]    WCAG ratio, APCA Lc, CIEDE2000, displayed Michelson of each pair
  python cv.py lch   L C h [...triples]    CIELAB L* C*ab hab -> nearest sRGB hex (clipped when outside the gamut)
  python cv.py over  #fgAARRGGBB #bg       composite a colour with alpha (#RRGGBBAA) over a ground
  python cv.py wave  #body [ratio]         a colour of the same hue with the given WCAG ratio (default 3.15) on body
"""
import math
import os
import sys

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import tokenlib as tl  # noqa: E402

FLARE = 0.002


def lab_to_hex(l, a, b):
    fy = (l + 16) / 116
    fx, fz = fy + a / 500, fy - b / 200

    def inv(t):
        return t ** 3 if t ** 3 > 216 / 24389 else (116 * t - 16) / (24389 / 27)

    x, y, z = 0.95047 * inv(fx), inv(fy), 1.08883 * inv(fz)
    r = 3.2404542 * x - 1.5371385 * y - 0.4985314 * z
    g = -0.9692660 * x + 1.8760108 * y + 0.0415560 * z
    bl = 0.0556434 * x - 0.2040259 * y + 1.0572252 * z
    inside = all(-1e-4 <= v <= 1 + 1e-4 for v in (r, g, bl))
    return tl.hex_of([tl._enc(v) * 255 for v in (r, g, bl)]), inside


def lch_to_hex(l, c, h):
    return lab_to_hex(l, c * math.cos(math.radians(h)), c * math.sin(math.radians(h)))


def info(hexes):
    for text in hexes:
        l, c, h = tl.lch_ab(text)
        y = tl.luminance(tl.rgb_of(text))
        ol, oc, oh = tl.oklch(tl.rgb_of(text))
        print("%s  L* %5.1f  C*ab %5.1f  hab %5.1f  Y %.4f  OKLCH %.3f %.4f %5.1f" % (text.upper(), l, c, h, y, ol, oc, oh))


def pair(args):
    for fg, bg in zip(args[0::2], args[1::2]):
        y1, y2 = tl.luminance(tl.rgb_of(fg)), tl.luminance(tl.rgb_of(bg))
        print("%s on %s  WCAG %5.2f  APCA %6.1f  dE00 %5.1f  dL* %5.1f  Michelson %.3f" % (
            fg.upper(), bg.upper(), tl.contrast(fg, bg), tl.apca(tl.rgb_of(fg), tl.rgb_of(bg)), tl.delta_e(fg, bg),
            tl.lab(fg)[0] - tl.lab(bg)[0], tl.michelson(y1, y2, FLARE)))


def main(argv):
    if len(argv) < 2:
        print(__doc__)
        return 2
    if argv[0] == "info":
        info(argv[1:])
    elif argv[0] == "pair":
        pair(argv[1:])
    elif argv[0] == "lch":
        vals = [float(v) for v in argv[1:]]
        for l, c, h in zip(vals[0::3], vals[1::3], vals[2::3]):
            text, inside = lch_to_hex(l, c, h)
            print("L* %g C* %g h %g -> %s%s" % (l, c, h, text, "" if inside else "  (clipped)"))
            info([text])
    elif argv[0] == "over":
        fg, bg = tl.parse_hex(argv[1]), tl.parse_hex(argv[2])
        out = tl.hex_of(tl.composite(fg, bg))
        print(out)
        info([out])
    elif argv[0] == "wave":
        body = argv[1]
        want = float(argv[2]) if len(argv) > 2 else 3.15
        l, c, h = tl.lch_ab(body)
        chroma = float(argv[3]) if len(argv) > 3 else c
        lo, hi = l, 100.0
        for _ in range(40):
            mid = (lo + hi) / 2
            text, _ = lch_to_hex(mid, chroma, h)
            if tl.contrast(text, body) < want:
                lo = mid
            else:
                hi = mid
        text, inside = lch_to_hex(hi, chroma, h)
        print("%s on %s  WCAG %.2f%s" % (text, body, tl.contrast(text, body), "" if inside else " (clipped)"))
        info([text])
    else:
        print(__doc__)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
