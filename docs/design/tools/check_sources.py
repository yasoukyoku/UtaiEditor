"""Static checks over the deliverable text files.

1. Pages and component source: no colour literals outside generated code,
   no native form controls, no emoji, every var(--name) defined, spacing only
   from the spacing scale, no literal letter-spacing, opacity or mix ratio.
2. Strings: every key complete in en, ja and zh and used by its page; in ja
   and zh no ASCII space next to kana or kanji (the house rule asks for a
   no-break space there).
3. Token usage: generated variables that no rule reads, counted strictly.
4. Document: the numbers design-direction.md quotes (ratios, colour
   differences, pair counts, variable counts, colour values) match
   contrast.json, tokens.json and the counts computed here; Appendices A and B
   are the tables contrast.py writes; the comfort table is the one
   comfort_lint.py produced from comfort.json (the runs "v1" and "v2" for the
   two earlier versions, "after" for this one) and reports no failed target
   for this version or for its state screenshots; the table of the states is
   the list in shoot.py, and every number of states or of state screenshots
   the running text quotes is the number there (the dated notes of section 15,
   lines that begin with the name of a tool, are history and are left out).
   Colour values of the earlier versions may only appear between the "earlier"
   markers and in the comfort table. No passage about ghost notes, their
   lyrics or the references names the pointer resting on a note as a way to
   read something (the word "hover"): what is not drawn at a zoom shows when
   the view is zoomed in.
5. Nothing stale: contrast.json is what contrast.py measures from tokens.json
   now; the two runs of this version in comfort.json were measured on the
   tokens.json and the screenshots that are in the folder (their "inputs");
   every screenshot shoot.py lists exists, there is no other, and each is the
   file shots/manifest.json names, rendered from the sources of its page as
   they are now; index.html lists the states of shoot.py.
6. A clean folder: nothing lies in it but what belongs to it. The browser
   profile and the temporary folder of shoot.py (edge-profile, tmp), which
   hold data of the computer they were made on, fail this check, and so does
   any other stray file or folder at the top, and a compiled-code folder in
   tools/. No screenshot carries a text or metadata chunk.
7. Privacy: no absolute local paths, home folders or temporary-folder
   variables (generic rules, built in), in any text file of this folder,
   whatever its place: the document, the data, the pages, the tools, the
   manifest of the screenshots, and what lies in fonts/ beside the font files
   (the candidate sheet, its list and the licence texts). Names and identifier
   schemes that are private to one working environment are not written here:
   they are read from a local text file named by the environment variable
   CHECK_SOURCES_PRIVATE (one pattern per line, "label = regular expression"
   or a bare regular expression, # starts a comment). That file is not part of
   the deliverable.

Usage: python check_sources.py [--unused] [--write-doc]
       --unused     list the variables no rule reads
       --write-doc  replace the generated blocks of the document that this tool
                    writes: the counts and the table of the states
"""
import json
import os
import re
import struct
import sys

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import shoot  # noqa: E402
from tokenlib import ROOT, css_rule_problems, kebab, load_tokens  # noqa: E402

KIT = ROOT / "mockups" / "kit.css"
SRC = ROOT / "src" / "kit.components.css"
DOC = ROOT / "design-direction.md"
PAGES = sorted((ROOT / "mockups").glob("*.html"))
# what belongs to the design folder, at its top
EXPECTED = {"comfort.json", "contrast.json", "design-direction.md", "fonts", "index.html", "mockups", "shots", "src", "tokens.json", "tools"}
TEXT_SUFFIXES = (".md", ".html", ".json", ".css", ".js", ".py", ".txt", ".svg", ".csv", ".tsv", ".log", ".xml", ".yml", ".yaml", ".ini", ".cfg")


def text_files():
    """Every text file of the folder, whatever its place (the working folders of shoot.py are not looked into:
    they fail the check of the folder by being there)."""
    out = []
    for path in sorted(ROOT.rglob("*")):
        if path.is_file() and path.suffix.lower() in TEXT_SUFFIXES and not (set(path.relative_to(ROOT).parts[:1]) & {shoot.PROFILE.name, shoot.TMP.name}):
            out.append(path)
    return out

