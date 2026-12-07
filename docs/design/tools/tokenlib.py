"""Shared helpers: load tokens.json, resolve references, colour maths."""
import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TOKENS = ROOT / "tokens.json"
REF = re.compile(r"^\{([A-Za-z0-9_.]+)\}$")


def load_tokens():
    with open(TOKENS, "r", encoding="utf-8") as fh:
        return json.load(fh)


def lookup(tokens, path):
    node = tokens
    for part in path.split("."):
        if not isinstance(node, dict) or part not in node:
            raise KeyError("unknown token path: " + path)
        node = node[part]
    return node


def resolve(tokens, value, depth=0):
    """Follow {a.b.c} references until a literal value is reached."""
    if depth > 16:
        raise ValueError("reference loop at " + str(value))
    if isinstance(value, str):
        m = REF.match(value)
        if m:
            return resolve(tokens, lookup(tokens, m.group(1)), depth + 1)
    return value


def get(tokens, path):
    return resolve(tokens, lookup(tokens, path))


def parse_hex(text):
    """Return (r, g, b, a) with channels 0..255 and alpha 0..1."""
    t = text.lstrip("#")
    if len(t) not in (6, 8):
        raise ValueError("not a hex colour: " + text)
    r, g, b = int(t[0:2], 16), int(t[2:4], 16), int(t[4:6], 16)
    a = int(t[6:8], 16) / 255 if len(t) == 8 else 1.0
    return r, g, b, a


def composite(fg, bg):
    """Alpha-composite fg (r,g,b,a) over an opaque bg (r,g,b,a)."""
    a = fg[3]
    return tuple(round(fg[i] * a + bg[i] * (1 - a)) for i in range(3)) + (1.0,)


def luminance(rgb):
    def lin(c):
        c = c / 255
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4
    return 0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2])


def contrast(fg_hex, bg_hex):
    bg = parse_hex(bg_hex)
    fg = parse_hex(fg_hex)
    if fg[3] < 1:
        fg = composite(fg, bg)
    l1, l2 = luminance(fg), luminance(bg)
    hi, lo = max(l1, l2), min(l1, l2)
    return (hi + 0.05) / (lo + 0.05)


def kebab(name):
    return re.sub(r"([a-z0-9])([A-Z])", r"\1-\2", name).lower()


def lab(text):
    """CIE L*a*b* (D65) of an opaque sRGB hex colour."""
    r, g, b, _ = parse_hex(text)

    def lin(c):
        c = c / 255
        return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4

    r, g, b = lin(r), lin(g), lin(b)
    x = 0.4124564 * r + 0.3575761 * g + 0.1804375 * b
    y = 0.2126729 * r + 0.7151522 * g + 0.0721750 * b
    z = 0.0193339 * r + 0.1191920 * g + 0.9503041 * b

    def f(t):
        return t ** (1 / 3) if t > 216 / 24389 else (24389 / 27 * t + 16) / 116

    fx, fy, fz = f(x / 0.95047), f(y), f(z / 1.08883)
    return 116 * fy - 16, 500 * (fx - fy), 200 * (fy - fz)


def delta_e_lab(lab1, lab2):
    """CIEDE2000 colour difference between two L*a*b* triples."""
    from math import atan2, cos, degrees, exp, hypot, radians, sin, sqrt
    l1, a1, b1 = lab1
    l2, a2, b2 = lab2
    c1, c2 = hypot(a1, b1), hypot(a2, b2)
    cb = (c1 + c2) / 2
    g = 0.5 * (1 - sqrt(cb ** 7 / (cb ** 7 + 25 ** 7)))
    a1p, a2p = (1 + g) * a1, (1 + g) * a2
    c1p, c2p = hypot(a1p, b1), hypot(a2p, b2)
    h1p = degrees(atan2(b1, a1p)) % 360 if c1p else 0.0
    h2p = degrees(atan2(b2, a2p)) % 360 if c2p else 0.0
    dlp, dcp = l2 - l1, c2p - c1p
    if c1p * c2p == 0:
        dhp = 0.0
    else:
        dhp = h2p - h1p
        if dhp > 180:
            dhp -= 360
        elif dhp < -180:
            dhp += 360
    dhh = 2 * sqrt(c1p * c2p) * sin(radians(dhp / 2))
    lbp, cbp = (l1 + l2) / 2, (c1p + c2p) / 2
    if c1p * c2p == 0:
        hbp = h1p + h2p
    elif abs(h1p - h2p) <= 180:
        hbp = (h1p + h2p) / 2
    elif h1p + h2p < 360:
        hbp = (h1p + h2p + 360) / 2
    else:
        hbp = (h1p + h2p - 360) / 2
    t = (1 - 0.17 * cos(radians(hbp - 30)) + 0.24 * cos(radians(2 * hbp))
         + 0.32 * cos(radians(3 * hbp + 6)) - 0.20 * cos(radians(4 * hbp - 63)))
    dth = 30 * exp(-((hbp - 275) / 25) ** 2)
    rc = 2 * sqrt(cbp ** 7 / (cbp ** 7 + 25 ** 7))
    sl = 1 + 0.015 * (lbp - 50) ** 2 / sqrt(20 + (lbp - 50) ** 2)
    sc = 1 + 0.045 * cbp
    sh = 1 + 0.015 * cbp * t
    rt = -sin(radians(2 * dth)) * rc
    return sqrt((dlp / sl) ** 2 + (dcp / sc) ** 2 + (dhh / sh) ** 2 + rt * (dcp / sc) * (dhh / sh))


