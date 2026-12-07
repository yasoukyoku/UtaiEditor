"""Generate mockups/kit.css and mockups/kit.data.js from tokens.json.

Inputs : tokens.json (theme data), src/icons.json (icon paths),
         src/kit.components.css (component rules that may only use var()).
Outputs: mockups/kit.css      the @font-face rules of the display face, theme variables,
                              font stacks, track colour classes, icon masks, then the
                              component rules
         mockups/kit.data.js  the scales and layout numbers the page script needs
                              (the same token data, for code that draws or places
                              things instead of styling them), and the faces a page
                              must have loaded before it measures text

The display face (font.family.display) has no stand-in: its font files are in fonts/
of this folder and are loaded from there with @font-face, by a path relative to the
style sheet. No address outside this folder is written. The generator stops when a
file the tokens name is missing or is not the file the tokens describe (size and
SHA-256), so a page can not be drawn with another file than the one that was checked.

The component source is checked before it is appended. It is rejected when it
contains a colour literal, reads an undefined variable, uses spacing that is
not on the spacing scale, or carries a literal letter-spacing, opacity,
colour-mix ratio or icon size.

Usage: python build_kit.py [--fonts standin|bundled] [--list-unused]
  standin  (default) the interface and monospace stacks use only the locally installed
           stand-in fonts
  bundled  those stacks start with the fonts the product will bundle
  The display face is the bundled one in both modes.
"""
import hashlib
import json
import os
import re
import sys

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
from urllib.parse import quote

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from tokenlib import ROOT, css_rule_problems, kebab, load_tokens, parse_hex, resolve, scale_pos  # noqa: E402

SRC_CSS = ROOT / "src" / "kit.components.css"
SRC_ICONS = ROOT / "src" / "icons.json"
OUT = ROOT / "mockups" / "kit.css"
OUT_DATA = ROOT / "mockups" / "kit.data.js"

PREFIX = {
    "color": "c", "shape": "s", "space": "sp", "size": "sz", "z": "z",
}


def css_color(text):
    r, g, b, a = parse_hex(text)
    if a >= 1:
        return "#%02X%02X%02X" % (r, g, b)
    return "rgba(%d, %d, %d, %s)" % (r, g, b, ("%.3f" % a).rstrip("0").rstrip("."))


def walk(tokens, node, path, out):
    """Flatten a token group into (css-name, value) pairs."""
    for key, value in node.items():
        here = path + [kebab(key)]
        value = resolve(tokens, value)
        if isinstance(value, dict):
            walk(tokens, value, here, out)
        else:
            out.append(("--" + "-".join(here), value))


def font_stack(family, mode):
    names = []
    if mode == "bundled":
        names.append(family["bundled"])
    names.extend(family["standIn"])
    return names


def quoted(names, generic):
    return ", ".join(['"%s"' % n for n in names] + [generic])


def percent(value):
    return ("%.2f" % value).rstrip("0").rstrip(".") + "%"


FONT_FORMAT = {".ttf": "truetype", ".otf": "opentype", ".woff2": "woff2"}


def display_faces(tokens):
    """The @font-face rules of the display face and the problems of its files.

    Every file is read from this folder and compared with what the tokens say about it."""
    display = tokens["font"]["family"]["display"]
    rules, problems = [], []
    for item in display["files"]:
        path = ROOT / item["file"]
        suffix = os.path.splitext(item["file"])[1].lower()
        if suffix not in FONT_FORMAT:
            problems.append("display face: unknown font format: " + item["file"])
            continue
        if not path.exists():
            problems.append("display face: file missing: " + item["file"])
            continue
        with open(path, "rb") as fh:
            data = fh.read()
        if "bytes" in item and item["bytes"] != len(data):
            problems.append("display face: %s has %d bytes, the tokens say %d" % (item["file"], len(data), item["bytes"]))
        if "sha256" in item and item["sha256"] != hashlib.sha256(data).hexdigest():
            problems.append("display face: %s is not the file the tokens describe (SHA-256 differs)" % item["file"])
        # kit.css lies in mockups/, one level below this folder
        # the line metrics of the face (font.family.display.lineMetrics): where its figures stand on a line of a given height
        metrics = display.get("lineMetrics")
        placed = " ascent-override: %s; descent-override: %s; line-gap-override: %s;" % (
            percent(metrics["ascent"] * 100), percent(metrics["descent"] * 100), percent(metrics["lineGap"] * 100)) if metrics else ""
        rules.append('@font-face { font-family: "%s"; src: url("../%s") format("%s"); font-weight: %d; font-style: normal; font-display: block;%s }' % (
            display["bundled"], item["file"], FONT_FORMAT[suffix], item["weight"], placed))
    return rules, problems