COLOR = re.compile(r"#[0-9a-fA-F]{6}\b|#[0-9a-fA-F]{3}\b|\brgba?\(|\bhsla?\(")
VAR_USE = re.compile(r"var\(\s*(--[A-Za-z0-9-]+)")
VAR_DEF = re.compile(r"(--[A-Za-z0-9-]+)\s*:")
NATIVE = re.compile(r"<\s*(select|input|textarea|button|progress|meter|option|datalist|details)\b", re.I)
EMOJI = re.compile("[\U0001F000-\U0001FAFF☀-➿️]")
ARROWS = re.compile("[←-⇿]")
CJK = "぀-ヿ㐀-鿿＀-￯"
CJK_SPACE = re.compile("[%s] | (?=[%s])" % (CJK, CJK))
STRING_KEY = re.compile(r'^\s*"([^"]+)":\s*\{(.*)\}\s*,?\s*$')
STRING_VALUE = re.compile(r'\b(en|ja|zh):\s*"((?:[^"\\]|\\.)*)"')

# Generic rules only. The patterns are written so that this file does not match itself.
PRIVACY = [
    ("drive path", re.compile(r"\b[A-Za-z]:[\\/](?![\\/])[A-Za-z0-9_.]")),
    ("posix drive path", re.compile(r"(?<![A-Za-z0-9])/[a-z]/[A-Za-z]")),
    ("home folder", re.compile(r"(?i)\b(users|home)[\\/][a-z0-9_.-]+")),
    ("user folder or temporary folder variable", re.compile("(?i)" + "|".join(["app" + "data", "%te" + "mp%", r"\$te" + "mp", "%user" + "profile%"]))),
]
PRIVATE_ENV = "CHECK_SOURCES_PRIVATE"


def private_patterns():
    """Patterns from the local file named by PRIVATE_ENV; an unset variable means none."""
    name = os.environ.get(PRIVATE_ENV, "")
    if not name:
        return []
    out = []
    with open(name, "r", encoding="utf-8") as fh:
        for number, line in enumerate(fh, 1):
            line = line.strip()
            if not line or line.startswith("#"):
                continue
            label, sep, rx = line.partition(" = ")
            if not sep:
                label, rx = "private pattern %d" % number, line
            out.append((label.strip(), re.compile(rx.strip())))
    return out


def read(path):
    with open(path, "r", encoding="utf-8") as fh:
        return fh.read()


def style_blocks(html):
    return "\n".join(re.findall(r"<style>(.*?)</style>", html, flags=re.S))


def strings_table(html):
    """Return {key: {lang: value}} from the page's STRINGS table (values as written, escapes kept)."""
    start = html.find("var STRINGS = {")
    if start < 0:
        return {}
    end = html.find("\n};", start)
    table = {}
    for line in html[start:end].splitlines():
        m = STRING_KEY.match(line)
        if m:
            table[m.group(1)] = dict(STRING_VALUE.findall(m.group(2)))
    return table


def string_problems(table):
    out = []
    for key, entry in table.items():
        for lang in ("en", "ja", "zh"):
            if lang not in entry:
                out.append("string %s has no %s text" % (key, lang))
        for lang in ("ja", "zh"):
            if CJK_SPACE.search(entry.get(lang, "")):
                out.append("string %s [%s]: ASCII space next to kana or kanji (use U+00A0)" % (key, lang))
    return out


def unused_strings(html, table):
    """Keys of the strings table that nothing on the page refers to."""
    start = html.find("var STRINGS = {")
    end = html.find("};", start)
    rest = html[:start] + html[end:]
    return [key for key in table if ('"%s"' % key) not in rest and ("'%s'" % key) not in rest]


def variable_counts():
    """Count generated theme variables and who reads them. Strict: a variable is read only when a rule uses var(--it)."""
    kit = read(KIT)
    generated = kit.split("/* icons:")[0]
    token_vars = set(v for v in VAR_DEF.findall(generated) if not v.startswith("--tc-"))
    used = set(VAR_USE.findall(read(SRC))) | set(VAR_USE.findall(generated))
    for page in PAGES:
        html = read(page)
        used |= set(VAR_USE.findall(style_blocks(html))) | set(VAR_USE.findall(" ".join(re.findall(r'style="([^"]*)"', html))))
    pointed = set()
    for ref in re.findall(r"\{color\.([A-Za-z0-9_.]+)\}", read(ROOT / "tokens.json")):
        pointed.add("--c-" + "-".join(kebab(p) for p in ref.split(".")))
    unread = token_vars - used
    return {"generated": len(token_vars), "read": len(token_vars & used), "unread": sorted(unread),
            "unreadButReferenced": sorted(unread & pointed), "unreadUnused": sorted(unread - pointed)}