def delta_e(hex1, hex2):
    """CIEDE2000 difference between two opaque sRGB hex colours."""
    return delta_e_lab(lab(hex1), lab(hex2))


# Published CIEDE2000 test pairs (Sharma, Wu, Dalal 2005): L*a*b*, L*a*b*, expected difference.
DELTA_E_TESTS = [
    ((50.0, 2.6772, -79.7751), (50.0, 0.0, -82.7485), 2.0425),
    ((50.0, 3.1571, -77.2803), (50.0, 0.0, -82.7485), 2.8615),
    ((50.0, 0.0, 0.0), (50.0, -1.0, 2.0), 2.3669),
    ((50.0, 2.5, 0.0), (73.0, 25.0, -18.0), 27.1492),
    ((50.0, 2.5, 0.0), (61.0, -5.0, 29.0), 22.8977),
    ((50.0, 2.5, 0.0), (56.0, -27.0, -3.0), 31.9030),
    ((50.0, 2.5, 0.0), (58.0, 24.0, 15.0), 19.4535),
]


def delta_e_self_test():
    """Return the largest error against the published test pairs."""
    return max(abs(delta_e_lab(a, b) - want) for a, b, want in DELTA_E_TESTS)


def scale_pos(stops, value):
    """Position in percent of a value on a scale given as (value, percent) stops.

    Linear between neighbouring stops, clamped at both ends. This is the one
    mapping used for scale labels, faders, sliders, meter fills, zone stops and
    hold lines; mock.js carries the same few lines for the browser.
    """
    pts = sorted((float(v), float(p)) for v, p in stops)
    if value is None or value != value or value <= pts[0][0]:
        return pts[0][1]
    if value >= pts[-1][0]:
        return pts[-1][1]
    for (v0, p0), (v1, p1) in zip(pts, pts[1:]):
        if v0 <= value <= v1:
            return p0 + (p1 - p0) * (value - v0) / (v1 - v0)
    return pts[-1][1]


# ---- style rules that component CSS and page CSS must both follow ----
_SPACING_PROP = re.compile(r"(?<![a-z-])(padding(?:-[a-z]+)?|margin(?:-[a-z]+)?|gap|row-gap|column-gap)\s*:\s*([^;}]+)")
_PX = re.compile(r"(?<![\w.-])(-?\d+(?:\.\d+)?)px")
_RULE = re.compile(r"([^{}]+)\{([^{}]*)\}")


def css_rule_problems(css):
    """Return style-rule violations in hand-written CSS.

    - spacing (padding, margin, gap) may only use spacing tokens, 0, auto and
      a 1 px hairline; any other pixel literal is off the scale
    - letter-spacing, opacity and colour mixes may not carry a literal number
    - icon sizes come from the icon size tokens
    """
    out = []
    text = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    for m in _RULE.finditer(text):
        selector = " ".join(m.group(1).split())[-70:]
        decl = m.group(2)
        for prop, value in _SPACING_PROP.findall(decl):
            for num in _PX.findall(value):
                if num not in ("0", "1", "-1"):
                    out.append("off-scale spacing %spx in '%s' { %s }" % (num, selector, prop))
        for value in re.findall(r"letter-spacing\s*:\s*([^;}]+)", decl):
            if re.search(r"\d", re.sub(r"var\([^)]*\)", "", value)):
                out.append("literal letter-spacing in '%s'" % selector)
        for value in re.findall(r"(?<![a-z-])opacity\s*:\s*([^;}]+)", decl):
            if re.search(r"\d", re.sub(r"var\([^)]*\)", "", value)):
                out.append("literal opacity in '%s'" % selector)
        for value in re.findall(r"color-mix\(([^;}]+)", decl):
            if re.search(r"\d", re.sub(r"var\([^)]*\)", "", value)):
                out.append("literal ratio in color-mix in '%s'" % selector)
        if re.search(r"\.ico(?![a-z-])", m.group(1).split(",")[-1].split()[-1] if m.group(1).split() else ""):
            for prop, value in re.findall(r"(?<![a-z-])(width|height)\s*:\s*([^;}]+)", decl):
                if _PX.search(value):
                    out.append("icon size literal in '%s' { %s }" % (selector, prop))
    return out