def build_variables(tokens, mode):
    lines = []

    # colours
    pairs = []
    walk(tokens, tokens["color"], ["c"], pairs)
    lines.append("  /* colour */")
    for name, value in pairs:
        lines.append("  %s: %s;" % (name, css_color(value)))

    # mixes and alphas (fractions in the data, percentages in CSS)
    lines.append("  /* mixes and alphas */")
    for key, value in tokens["mix"].items():
        lines.append("  --mix-%s: %s;" % (kebab(key), percent(value * 100)))

    # typography
    font = tokens["font"]
    fam = font["family"]
    latin = font_stack(fam["latin"], mode)
    lines.append("  /* typography */")
    lines.append("  --f-family-ui: %s;" % quoted(latin, fam["latin"]["generic"]))
    lines.append("  --f-family-mono: %s;" % quoted(font_stack(fam["mono"], mode), fam["mono"]["generic"]))
    # the display face is always the bundled one; behind it stands the monospace stack, so that a figure keeps its
    # width if a glyph should be missing (the page check fails when the face itself is not loaded)
    lines.append("  --f-family-display: %s;" % quoted([fam["display"]["bundled"]] + font_stack(fam[fam["display"]["fallback"]], mode), fam["display"]["generic"]))
    for key, value in font["size"].items():
        lines.append("  --f-size-%s: %dpx;" % (kebab(key), value))
    for key, value in font["weight"].items():
        lines.append("  --f-weight-%s: %d;" % (kebab(key), value))
    for key, value in font["lineHeight"].items():
        lines.append("  --f-line-%s: %s;" % (kebab(key), value))
    for key, value in font["tracking"].items():
        lines.append("  --f-track-%s: %sem;" % (kebab(key), value) if value else "  --f-track-%s: 0;" % kebab(key))
    # the air on each side of the decimal point of a reading at the body size, in the display face
    lines.append("  --f-display-point-space: %spx;" % fam["display"].get("pointSpace", 0))

    # shape, space, size
    for group in ("shape", "space", "size"):
        pairs = []
        walk(tokens, tokens[group], [PREFIX[group]], pairs)
        lines.append("  /* %s */" % group)
        for name, value in pairs:
            lines.append("  %s: %spx;" % (name, value))

    # layout shares
    lines.append("  /* layout */")
    lines.append("  --l-dock-share: %s;" % percent(tokens["layout"]["dockShare"] * 100))
    lines.append("  --l-dock-share-compact: %s;" % percent(tokens["layout"]["dockShareCompact"] * 100))

    # meter zones: thresholds in dBFS, placed on the level scale
    scale = tokens["scale"]
    lines.append("  /* meter zones, from scale.meter (dBFS) through scale.level */")
    lines.append("  --scale-meter-mid: %s;" % percent(scale_pos(scale["level"]["stops"], scale["meter"]["midFrom"])))
    lines.append("  --scale-meter-over: %s;" % percent(scale_pos(scale["level"]["stops"], scale["meter"]["overFrom"])))

    # elevation
    lines.append("  /* elevation */")
    for key, e in tokens["elevation"].items():
        color = css_color(resolve(tokens, e["color"]))
        lines.append("  --e-%s: %dpx %dpx %dpx %dpx %s;" % (kebab(key), e["x"], e["y"], e["blur"], e["spread"], color))

    # z layers
    lines.append("  /* z layers */")
    for key, value in tokens["z"].items():
        lines.append("  --z-%s: %d;" % (kebab(key), value))

    # motion
    lines.append("  /* motion */")
    for key, value in tokens["motion"]["duration"].items():
        lines.append("  --m-dur-%s: %dms;" % (kebab(key), value))
    for key, value in tokens["motion"]["easing"].items():
        lines.append("  --m-ease-%s: cubic-bezier(%s);" % (kebab(key), ", ".join(str(v) for v in value)))

    out = [":root {"] + lines + ["}", ""]

    # per-language stacks: Latin face first, then the face of the language
    ja = latin + font_stack(fam["ja"], mode)
    zh = latin + font_stack(fam["zhHans"], mode)
    out.append(":lang(ja) { --f-family-ui: %s; }" % quoted(ja, fam["ja"]["generic"]))
    out.append(":lang(zh) { --f-family-ui: %s; }" % quoted(zh, fam["zhHans"]["generic"]))
    out.append("")

    # track colour classes
    for key, steps in tokens["color"]["track"].items():
        k = kebab(key)
        out.append(".tc-%s { %s }" % (k, " ".join("--tc-%s: var(--c-track-%s-%s);" % (kebab(s), k, kebab(s)) for s in steps)))
    out.append("")
    return out