BEGIN, END = "<!-- counts:begin -->", "<!-- counts:end -->"
STATES_BEGIN, STATES_END = "<!-- states:begin -->", "<!-- states:end -->"
SIZE_WORDS = {shoot.BIG: "1600 by 1000", shoot.SMALL: "1280 by 800"}
WINDOWS = (("main-window", "main window"), ("piano-roll-window", "detached piano roll"), ("mixer", "mixer"), ("component-manager", "component manager"))


def states_block():
    """The table of the states for the document, from the list in shoot.py."""
    lines = ["| State | Parameters | Languages | Sizes | Screenshots |", "| --- | --- | --- | --- | ---: |"]
    for name, (_, query, kept) in shoot.STATES.items():
        by_size = {}
        for lang, size in kept:
            by_size.setdefault(size, []).append(lang)
        langs = [", ".join(v) for v in by_size.values()]
        if len(set(langs)) == 1:
            sizes = "both" if len(by_size) == 2 else SIZE_WORDS[next(iter(by_size))]
            lines.append("| `%s` | `%s` | %s | %s | %d |" % (name, query, langs[0], sizes, len(kept)))
        else:
            lines.append("| `%s` | `%s` | %s | %s | %d |" % (name, query, "; ".join(langs), "; ".join(SIZE_WORDS[s] for s in by_size), len(kept)))
    return "\n".join(lines) + "\n"


def style_counts():
    """Text styles a window (CT-12), from comfort.json: for each window the count of its pages and, where a state
    differs, of that state. None when comfort.json holds no such figures."""
    path = ROOT / "comfort.json"
    if not path.exists():
        return None
    data = json.loads(read(path))
    pages, states = data.get("after", {}).get("perShot", {}), data.get("states", {}).get("perShot", {})
    if not pages or any("styles" not in v for v in list(pages.values()) + list(states.values())):
        return None
    parts = []
    for page, words in WINDOWS:
        own = sorted(set(v["styles"] for k, v in pages.items() if k.startswith(page + "-")))
        text = "%s %s" % (words, " to ".join(str(n) for n in ([own[0], own[-1]] if len(own) > 1 else own)))
        other = {}
        for k, v in states.items():
            state = re.sub(r"-(en|ja|zh)-\d+x\d+$", "", k)
            if shoot.page_of(state)[0] == page and v["styles"] not in own:
                other.setdefault(v["styles"], set()).add(state)
        for n in sorted(other):
            text += " (%d in %s)" % (n, ", ".join("`%s`" % s for s in sorted(other[n])))
        parts.append(text)
    return "; ".join(parts)


def counts_block(tables):
    contrast = json.loads(read(ROOT / "contrast.json"))
    v = variable_counts()
    icons = json.loads(read(ROOT / "src" / "icons.json"))
    names = lambda items: ", ".join("`%s`" % n for n in items) if items else "none"
    lines = [
        "- Theme variables generated from the tokens: %d. Read by a component rule, a page rule or a generated class: %d. Not read by any rule: %d." % (
            v["generated"], v["read"], len(v["unread"])),
        "- Unread, but another token points at the value (the generator writes the resolved value into the variable that points at it, and rules read that one). Count: %d. Names: %s." % (
            len(v["unreadButReferenced"]), names(v["unreadButReferenced"])),
        "- Unread and not needed by these pages; kept for the product (states, sizes and layers the mockups do not show). Count: %d. Names: %s." % (
            len(v["unreadUnused"]), names(v["unreadUnused"])),
        "- Icons in the set: %d." % len(icons["icons"]),
        "- Strings: " + ", ".join("%s %d keys" % (name, len(t)) for name, t in tables) + "; every key has en, ja and zh text.",
        "- Measured colour pairs: %d contrast pairs; %d identity colours, %d accent pairs and %d reported neighbour pairs for distinguishability." % (
            len(contrast["pairs"]), len(contrast["distinct"]["identity"]), len(contrast["distinct"]["accents"]), len(contrast["distinct"]["sameFamily"])),
        "- Screenshots: %d of the %d pages (%d languages, %d window sizes) and %d of %d other states, %d in all." % (
            len(shoot.page_jobs()), len(shoot.PAGES), len(shoot.LANGS), len(shoot.SIZES), len(shoot.state_jobs()), len(shoot.STATES),
            len(shoot.page_jobs()) + len(shoot.state_jobs())),
        "- Page checks of every state in every language at both sizes (`shoot.py --lint --states --every`): %d." % len(shoot.state_jobs(every=True)),
    ]
    styles = style_counts()
    if styles:
        limit = load_tokens()["font"]["rules"]["maximumStylesPerWindow"]
        lines.append("- Text styles a window, measured (CT-12, limit %d): %s." % (limit, styles))
    return "\n".join(lines) + "\n"


