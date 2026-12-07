"""Compute the identity colour steps of the theme from a hue and one lightness and chroma per step.

Every identity colour (track colour) keeps its two light steps from the earlier versions (line, mid) and gets
the other steps computed here, each at one CIELAB lightness for all eight hues, so no track is louder than another:

  rim      the lit top edge of a note                            L* 55   C*ab 30
  sel      the selected note in a pane without keyboard focus    L* 44.5 C*ab 25 (soft white lyric at 4.5:1 or more)
  fill     note bodies                                           L* 41   C*ab 25
  bodySel  the body of the selected vocal clip                   L* 34.5 C*ab 23
  body     the body of a vocal clip, the head of its mixer strip L* 29.5 C*ab 22
  wave     note thumbnails on body, WCAG 3.15:1                  computed, C*ab 24
  waveSel  note thumbnails on bodySel, WCAG 3.15:1               computed, C*ab 24
  bodyAudio  the body of an audio clip: the furniture grey       one jade-grey for all hues (BODY_AUDIO)
  waveAudio  waveform and band of an audio clip, WCAG 3.15:1     computed, C*ab 30
  plate    the pale plate of the hero (selected note, clip name) L* PLATE_L  C*ab PLATE_C
  plateInk text and the pitch curve on the plate                 L* 11   C*ab 6
  ghost    the source of a ghost note, a note of another track   L* GHOST_L  C*ab GHOST_C: a pale, greyed step of the
           shown for reference: drawn at mix.ghostBody over      identity colour, so that a ghost body is a small lift
           the rows (the bridge of a dense run at                of its row with a little of the hue of its track and
           mix.ghostBridge or mix.ghostBridgeMarked)             never a second note colour

Bodies stay at C*ab 25.5 or less (comfort_lint.py checks body, bodySel, fill and sel).

Usage: python make_palette.py            print the steps as JSON lines with their contrasts
       python make_palette.py --write    replace the color.track block of ../tokens.json with them
"""
import io
import os
import re
import sys

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import cv  # noqa: E402
import tokenlib as tl  # noqa: E402

# name: (hue angle hab, chroma scale, line, mid)
IDENTITIES = {
    "hisui": (166.0, 1.0, "#94D1B8", "#3FA882"),
    "sora": (253.0, 1.0, "#7CCBFF", "#4E9ECF"),
    "kaki": (59.5, 1.0, "#EB8F4D", "#CD8654"),
    "wakaba": (121.0, 1.0, "#BCE472", "#84A051"),
    "akane": (36.5, 1.0, "#FF9480", "#D57F6E"),
    "ayame": (323.0, 1.0, "#DE9CE6", "#BB82C2"),
    "asagi": (210.0, 1.0, "#6FD0DC", "#3FA4AF"),
    "hai": (160.0, 0.12, "#B9C0BC", "#919894"),
}
PLATE_L, PLATE_C = 85.0, 20.0
GHOST_L, GHOST_C = 62.0, 12.0
STEPS = [("rim", 55.0, 30.0), ("sel", 44.5, 25.0), ("fill", 41.0, 25.0), ("bodySel", 34.5, 23.0), ("body", 29.5, 22.0),
         ("plate", PLATE_L, PLATE_C), ("plateInk", 11.0, 6.0), ("ghost", GHOST_L, GHOST_C)]
ORDER = ["line", "mid", "rim", "sel", "fill", "bodySel", "body", "wave", "waveSel", "bodyAudio", "waveAudio", "plate", "plateInk", "ghost"]
WAVE_RATIO = 3.15
BODY_AUDIO = "#343B38"


def step(l, c, h):
    """The colour at L*, C*ab, hab; chroma is reduced until the colour is inside sRGB."""
    while c > 0:
        text, inside = cv.lch_to_hex(l, c, h)
        if inside:
            return text
        c -= 0.5
    return cv.lch_to_hex(l, 0, h)[0]


def at_ratio(body, h, c, want=WAVE_RATIO):
    lo, hi = tl.lab(body)[0], 100.0
    for _ in range(40):
        mid = (lo + hi) / 2
        if tl.contrast(step(mid, c, h), body) < want:
            lo = mid
        else:
            hi = mid
    return step(hi, c, h)


def steps_of(name):
    h, k, line, mid = IDENTITIES[name]
    out = {"line": line, "mid": mid}
    for key, l, c in STEPS:
        out[key] = step(l, c * k if key not in ("plate", "plateInk") else c * min(1.0, k * 3), h)
    out["bodyAudio"] = BODY_AUDIO
    out["wave"] = at_ratio(out["body"], h, 24.0 * k)
    out["waveSel"] = at_ratio(out["bodySel"], h, 24.0 * k)
    out["waveAudio"] = at_ratio(out["bodyAudio"], h, 30.0 * k)
    return out


def main(argv):
    rows = []
    for name in IDENTITIES:
        out = steps_of(name)
        rows.append('      "%s": { %s }' % (name, ", ".join('"%s": "%s"' % (k, out[k]) for k in ORDER)))
        if "--write" not in argv:
            print(rows[-1] + ",")
            print("        # wave/body %.2f  waveSel/bodySel %.2f  waveAudio/bodyAudio %.2f  soft white on fill %.2f  plateInk on plate %.2f (APCA %.1f)  body C*ab %.1f  fill C*ab %.1f" % (
                tl.contrast(out["wave"], out["body"]), tl.contrast(out["waveSel"], out["bodySel"]), tl.contrast(out["waveAudio"], out["bodyAudio"]), tl.contrast("#E9EDEB", out["fill"]),
                tl.contrast(out["plateInk"], out["plate"]), tl.apca(tl.rgb_of(out["plateInk"]), tl.rgb_of(out["plate"])),
                tl.lch_ab(out["body"])[1], tl.lch_ab(out["fill"])[1]))
    if "--write" in argv:
        path = os.path.join(os.path.dirname(HERE), "tokens.json")
        text = io.open(path, encoding="utf-8").read()
        text, n = re.subn(r'(    "track": \{\n)(.*?)(\n    \},)', lambda m: m.group(1) + ",\n".join(rows) + m.group(3), text, count=1, flags=re.S)
        if n != 1:
            print("color.track block not found in tokens.json")
            return 1
        io.open(path, "w", encoding="utf-8", newline="\n").write(text)
        print("wrote color.track (%d identities) to tokens.json" % len(rows))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