def build_data(tokens):
    """The numbers a script needs to place things: scales and layout."""
    display = tokens["font"]["family"]["display"]
    data = {
        "theme": tokens["meta"]["id"],
        "version": tokens["meta"]["version"],
        "scale": tokens["scale"],
        "layout": tokens["layout"],
        "size": {k: tokens["size"][k] for k in ("trackRow", "trackRowCompact", "noteRow", "lane", "laneCompact")},
        # the faces that are loaded from font files: a page waits for them before it measures or draws text
        "fonts": [{"family": display["bundled"], "weight": item["weight"]} for item in display["files"]],
    }
    return ("/* GENERATED FILE. Do not edit. Source: tokens.json. Generator: tools/build_kit.py */\n"
            "window.UTAI_THEME = " + json.dumps(data, indent=1) + ";\n")


def svg_markup(icon):
    if isinstance(icon, dict):
        return "<path fill-rule='%s' d='%s'/>" % (icon.get("rule", "nonzero"), icon["d"])
    if icon.startswith("<"):
        return icon
    return "<path d='%s'/>" % icon


def build_icons():
    with open(SRC_ICONS, "r", encoding="utf-8") as fh:
        data = json.load(fh)
    grid = data["meta"]["grid"]
    out = ["/* icons: one angular set, drawn as alpha masks and tinted with currentColor */"]
    for name, icon in data["icons"].items():
        svg = "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 %d %d'>%s</svg>" % (grid, grid, svg_markup(icon))
        uri = "data:image/svg+xml," + quote(svg, safe="/:=' ,.-")
        out.append('.ico-%s { --i: url("%s"); }' % (name, uri))
    out.append("")
    return out, len(data["icons"])


COLOR_LITERAL = re.compile(r"#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(")
VAR_USE = re.compile(r"var\(\s*(--[A-Za-z0-9-]+)")
VAR_DEF = re.compile(r"(--[A-Za-z0-9-]+)\s*:")


def check_component_source(text, generated):
    problems = []
    stripped = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    for no, line in enumerate(stripped.splitlines(), 1):
        if COLOR_LITERAL.search(line):
            problems.append("line %d: colour literal: %s" % (no, line.strip()))
    defined = set(VAR_DEF.findall("\n".join(generated))) | set(VAR_DEF.findall(stripped))
    used = set(VAR_USE.findall(stripped))
    for name in sorted(used - defined):
        problems.append("undefined variable: " + name)
    problems.extend(css_rule_problems(text))
    return problems, used, defined


def main(argv):
    mode = "standin"
    if "--fonts" in argv:
        mode = argv[argv.index("--fonts") + 1]
    if mode not in ("standin", "bundled"):
        print("unknown --fonts value: " + mode)
        return 2
    tokens = load_tokens()
    faces, face_problems = display_faces(tokens)
    if face_problems:
        print("font files rejected:")
        for p in face_problems:
            print("  " + p)
        return 1
    variables = build_variables(tokens, mode)
    icons, icon_count = build_icons()
    with open(SRC_CSS, "r", encoding="utf-8") as fh:
        components = fh.read()
    problems, used, defined = check_component_source(components, variables + icons)
    if problems:
        print("component source rejected:")
        for p in problems:
            print("  " + p)
        return 1
    header = [
        "/* GENERATED FILE. Do not edit.",
        "   Source: tokens.json (theme %s %s), src/icons.json, src/kit.components.css" % (tokens["meta"]["id"], tokens["meta"]["version"]),
        "   Generator: tools/build_kit.py --fonts %s */" % mode,
        "",
    ]
    text = "\n".join(header + faces + [""] + variables + icons) + "\n" + components
    OUT.parent.mkdir(parents=True, exist_ok=True)
    with open(OUT, "w", encoding="utf-8", newline="\n") as fh:
        fh.write(text)
    with open(OUT_DATA, "w", encoding="utf-8", newline="\n") as fh:
        fh.write(build_data(tokens))
    names = set(VAR_DEF.findall("\n".join(variables)))
    token_vars = set(v for v in names if not v.startswith("--tc-"))    # --tc-* are set by the track colour classes
    unused = sorted(token_vars - used)
    print("wrote %s: %d theme variables, %d track colour class variables, %d icons, %d font files of the display face, %d bytes" % (
        OUT.name, len(token_vars), len(names - token_vars), icon_count, len(faces), len(text.encode("utf-8"))))
    print("wrote %s" % OUT_DATA.name)
    print("theme variables not read by the component source alone: %d (check_sources.py counts the pages as well)" % len(unused))
    if "--list-unused" in argv:
        for name in unused:
            print("  " + name)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
