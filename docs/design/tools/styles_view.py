"""List the text styles of a page as comfort_lint.py counts them (CT-12): face (interface, monospace or display),
size, weight, colour, tracking.

Usage: python styles_view.py <shot name, e.g. main-window-en-1600x1000 or component-manager.high-load-en-1280x800>
The page of that screenshot is probed here, in a browser, inside a session of shoot.py; nothing is left afterwards.
"""
import os
import sys
from collections import defaultdict

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import comfort_lint as cl  # noqa: E402
import comfort_probe  # noqa: E402
import shoot  # noqa: E402
import tokenlib as tl  # noqa: E402


def probe_of(name):
    """The probe data of one screenshot of this design (a page or a state), or None. Called inside a session."""
    states = (shoot.STATE_SHOTS / (name + ".png")).exists()
    label = "view"
    for problem in comfort_probe.run(shoot.ROOT, label, workers=1, states=states, only=name):
        print("probe: " + problem)
    return comfort_probe.load(label, name)


def main(argv):
    return shoot.run_in_session(lambda: view(argv))


def view(argv):
    probe = probe_of(argv[0])
    if not probe:
        print("FAIL no probe data for " + argv[0])
        return 1
    display = tl.load_tokens().get("font", {}).get("family", {}).get("display", {}).get("bundled")
    groups = defaultdict(list)
    for t in probe["texts"]:
        if t["n"] > 0:
            key = (cl.face_of(t["family"], display), t["size"], t["weight"], tl.hex_of(t["fg"][:3]) if t["fg"] else None, t["spaced"])
            groups[key].append(t)
    for key, items in sorted(groups.items(), key=lambda kv: -sum(t["n"] for t in kv[1])):
        print("%-7s %4.0f px  %3d  %s  %-7s %4d chars  e.g. %s" % (key[0], key[1], key[2], key[3], "tracked" if key[4] else "",
              sum(t["n"] for t in items), " | ".join(t["t"][:18] for t in items[:4])))
    print(len(groups), "styles")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