# ---- colour maths for the comfort checks (tools/comfort_lint.py) ----
# Relative luminance Y, CIE L*, CIELAB chroma, OKLab and OKLCH, the sRGB gamut
# limit of OKLCH chroma, APCA lightness contrast and Michelson contrast.

def rgb_of(text):
    """(r, g, b) of a hex colour; alpha is dropped."""
    return parse_hex(text)[:3]


def hex_of(rgb):
    return "#%02X%02X%02X" % tuple(max(0, min(255, int(round(c)))) for c in rgb[:3])


def _lin(c8):
    c = c8 / 255
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def _enc(c):
    c = max(0.0, min(1.0, c))
    return 12.92 * c if c <= 0.0031308 else 1.055 * c ** (1 / 2.4) - 0.055


def lstar_of_y(y):
    """CIE L* of a relative luminance."""
    return 116 * y ** (1 / 3) - 16 if y > 216 / 24389 else y * 24389 / 27


def y_of_lstar(l):
    return ((l + 16) / 116) ** 3 if l > 8 else l * 27 / 24389


def lch_ab(text):
    """CIELAB L*, C*ab and hue angle of a hex colour."""
    from math import atan2, degrees, hypot
    l, a, b = lab(text)
    return l, hypot(a, b), degrees(atan2(b, a)) % 360


def oklab(rgb):
    from math import copysign
    r, g, b = (_lin(c) for c in rgb[:3])
    l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b
    m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b
    s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b
    l, m, s = (copysign(abs(v) ** (1 / 3), v) for v in (l, m, s))
    return (0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
            1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
            0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s)


def oklch(rgb):
    from math import atan2, degrees, hypot
    l, a, b = oklab(rgb)
    return l, hypot(a, b), degrees(atan2(b, a)) % 360


def _oklab_to_linear(l, a, b):
    l_ = (l + 0.3963377774 * a + 0.2158037573 * b) ** 3
    m_ = (l - 0.1055613458 * a - 0.0638541728 * b) ** 3
    s_ = (l - 0.0894841775 * a - 1.2914855480 * b) ** 3
    return (4.0767416621 * l_ - 3.3077115913 * m_ + 0.2309699292 * s_,
            -1.2684380046 * l_ + 2.6097574011 * m_ - 0.3413193965 * s_,
            -0.0041960863 * l_ - 0.7034186147 * m_ + 1.7076147010 * s_)


def oklch_to_hex(l, c, h):
    """sRGB hex of an OKLCH colour and whether it was inside the sRGB gamut."""
    from math import cos, radians, sin
    lin = _oklab_to_linear(l, c * cos(radians(h)), c * sin(radians(h)))
    inside = all(-1e-6 <= v <= 1 + 1e-6 for v in lin)
    return hex_of([_enc(v) * 255 for v in lin]), inside


def oklch_cmax(l, h):
    """Largest OKLCH chroma that sRGB can show at this lightness and hue."""
    from math import cos, radians, sin
    lo, hi = 0.0, 0.5
    for _ in range(40):
        mid = (lo + hi) / 2
        lin = _oklab_to_linear(l, mid * cos(radians(h)), mid * sin(radians(h)))
        if all(-1e-6 <= v <= 1 + 1e-6 for v in lin):
            lo = mid
        else:
            hi = mid
    return lo


def apca(text_rgb, bg_rgb):
    """APCA-W3 0.0.98G-4g lightness contrast Lc; negative for light text on a dark ground."""
    def ys(c):
        return 0.2126729 * (c[0] / 255) ** 2.4 + 0.7151522 * (c[1] / 255) ** 2.4 + 0.0721750 * (c[2] / 255) ** 2.4

    def clamp(y):
        return y + (0.022 - y) ** 1.414 if y < 0.022 else y

    yt, yb = clamp(ys(text_rgb)), clamp(ys(bg_rgb))
    if abs(yb - yt) < 0.0005:
        return 0.0
    if yb > yt:
        s = (yb ** 0.56 - yt ** 0.57) * 1.14
        return 0.0 if s < 0.1 else (s - 0.027) * 100
    s = (yb ** 0.65 - yt ** 0.62) * 1.14
    return 0.0 if s > -0.1 else (s + 0.027) * 100


def michelson(y1, y2, flare=0.0):
    """Michelson contrast of two relative luminances with a flare term added to both."""
    a, b = y1 + flare, y2 + flare
    return abs(a - b) / (a + b) if a + b else 0.0


def colour_self_test():
    """Largest errors against published values: CIEDE2000 pairs, two APCA values, WCAG black on white."""
    e1 = delta_e_self_test()
    e2 = max(abs(apca((0x88,) * 3, (0xFF,) * 3) - 63.056), abs(apca((0xFF,) * 3, (0x88,) * 3) + 68.541))
    e3 = abs(contrast("#000000", "#FFFFFF") - 21)
    return e1, e2, e3