def doc_checks(tables, write):
    """The numbers the document quotes must be the ones the scripts produced."""
    if not DOC.exists():
        print("skip (missing) " + DOC.name)
        return 0
    text = read(DOC)
    issues = []
    contrast = json.loads(read(ROOT / "contrast.json"))
    pairs, distinct = contrast["pairs"], contrast["distinct"]

    for what, block, (begin, finish) in (("counts block", counts_block(tables), (BEGIN, END)), ("table of the states", states_block(), (STATES_BEGIN, STATES_END))):
        start, end = text.find(begin), text.find(finish)
        if start < 0 or end < start:
            issues.append("markers of the %s not found" % what)
        elif text[start + len(begin):end].strip() != block.strip():
            if write:
                text = text[:start + len(begin)] + "\n" + block + text[end:]
                with open(DOC, "w", encoding="utf-8", newline="\n") as fh:
                    fh.write(text)
                print("updated the %s in %s" % (what, DOC.name))
            else:
                issues.append("the %s is stale (run check_sources.py --write-doc)" % what)
    issues += quoted_state_counts(text) + pointer_words(text)

    ratios = set("%.2f" % p["ratio"] for p in pairs)
    start, end = text.find("<!-- summary:begin -->"), text.find("<!-- summary:end -->")
    if start < 0 or end < start:
        issues.append("contrast summary markers not found")
    else:
        quoted = re.findall(r"(?<![0-9.])[0-9]+\.[0-9]{2}(?![0-9])", text[start:end])
        for number in quoted:
            if number not in ratios:
                issues.append("ratio %s in the contrast summary is not in contrast.json" % number)
        print("contrast summary: %d ratios quoted, all checked against contrast.json" % len(quoted))

    differences = set()
    for row in distinct["identity"]:
        differences |= set("%.1f" % x for x in row["accents"].values()) | {"%.1f" % row["nearestDeltaE"], "%.1f" % row["min"]}
    differences |= set("%.1f" % r["deltaE"] for r in distinct["accents"] + distinct["sameFamily"])
    differences |= {"%.1f" % distinct["threshold"]}
    start, end = text.find("<!-- difference:begin -->"), text.find("<!-- difference:end -->")
    if start < 0 or end < start:
        issues.append("colour difference summary markers not found")
    else:
        quoted = re.findall(r"(?<![0-9.#])[0-9]+\.[0-9](?![0-9])", text[start:end])
        for number in quoted:
            if number not in differences:
                issues.append("difference %s in the colour difference summary is not in contrast.json" % number)
        print("colour difference summary: %d values quoted, all checked against contrast.json" % len(quoted))

    for count in re.findall(r"\(([0-9]+) pairs;", text):
        if int(count) != len(pairs):
            issues.append("document says %s pairs, contrast.json has %d" % (count, len(pairs)))
    import contrast as contrast_tool
    for name, begin, finish, body in (("A", "<!-- contrast:begin -->", "<!-- contrast:end -->", contrast_tool.markdown_pairs(pairs)),
                                      ("B", "<!-- distinct:begin -->", "<!-- distinct:end -->", contrast_tool.markdown_distinct(distinct))):
        start, end = text.find(begin), text.find(finish)
        if start < 0 or end < start:
            issues.append("markers of appendix %s not found" % name)
        elif text[start + len(begin):end].strip() != body.strip():
            issues.append("appendix %s is not the table contrast.py writes from contrast.json (run contrast.py --write-doc)" % name)

    token_hex = set(m.upper()[:7] for m in re.findall(r"#[0-9A-Fa-f]{6,8}\b", read(ROOT / "tokens.json")))
    body = text[:text.find("<!-- contrast:begin -->")]
    # values of the earlier version are allowed only inside marked blocks and in the generated comfort table
    body = re.sub("<!-- earlier:begin -->.*?<!-- earlier:end -->", "", body, flags=re.S)
    body = re.sub("<!-- comfort:start -->.*?<!-- comfort:end -->", "", body, flags=re.S)
    for value in sorted(set(re.findall(r"#[0-9A-F]{6}\b", body))):
        if value not in token_hex:
            issues.append("colour %s in the document is not a value in tokens.json" % value)
    if any(not p["pass"] for p in pairs):
        issues.append("contrast.json has a pair outside its limits")
    if any(not r["pass"] for r in distinct["identity"] + distinct["lanes"] + distinct["accents"]):
        issues.append("contrast.json has a colour difference under the threshold")
    issues += comfort_checks(text)
    print("%s %s: %d issue(s)" % ("ok  " if not issues else "FAIL", DOC.name, len(issues)))
    for item in issues:
        print("     " + item)
    return len(issues)


