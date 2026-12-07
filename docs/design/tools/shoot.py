"""Render the mockup pages with headless Microsoft Edge.

For every page, language and window size this runs one command of the shape

  msedge.exe --headless=new --disable-gpu --no-first-run
             --no-default-browser-check --hide-scrollbars --disable-lcd-text
             --user-data-dir=<design>/edge-profile/worker-<n> --window-size=<W>,<H>
             --screenshot=<design>/shots/<page>-<lang>-<W>x<H>.png
             file:///<page path>?lang=<lang>

as an argument list, with a 60 s timeout and TEMP/TMP pointing at <design>/tmp.

The two working folders. The browser needs a profile folder (edge-profile) and writes temporary files (tmp). Both
hold data of the computer they were made on (the browser copies the account of the signed-in user into a new
profile, and its logs name local paths), so neither may ever be left in the design folder. They exist only while
a tool runs: every tool that starts the browser does so inside session(), which removes whatever an interrupted
run left behind before it starts and removes both folders when it ends, also after an error, a timeout or
Ctrl+C (try/finally). A browser that does not answer in time is stopped together with the processes it started,
so that nothing keeps a file of the profile open. A tool that could not remove the folders says so and exits
with status 1; check_sources.py fails while either folder exists. Nothing is kept between two runs: a tool
that needs the text boxes of the page check (pixel_contrast.py, font_check.py) runs that check itself.
One tool at a time: a session keeps the file tmp/session.lock open, and a second tool that finds it in use
stops at once and touches nothing, so two runs can not remove each other's folders.

Pages: the four pages in three languages at two sizes (24 screenshots).
States: with --states, the other states of a page listed in STATES (a page, a
query, and the languages and window sizes it is rendered in), as
<design>/shots/states/<state>-<lang>-<W>x<H>.png. A state whose text does not
depend on the language is rendered in English only; a state that shows a
popover or a tooltip with running text in all three languages; a state whose
layout is tight at the smaller window (a status bar, a popover over the ruler,
the compact hardware panel, a dense reference, a reference whose notes
start close together, a reference whose lyrics do not fit their notes) at
both sizes. A state screenshot that is no longer in
STATES is removed.

What a screenshot was rendered from. shots/manifest.json names, for every screenshot, the SHA-256 of the file and
one digest of the sources of its page (the page, mock.js, sample-project.js, the generated kit.css and
kit.data.js, and the font files in fonts/). check_sources.py compares both with what is in the folder now, so
a screenshot that is older than its sources, or that was replaced, is found.

--disable-lcd-text turns sub-pixel text rendering off, so text is antialiased in
greys only. Review images are then free of colour fringes and can be scaled
without shimmer; comfort_lint.py checks this on the screenshots (CT-13).

Usage:
  python shoot.py                       all pages, languages and sizes
  python shoot.py --page mixer --lang ja --size 1280x800
  python shoot.py --lint                run the in-page layout checks instead
                                        (same command with --dump-dom and &lint=1)
  python shoot.py --states              render the state screenshots (--lint checks them);
                                        --page <state> and --lang narrow the run
  python shoot.py --lint --states --every
                                        check every state in all three languages at both
                                        sizes, also where no screenshot is kept (layout only)
  python shoot.py --workers 1           one browser at a time (the default is 4, each with a
                                        profile of its own)
  python shoot.py --clean               remove edge-profile and tmp, should a run that was
                                        killed from outside have left them
"""
import contextlib
import hashlib
import html
import json
import os
import queue
import re
import shutil
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MOCKUPS = ROOT / "mockups"
SHOTS = ROOT / "shots"
PROFILE = ROOT / "edge-profile"
TMP = ROOT / "tmp"
LOCK = TMP / "session.lock"
MANIFEST = SHOTS / "manifest.json"
WORKERS = 4
TIMEOUT = 60

PAGES = ["main-window", "piano-roll-window", "component-manager", "mixer"]
LANGS = ["en", "ja", "zh"]
SIZES = [(1600, 1000), (1280, 800)]
BIG, SMALL = SIZES


def combos(langs, sizes):
    return [(lang, size) for lang in langs for size in sizes]


