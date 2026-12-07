"""Collect page geometry and text styles for comfort_lint.py.

For every screenshot <page>-<lang>-<W>x<H>.png of a design folder this copies that
design's mockups folder into <this design>/tmp/probe/<label>/mockups, appends
tools/comfort_probe.js to each page there, loads the page in headless Microsoft
Edge with the same arguments as shoot.py plus --dump-dom, and stores the JSON the
script leaves in the page as <this design>/tmp/probe/<label>/<shot>.json.
A design that loads faces from font files keeps them in fonts/ beside mockups/;
those files are copied to the same place beside the copy, so that the copied
pages are measured in the faces the screenshots were drawn in.

The measured design is only read. Everything written goes below tmp/, which exists
only inside a session of shoot.py (shoot.session): comfort_lint.py opens one, probes,
measures and closes it, and nothing of it is left afterwards. The command line of
this file probes and reports; the data are gone when it ends.

Usage:
  python comfort_probe.py                         this design, label "after"
  python comfort_probe.py --design <folder> --label before
"""
import html
import json
import re
import shutil
import sys
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, str(Path(__file__).resolve().parent))
import shoot  # noqa: E402

ROOT = shoot.ROOT
PROBE_JS = Path(__file__).resolve().parent / "comfort_probe.js"
PROBE_RE = re.compile(r'<pre id="comfort-probe"[^>]*>(.*?)</pre>', re.S)
SHOT_RE = re.compile(r"^(.+)-(en|ja|zh)-(\d+)x(\d+)\.png$")


def shots_of(design, states=False):
    """[(shot name, page, lang, width, height)] for the screenshots of a design folder
    (with states: the state screenshots in shots/states, where the page is the state name)."""
    out = []
    folder = Path(design) / "shots"
    for path in sorted((folder / "states" if states else folder).glob("*.png")):
        m = SHOT_RE.match(path.name)
        if m:
            out.append((path.stem, m.group(1), m.group(2), int(m.group(3)), int(m.group(4))))
    return out


def out_dir(label):
    return shoot.TMP / "probe" / label


def prepare(design, label):
    work = out_dir(label)
    pages = work / "mockups"
    if pages.exists():
        shutil.rmtree(pages)
    work.mkdir(parents=True, exist_ok=True)
    shutil.copytree(Path(design) / "mockups", pages)
    shutil.copyfile(PROBE_JS, pages / "comfort_probe.js")
    # the font files the style sheet loads by a path relative to itself (../fonts/<file>); candidates are not copied
    fonts = work / "fonts"
    if fonts.exists():
        shutil.rmtree(fonts)
    if (Path(design) / "fonts").is_dir():
        fonts.mkdir()
        for item in sorted((Path(design) / "fonts").iterdir()):
            if item.is_file():
                shutil.copyfile(item, fonts / item.name)
    for page in pages.glob("*.html"):
        text = page.read_text(encoding="utf-8")
        tag = '<script src="comfort_probe.js"></script>\n'
        text = text.replace("</body>", tag + "</body>") if "</body>" in text else text + tag
        page.write_text(text, encoding="utf-8", newline="\n")
    return pages


def probe_one(slot, pages, label, shot, page, lang, width, height):
    # lint=1 with vw and vh lays the page out at the screenshot size (--dump-dom has a smaller viewport)
    file, query = shoot.page_of(page)
    url = "file:///" + (pages / (file + ".html")).as_posix() + "?lang=%s&lint=1&vw=%d&vh=%d" % (lang, width, height)
    if query:
        url += "&" + query
    # one browser profile per worker (slot), so that several pages can be measured at once
    code, dom = shoot.run_edge(shoot.base_args(width, height, slot) + ["--dump-dom", url], timeout=90)
    dom = dom.decode("utf-8", errors="replace")
    m = PROBE_RE.search(dom)
    if not m:
        return shot, "no probe output (%s, %d bytes of DOM)" % ("no answer in 90 s, stopped" if code is None else "exit %d" % code, len(dom))
    data = json.loads(html.unescape(m.group(1)))
    if (data["width"], data["height"]) != (width, height):
        return shot, "viewport %dx%d instead of %dx%d" % (data["width"], data["height"], width, height)
    data["page"], data["shot"] = page, shot
    with open(out_dir(label) / (shot + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(data, fh, ensure_ascii=False)
    return shot, None


def run(design, label, workers=4, states=False, only=None):
    """Probe every screenshot's page of a design (with only: the screenshot of that name). Returns the list of
    failures. Called inside shoot.session(); the data lie below tmp/ until that session ends."""
    pages = prepare(design, label)
    shots = [s for s in shots_of(design, states) if not only or s[0] == only]
    todo = [s for s in shots if (pages / (shoot.page_of(s[1])[0] + ".html")).exists()]
    missing = [s[0] for s in shots if not (pages / (shoot.page_of(s[1])[0] + ".html")).exists()]
    failures = ["%s: page missing" % name for name in missing]
    jobs = [(pages, label, s[0], s[1], s[2], s[3], s[4]) for s in todo]
    for shot, problem in shoot.each(probe_one, jobs, workers):
        if problem:
            failures.append("%s: %s" % (shot, problem))
    return failures


def load(label, shot):
    path = out_dir(label) / (shot + ".json")
    if not path.exists():
        return None
    with open(path, "r", encoding="utf-8") as fh:
        return json.load(fh)


def main(argv):
    def option(name, default=None):
        return argv[argv.index(name) + 1] if name in argv else default

    design = Path(option("--design", str(ROOT))).resolve()
    label = option("--label", "after")

    def work():
        failures = run(design, label)
        print("probed %d pages for '%s', failures: %d" % (len(shots_of(design)), label, len(failures)))
        for f in failures:
            print("  " + f)
        return 1 if failures else 0

    return shoot.run_in_session(work)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