HISTORY = re.compile(r"^- `[a-z_.]+`")   # a dated note of section 15: the name of a tool, then what changed then


def quoted_state_counts(text):
    """Every number of states and of state screenshots the running text quotes is the number in shoot.py."""
    shots, states = len(shoot.state_jobs()), len(shoot.STATES)
    issues = []
    for number, line in enumerate(text.splitlines(), 1):
        if HISTORY.match(line):
            continue
        for found in re.findall(r"\b(\d+) state screenshots\b", line):
            if int(found) != shots:
                issues.append("line %d says %s state screenshots, shoot.py lists %d" % (number, found, shots))
        for found in re.findall(r"\b(\d+) (?:other )?states\b", line):
            if int(found) != states:
                issues.append("line %d says %s states, shoot.py lists %d" % (number, found, states))
    return issues


POINTER_WORD = re.compile(r"\bhover", re.I)
REFERENCE_WORDS = re.compile(r"ghost (note|lyric)|\bReferences\b|\breference\b|\breferences\b", re.I)


def pointer_words(text, where="the document"):
    """No sentence about the ghost notes or the references names the pointer resting on something ("hover")."""
    issues = []
    for number, line in enumerate(text.splitlines(), 1):
        for sentence in re.split(r"(?<=[.;:]) ", line):
            if POINTER_WORD.search(sentence) and REFERENCE_WORDS.search(sentence):
                issues.append("%s, line %d: a sentence about the references says 'hover': %s" % (where, number, sentence.strip()[:90]))
    return issues