# other states of a page: name -> (page, query, [(language, size)]). The name is used like a page name.
STATES = {
    "main-window.tracks-focused": ("main-window", "focus=tracks", combos(["en"], [BIG])),
    "main-window.no-selection": ("main-window", "sel=none", combos(["en"], [BIG])),
    # the References choice of the docked roll: on; on with a dense reference (notes extracted from the piano
    # recording); its popover open
    "main-window.references": ("main-window", "refs=1", combos(["en"], SIZES)),
    "main-window.references-dense": ("main-window", "refs=1&sample=extracted", combos(["en"], SIZES)),
    "main-window.references-open": ("main-window", "refs=open&sample=extracted", combos(["en"], SIZES)),
    # a reference whose notes start close together (sixteenths and thirty-seconds): the start marks of a run
    "main-window.references-fast": ("main-window", "refs=1&sample=fast", combos(["en"], SIZES)),
    # a reference with short notes whose lyrics do not fit them: the lyrics run past their notes
    "main-window.references-short": ("main-window", "refs=1&sample=short-harmony", combos(["en"], SIZES)),
    # hardware readings that are high: a render with the video memory nearly full; every reading of both devices
    "main-window.high-load": ("main-window", "load=high", combos(["en"], SIZES)),
    "main-window.high-load-both": ("main-window", "load=both", combos(["en"], SIZES)),
    # the tooltip of a hardware item of the status bar
    "main-window.hardware-tip": ("main-window", "load=high&tip=hw", combos(LANGS, [SMALL])),
    "piano-roll-window.no-selection": ("piano-roll-window", "sel=none", combos(["en"], [BIG])),
    # the References choice of the detached roll: on (ghost notes with their lyrics); its popover open; the popover
    # with its switch off; with the row of an audio track whose notes were extracted and a track left unchecked;
    # with no other track that has notes; on with a dense reference; on with a reference whose lyrics do not fit
    "piano-roll-window.references": ("piano-roll-window", "refs=1", combos(LANGS, [BIG]) + combos(["en"], [SMALL])),
    "piano-roll-window.references-open": ("piano-roll-window", "refs=open", combos(LANGS, SIZES)),
    "piano-roll-window.references-open-off": ("piano-roll-window", "refs=open-off", combos(LANGS, [BIG])),
    "piano-roll-window.references-extracted": ("piano-roll-window", "refs=open&sample=extracted&uncheck=lead", combos(LANGS, [BIG])),
    "piano-roll-window.references-empty": ("piano-roll-window", "refs=open&sample=solo", combos(LANGS, [BIG])),
    "piano-roll-window.references-dense": ("piano-roll-window", "refs=1&sample=extracted", combos(["en"], SIZES)),
    "piano-roll-window.references-fast": ("piano-roll-window", "refs=1&sample=fast", combos(["en"], SIZES)),
    "piano-roll-window.references-short": ("piano-roll-window", "refs=1&sample=short-lead", combos(["en"], SIZES)),
    "piano-roll-window.high-load": ("piano-roll-window", "load=high", combos(["en"], SIZES)),
    # a pitch control point set where a lyric stands: the lyric moves aside
    "piano-roll-window.moved-plate": ("piano-roll-window", "handle=lyric", combos(["en"], [BIG])),
    "component-manager.high-load": ("component-manager", "load=high", combos(["en"], SIZES)),
    "component-manager.high-load-both": ("component-manager", "load=both", combos(["en"], SIZES)),
}
STATE_SHOTS = SHOTS / "states"


def page_of(name):
    """(page, extra query) for a page name or a state name."""
    return STATES[name][:2] if name in STATES else (name, "")


def page_jobs(pages=None, langs=None, sizes=None):
    """[(page, lang, width, height)] for the screenshots of the four pages."""
    return [(page, lang, width, height) for page in (pages or PAGES) for lang in (langs or LANGS) for width, height in (sizes or SIZES)]


def state_jobs(only_state=None, only_lang=None, only_size=None, every=False):
    """[(state, lang, width, height)] for the state screenshots; with every, each state in all languages at both sizes."""
    return [(name, lang, size[0], size[1]) for name, (_, _, kept) in STATES.items() if not only_state or name == only_state
            for lang, size in (combos(LANGS, SIZES) if every else kept)
            if (not only_lang or lang == only_lang) and (not only_size or size == only_size)]


def shot_path(name, lang, width, height):
    return (STATE_SHOTS if name in STATES else SHOTS) / (shot_name(name, lang, width, height) + ".png")


# ---------------------------------------------------------------- the working folders
_open = 0
_lock = None