def fresh_checks():
    """Nothing in the folder is older than what it was made from."""
    issues = []
    import comfort_lint
    import contrast as contrast_tool
    tokens = load_tokens()
    saved = json.loads(read(ROOT / "contrast.json"))
    now = json.loads(json.dumps({"pairs": contrast_tool.measure_pairs(tokens), "distinct": contrast_tool.measure_distinct(tokens)}))
    if saved.get("pairs") != now["pairs"] or saved.get("distinct") != now["distinct"]:
        issues.append("contrast.json is not what contrast.py measures from tokens.json now (run contrast.py --write-doc)")
    comfort = json.loads(read(ROOT / "comfort.json")) if (ROOT / "comfort.json").exists() else {}
    for label, states, how in (("after", False, "comfort_lint.py"), ("states", True, "comfort_lint.py --states")):
        if label in comfort and comfort[label].get("inputs") != comfort_lint.inputs_of(ROOT, states):
            issues.append("comfort.json: the run '%s' was not measured on the tokens.json and the screenshots of this folder (run %s, then --write-doc)" % (label, how))

    # the screenshots: the ones shoot.py lists and no other, each the file the manifest names, from the sources as they are
    wanted = {shoot.manifest_key(shoot.shot_path(*job)): job for job in shoot.page_jobs() + shoot.state_jobs()}
    have = set(p.relative_to(shoot.SHOTS).as_posix() for p in shoot.SHOTS.rglob("*.png"))
    manifest = shoot.read_manifest()
    digests = {}
    for key in sorted(set(wanted) | have):
        if key not in have:
            issues.append("screenshot missing: shots/%s (run shoot.py%s)" % (key, " --states" if "/" in key else ""))
        elif key not in wanted:
            issues.append("shots/%s is not a screenshot shoot.py lists" % key)
        elif key not in manifest:
            issues.append("shots/%s is not in shots/manifest.json (render it with shoot.py)" % key)
        else:
            page = wanted[key][0]
            if page not in digests:
                digests[page] = shoot.source_digest(page)
            if manifest[key].get("sha256") != shoot.sha256_of(shoot.SHOTS / key):
                issues.append("shots/%s is not the file shoot.py rendered (shots/manifest.json names another)" % key)
            elif manifest[key].get("sources") != digests[page]:
                issues.append("shots/%s is stale: its page has changed since it was rendered (run shoot.py%s)" % (key, " --states" if "/" in key else ""))
    for key in sorted(set(manifest) - have):
        issues.append("shots/manifest.json names shots/%s, which is not there" % key)

    # index.html lists the states of shoot.py, with the screenshots that are kept
    index = read(ROOT / "index.html")
    listed = {}
    for m in re.finditer(r'^\s*\["([a-z-]+\.[a-z-]+)", "([a-z-]+)", "([^"]*)", "[^"]*", (.*?)\],?\s*$', index, flags=re.M):
        kept = []
        for langs, sizes in re.findall(r"combos\((\[[^\]]*\]|langs), (\[[^\]]*\]|sizes)\)", m.group(4)):
            ls = shoot.LANGS if langs == "langs" else re.findall(r'"(\w+)"', langs)
            ss = shoot.SIZES if sizes == "sizes" else [{"BIG": shoot.BIG, "SMALL": shoot.SMALL}[s] for s in re.findall(r"BIG|SMALL", sizes)]
            kept += shoot.combos(ls, ss)
        listed[m.group(1)] = (m.group(2), m.group(3), kept)
    if list(listed) != list(shoot.STATES) or any(listed[k] != tuple(shoot.STATES[k]) for k in listed):
        differ = sorted(set(listed) ^ set(shoot.STATES)) or [k for k in listed if listed[k] != tuple(shoot.STATES[k])] or ["the order"]
        issues.append("index.html does not list the states of shoot.py: %s" % ", ".join(differ))
    for item in pointer_words(read(ROOT / "tokens.json"), "tokens.json") + pointer_words(index, "index.html"):
        issues.append(item)
    print("%s nothing stale: contrast.json, comfort.json, %d screenshots with their manifest, index.html: %d issue(s)" % ("ok  " if not issues else "FAIL", len(have), len(issues)))
    for item in issues:
        print("     " + item)
    return len(issues)


TEXT_CHUNKS = (b"tEXt", b"zTXt", b"iTXt", b"eXIf", b"tIME")


def png_chunks(path):
    """The chunk types of a PNG file."""
    data = path.read_bytes()
    at, out = 8, []
    while at + 8 <= len(data):
        length, kind = struct.unpack(">I4s", data[at:at + 8])
        out.append(kind)
        at += 12 + length
    return out


def folder_checks():
    """Nothing lies in the folder but what belongs to it."""
    issues = []
    for entry in sorted(ROOT.iterdir()):
        if entry.name in (shoot.PROFILE.name, shoot.TMP.name):
            issues.append("%s is in the folder: it holds data of the computer it was made on and must not stay (shoot.py --clean)" % entry.name)
        elif entry.name not in EXPECTED:
            issues.append("%s does not belong to the design folder" % entry.name)
    for name in sorted(EXPECTED):
        if not (ROOT / name).exists():
            issues.append("%s is missing" % name)
    for stray in sorted(ROOT.rglob("__pycache__")):
        issues.append("%s: compiled code, not part of the folder" % stray.relative_to(ROOT).as_posix())
    images = sorted(ROOT.rglob("*.png"))
    for path in images:
        if set(path.relative_to(ROOT).parts[:1]) & {shoot.PROFILE.name, shoot.TMP.name}:
            continue
        found = [k.decode("ascii") for k in png_chunks(path) if k in TEXT_CHUNKS]
        if found:
            issues.append("%s carries %s" % (path.relative_to(ROOT).as_posix(), ", ".join(sorted(set(found)))))
    print("%s the folder: nothing but what belongs to it, %d images without text or metadata chunks: %d issue(s)" % ("ok  " if not issues else "FAIL", len(images), len(issues)))
    for item in issues:
        print("     " + item)
    return len(issues)