def leftovers():
    """The working folders that exist now."""
    return [p for p in (PROFILE, TMP) if p.exists()]


def remove_work(wait=20.0):
    """Remove the browser profile and the temporary folder. A browser that has just ended can hold a file for a
    moment, so this tries again for up to `wait` seconds. True when both folders are gone."""
    deadline = time.monotonic() + wait
    while True:
        for path in leftovers():
            shutil.rmtree(path, ignore_errors=True)
        if not leftovers() or time.monotonic() >= deadline:
            return not leftovers()
        time.sleep(0.25)


@contextlib.contextmanager
def session():
    """Everything that starts the browser runs inside this. The profile and the temporary folder exist only here:
    what an interrupted run left is removed first, and both are removed at the end whatever happens inside.
    Sessions may be nested (a tool that calls another one); the folders go when the outermost one ends."""
    global _open, _lock
    if _open == 0 and LOCK.exists():
        # the lock of a tool that is running can not be removed (it is held open); the lock of a run that was killed can
        try:
            LOCK.unlink()
        except OSError:
            raise SystemExit("FAIL another tool of this folder is running (tmp/session.lock is in use); run one at a time")
    _open += 1
    try:
        if _open == 1:
            if not remove_work():
                raise SystemExit("FAIL could not remove %s before the run; a browser may still be running" % ", ".join(p.name for p in leftovers()))
            TMP.mkdir(parents=True)
            _lock = open(LOCK, "w", encoding="utf-8")
        yield
    finally:
        _open -= 1
        if _open == 0:
            if _lock:
                _lock.close()
                _lock = None
            if not remove_work():
                print("FAIL could not remove %s: it holds data of this computer and must not stay in the design folder (shoot.py --clean)" % ", ".join(p.name for p in leftovers()))


def run_in_session(work):
    """Run work() inside a session and return its exit status; 1 when a working folder could not be removed."""
    status = 1
    try:
        with session():
            status = work()
    finally:
        if leftovers():
            status = 1
    return status


def edge_exe():
    base = os.environ.get("ProgramFiles(x86)") or os.environ.get("ProgramFiles")
    if not base:
        raise SystemExit("ProgramFiles(x86) is not set")
    return base.replace("\\", "/") + "/Microsoft/Edge/Application/msedge.exe"


def child_env():
    env = dict(os.environ)
    env["TEMP"] = str(TMP)
    env["TMP"] = str(TMP)
    return env


def base_args(width, height, slot=0):
    """The arguments of one browser run; `slot` names the profile, so that several browsers can run at once."""
    return [
        edge_exe(),
        "--headless=new",
        "--disable-gpu",
        "--no-first-run",
        "--no-default-browser-check",
        "--hide-scrollbars",
        "--disable-lcd-text",
        "--user-data-dir=" + (PROFILE / ("worker-%d" % slot)).as_posix(),
        "--window-size=%d,%d" % (width, height),
    ]


def stop(proc):
    """Stop a browser that did not end by itself, with every process it started."""
    if os.name == "nt":
        subprocess.run(["taskkill", "/PID", str(proc.pid), "/T", "/F"], capture_output=True)
    proc.kill()
    proc.communicate()