def comfort_checks(text):
    """The comfort table in the document is the one comfort_lint.py produced, and this version passes (pages and states)."""
    path = ROOT / "comfort.json"
    if not path.exists():
        return ["comfort.json is missing (run comfort_lint.py)"]
    import comfort_lint
    data = json.loads(read(path))
    issues = []
    for label in ("v1", "v2", "after", "states"):
        if label not in data:
            issues.append("comfort.json has no '%s' run" % label)
    for label, what in (("after", "this version"), ("states", "a state screenshot of this version")):
        if data.get(label, {}).get("failedTargets"):
            issues.append("comfort.json: %s fails %s" % (what, ", ".join(data[label]["failedTargets"])))
    start, end = text.find("<!-- comfort:start -->"), text.find("<!-- comfort:end -->")
    if start < 0 or end < start:
        issues.append("comfort markers not found")
    elif text[start + len("<!-- comfort:start -->"):end].strip() != comfort_lint.doc_block(data).strip():
        issues.append("the comfort table is stale (run comfort_lint.py --write-doc)")
    return issues


def main(argv):
    problems = 0
    kit = read(KIT)
    defined = set(VAR_DEF.findall(kit))
    tables = []

    for page in PAGES:
        html = read(page)
        css = style_blocks(html)
        inline = " ".join(re.findall(r'style="([^"]*)"', html))
        script = "\n".join(re.findall(r"<script>(.*?)</script>", html, flags=re.S))
        local = set(VAR_DEF.findall(css)) | set(VAR_DEF.findall(inline))
        page_used = set(VAR_USE.findall(css)) | set(VAR_USE.findall(inline))
        issues = []
        for name in sorted(page_used - defined - local):
            issues.append("undefined variable " + name)
        for where, chunk in (("style block", css), ("inline style", inline), ("script", script)):
            for m in COLOR.finditer(chunk):
                issues.append("colour literal in %s: %s" % (where, chunk[max(0, m.start() - 20):m.end() + 12].strip()))
        issues += css_rule_problems(css)
        for m in NATIVE.finditer(html):
            issues.append("native control <%s>" % m.group(1))
        for m in EMOJI.finditer(html):
            issues.append("emoji or pictograph U+%04X" % ord(m.group(0)))
        for m in ARROWS.finditer(html):
            issues.append("arrow character U+%04X (arrows come from the icon set)" % ord(m.group(0)))
        if not re.search(r'<link rel="stylesheet" href="kit\.css">', html):
            issues.append("kit.css is not linked")
        if re.search(r"https?://", re.sub(r"http://www\.w3\.org/[0-9a-z/]+", "", html)):
            issues.append("network URL in page")
        table = strings_table(html)
        if not table:
            issues.append("no strings table found")
        issues += string_problems(table)
        for key in unused_strings(html, table):
            issues.append("string %s is not used on the page" % key)
        tables.append((page.stem, table))
        print("%s %s: %d issue(s), %d string keys" % ("ok  " if not issues else "FAIL", page.name, len(issues), len(table)))
        for item in issues:
            print("     " + item)
        problems += len(issues)

    for item in css_rule_problems(read(SRC)):
        print("FAIL %s: %s" % (SRC.name, item))
        problems += 1

    v = variable_counts()
    print("generated variables: %d, read by a rule: %d, not read: %d (%d of them referenced by another token, %d unused)" % (
        v["generated"], v["read"], len(v["unread"]), len(v["unreadButReferenced"]), len(v["unreadUnused"])))
    if "--unused" in argv:
        for name in v["unread"]:
            print("     %s%s" % (name, "  (referenced by another token)" if name in v["unreadButReferenced"] else ""))

    problems += doc_checks(tables, "--write-doc" in argv)
    problems += fresh_checks()
    problems += folder_checks()

    private = private_patterns()
    rules = PRIVACY + private
    files = text_files()
    print("privacy: %d generic rules, %d private patterns%s, %d text files" % (len(PRIVACY), len(private), "" if private else " (%s is not set)" % PRIVATE_ENV, len(files)))
    for path in files:
        text = read(path)
        hits = []
        for label, rx in rules:
            for m in rx.finditer(text):
                line = text.count("\n", 0, m.start()) + 1
                hits.append("%s at line %d: %s" % (label, line, m.group(0)))
        if hits:
            problems += len(hits)
            print("FAIL privacy %s" % path.relative_to(ROOT).as_posix())
            for h in hits[:12]:
                print("     " + h)
    print("problems: %d" % problems)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