def run_edge(args, timeout=TIMEOUT):
    """Run the browser once, inside a session. Returns (exit status, what it printed); the exit status is None
    when it did not end within `timeout` seconds and was stopped."""
    if not _open:
        raise RuntimeError("the browser is started inside shoot.session() only")
    proc = subprocess.Popen(args, env=child_env(), stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    try:
        out, _ = proc.communicate(timeout=timeout)
        return proc.returncode, out
    except subprocess.TimeoutExpired:
        stop(proc)
        return None, b""
    except BaseException:
        stop(proc)
        raise


def each(fn, jobs, workers=WORKERS):
    """Call fn(slot, *job) for every job, `workers` at a time, each worker with a browser profile of its own.
    Yields the results in the order of the jobs."""
    slots = queue.Queue()
    for slot in range(max(1, workers)):
        slots.put(slot)

    def one(job):
        slot = slots.get()
        try:
            return fn(slot, *job)
        finally:
            slots.put(slot)

    with ThreadPoolExecutor(max_workers=max(1, workers)) as pool:
        for result in pool.map(one, jobs):
            yield result


def page_url(page, lang, size=None):
    page, query = page_of(page)
    url = "file:///" + (MOCKUPS / (page + ".html")).as_posix() + "?lang=" + lang
    if query:
        url += "&" + query
    if size:
        url += "&lint=1&vw=%d&vh=%d" % size
    return url


def shot_name(page, lang, width, height):
    return "%s-%s-%dx%d" % (page, lang, width, height)


# ---------------------------------------------------------------- what a screenshot was rendered from
TEXT_SOURCES = (".html", ".js", ".css", ".json")


def sha256_of(path):
    """SHA-256 of a file. A text source is hashed with its line ends as LF, so that the digest of a page does not
    change when a checkout gives the same text other line ends; every other file is hashed as it is."""
    data = Path(path).read_bytes()
    if Path(path).suffix.lower() in TEXT_SOURCES:
        data = data.replace(b"\r\n", b"\n")
    return hashlib.sha256(data).hexdigest()


def source_files(page):
    """The files a page is drawn from: the page, the scripts, the generated kit and the font files."""
    page = page_of(page)[0]
    names = [page + ".html", "mock.js", "sample-project.js", "kit.css", "kit.data.js"]
    return [MOCKUPS / n for n in names] + sorted((ROOT / "fonts").glob("*.ttf"))


def source_digest(page):
    """One digest of the sources of a page (or of the page of a state)."""
    h = hashlib.sha256()
    for path in source_files(page):
        h.update(("%s %s\n" % (path.relative_to(ROOT).as_posix(), sha256_of(path) if path.exists() else "missing")).encode("utf-8"))
    return h.hexdigest()


def manifest_key(path):
    return Path(path).relative_to(SHOTS).as_posix()


def read_manifest():
    if not MANIFEST.exists():
        return {}
    with open(MANIFEST, "r", encoding="utf-8") as fh:
        return json.load(fh).get("shots", {})


def write_manifest(entries):
    data = {"what": "For each screenshot: the SHA-256 of the file and a digest of the sources of its page at the time it was rendered (tools/shoot.py, source_digest). tools/check_sources.py compares both with the folder.",
            "shots": {k: entries[k] for k in sorted(entries)}}
    with open(MANIFEST, "w", encoding="utf-8", newline="\n") as fh:
        json.dump(data, fh, indent=1, ensure_ascii=False)
        fh.write("\n")


def shoot(slot, page, lang, width, height):
    """Render one screenshot. Returns (ok, the line to print)."""
    out = shot_path(page, lang, width, height)
    if out.exists():
        out.unlink()
    code, _ = run_edge(base_args(width, height, slot) + ["--screenshot=" + out.as_posix(), page_url(page, lang)])
    ok = code is not None and out.exists() and out.stat().st_size > 0
    if not ok and out.exists():
        out.unlink()
    return ok, "%s %s (%d bytes, %s)" % ("ok  " if ok else "FAIL", out.name, out.stat().st_size if ok else 0,
                                         "no answer in %d s, stopped" % TIMEOUT if code is None else "exit %d" % code)


LINT_RE = re.compile(r'<pre id="lint-out"[^>]*>(.*?)</pre>', re.S)


def lint(slot, page, lang, width, height):
    """Run the check built into a page. Returns (number of issues, the lines to print, what the page reported or
    None): its text boxes are data["boxes"], and data["width"] and data["height"] the size it was laid out at."""
    code, dom = run_edge(base_args(width, height, slot) + ["--dump-dom", page_url(page, lang, size=(width, height))])
    dom = dom.decode("utf-8", errors="replace")
    m = LINT_RE.search(dom)
    label = "%s %s %dx%d" % (page, lang, width, height)
    if not m:
        why = "no answer in %d s, stopped" % TIMEOUT if code is None else "exit %d, %d bytes of DOM" % (code, len(dom))
        return 1, ["FAIL %s: no lint output (%s)" % (label, why)], None
    data = json.loads(html.unescape(m.group(1)))
    issues = data["issues"]
    note = "" if (data["width"], data["height"]) == (width, height) else " [viewport %dx%d]" % (data["width"], data["height"])
    extra = ""
    if data.get("rollRows") is not None and page.startswith("main-window"):
        extra = " rollRows=%s%s" % (data["rollRows"], " compact" if data.get("compact") else "")
    if data.get("statusSpare") is not None:
        extra += " statusSpare=%d" % data["statusSpare"]
    if data.get("statusYielded"):
        extra += " statusYielded=%d" % data["statusYielded"]
    lines = ["%s %s: lang=%s texts=%d domUnmeasured=%d issues=%d%s%s" % (
        "ok  " if not issues else "WARN", label, data["htmlLang"], data["texts"], data.get("domUnmeasured", 0), len(issues), extra, note)]
    for item in issues:
        lines.append("     %-18s %s | %s" % (item.get("kind", "?"), item.get("where", "?"), item.get("text", "")))
    return len(issues), lines, data


def text_boxes(jobs=None, workers=WORKERS, quiet=False):
    """Run the page check for every screenshot that is kept (or for `jobs`) and return
    ({shot name: {"width", "height", "boxes"}}, number of page checks that reported nothing).
    Called inside a session; pixel_contrast.py and font_check.py measure these boxes."""
    jobs = page_jobs() + state_jobs() if jobs is None else jobs
    found, failed = {}, 0
    for job, (_, lines, data) in zip(jobs, each(lint, jobs, workers)):
        if data is None:
            failed += 1
            print(lines[0])
            continue
        if not quiet and data["issues"]:
            print("\n".join(lines))
        found[shot_name(*job)] = {"width": data["width"], "height": data["height"], "boxes": data.get("boxes", [])}
    return found, failed


def kept_text_boxes(only=None):
    """The text boxes of every screenshot that is kept (of those whose name contains `only`), from a session of its
    own. Returns (boxes by shot name, True when every page check answered and the working folders are gone)."""
    jobs = [job for job in page_jobs() + state_jobs() if not only or only in shot_name(*job)]
    found = {}

    def work():
        boxes, failed = text_boxes(jobs, quiet=True)
        found.update(boxes)
        return 1 if failed else 0

    return found, run_in_session(work) == 0


def run(argv):
    def option(name):
        return argv[argv.index(name) + 1] if name in argv else None

    pages = [option("--page")] if option("--page") else PAGES
    langs = [option("--lang")] if option("--lang") else LANGS
    sizes = SIZES
    if option("--size"):
        w, h = option("--size").split("x")
        sizes = [(int(w), int(h))]
    workers = int(option("--workers") or WORKERS)
    SHOTS.mkdir(parents=True, exist_ok=True)
    full = not option("--page") and not option("--lang") and not option("--size")
    if "--states" in argv:
        every = "--every" in argv and "--lint" in argv
        only_size = sizes[0] if option("--size") else None
        jobs = state_jobs(option("--page"), option("--lang"), only_size, every)
        STATE_SHOTS.mkdir(parents=True, exist_ok=True)
        if "--lint" not in argv and full:
            # a full run keeps the folder in step with STATES
            wanted = set(shot_name(*job) + ".png" for job in jobs)
            for old in sorted(STATE_SHOTS.glob("*.png")):
                if old.name not in wanted:
                    old.unlink()
                    print("removed %s (no longer a state)" % old.name)
    else:
        jobs = page_jobs(pages, langs, sizes)
    bad = 0
    if not jobs:
        print("FAIL nothing to do for these options")
        bad += 1
    todo = []
    for job in jobs:
        if not (MOCKUPS / (page_of(job[0])[0] + ".html")).exists():
            print("FAIL %s.html is missing" % page_of(job[0])[0])
            bad += 1
        else:
            todo.append(job)
    if "--lint" in argv:
        for issues, lines, _ in each(lint, todo, workers):
            print("\n".join(lines))
            bad += issues
    else:
        entries = read_manifest()
        try:
            for job, (ok, line) in zip(todo, each(shoot, todo, workers)):
                print(line)
                bad += 0 if ok else 1
                out = shot_path(*job)
                entries.pop(manifest_key(out), None)
                if ok:
                    entries[manifest_key(out)] = {"sha256": sha256_of(out), "sources": source_digest(job[0])}
        finally:
            # an entry without its screenshot is dropped; what was rendered so far is recorded
            write_manifest({k: v for k, v in entries.items() if (SHOTS / k).exists()})
    print("done, problems: %d" % bad)
    return 1 if bad else 0


def main(argv):
    if "--clean" in argv:
        if LOCK.exists():
            try:
                LOCK.unlink()
            except OSError:
                print("another tool of this folder is running (tmp/session.lock is in use); nothing removed")
                return 1
        gone = remove_work()
        for path in (PROFILE, TMP):
            print("removed" if not path.exists() else "still present", path.name)
        return 0 if gone else 1
    return run_in_session(lambda: run(argv))


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
