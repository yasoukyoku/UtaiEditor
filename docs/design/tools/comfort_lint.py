"""Comfort lint: check the comfort targets CT-01 to CT-15 on screenshots and tokens.

Inputs for a design folder (this one by default):
  shots/<page>-<lang>-<W>x<H>.png   the screenshots (shoot.py)
  mockups/                          the pages, read through comfort_probe.py for geometry and text styles
  tokens.json, tools/shoot.py       token and source checks
Output: a table on stdout and comfort.json in this design folder (one entry per label). An entry names what it
was measured on ("inputs": the SHA-256 of tokens.json and one digest of the screenshots), so that
check_sources.py finds an entry that is older than the tokens or the screenshots, and for each screenshot a
few figures ("perShot"), among them the number of text styles its window uses ("styles", CT-12).
Exit status 1 when a check fails.
The page geometry is collected in a browser, inside a session of shoot.py: the browser profile and the temporary
folder exist only while this tool runs and are removed when it ends, whatever happens (shoot.session).

Usage:
  python comfort_lint.py                                  this design, label "after" (version 3)
  python comfort_lint.py --design <folder> --label v2     another design (only read); the labels "v1" and "v2"
                                                          are the two earlier versions in the table of the document
  python comfort_lint.py --states                         the state screenshots in shots/states, label "states"
  python comfort_lint.py --shots main-window-en           only screenshots whose name contains the text
  python comfort_lint.py --detail                         list every failing screenshot
  python comfort_lint.py --findings <file>                also write every finding of the run (check, screenshot,
                                                          value, detail) to that file as JSON, for looking things up
  python comfort_lint.py --list hot-rectangle             list one check for every screenshot
  python comfort_lint.py --only CT-05 --hot-aspect 16     the hot-spot search for shapes from 1:16 to 16:1
                                                          (reported only; comfort.json is not written)
  python comfort_lint.py --only CT-05 --hot-exhaustive --shots mixer-zh-1280
                                                          the hot-spot search without its bound (reported only;
                                                          two searches a screenshot, each about nine minutes
                                                          at 1280 x 800 and about eighteen at 1600 x 1000)
  python comfort_lint.py --hot-self-test                  check the hot-spot search against plain code (no screenshots)
  python comfort_lint.py --contact-self-test              check the contact count of CT-09 on small made-up images
  python comfort_lint.py --write-doc                      refresh the 'comfort' block in design-direction.md

Every threshold of the lint (version 3). The fifteen targets come from the comfort diagnosis of version 1. Version 2
met them as first written and lost too much of the look; for version 3 the project lead recalibrated the values
marked "v3" below (the version 2 value is given beside each). Everything not marked is as in version 2. One list
of thresholds holds for every window, the detached piano roll included; no window has limits of its own.

  CT-01  large repetitive patterns (over 1% of the window): first-harmonic contrast c1 <= 0.12; Michelson <= 0.15
         when the bright part has a duty of 0.25 or more. v3: when both parts of such a pattern are wide (a
         duty of 0.25 to 0.75, a stripe and not a hairline), its two colours differ by CIEDE2000 <= 3.0 (new:
         a stripe of two hues at equal luminance is a pattern too; the rows of the roll)
         Ghost notes (notes of other tracks shown for reference) are not content of the edited track and are
         measured: every run of them (five or more on one row, each at most 64 px long and at most 64 px apart) is
         held to the limits of a large pattern whatever its size, because one row of a narrow window is already
         over 1% and several runs add up: c1 <= 0.12, Michelson <= 0.15, CIEDE2000 <= 3.0 (ghost-run-*), on the
         screenshots and from the tokens for all eight identity colours on every row. The marks that keep the
         start of a note of a run readable (one free pixel of the row before the note and the left edge of
         the note, layout.references.runStart) are part of what is measured: on the screenshots they are in the
         luminance profile, and from the tokens the first harmonic is taken with them for each of the three
         cases of a run, the worst of which counts: starts runStepMinSpacing px apart or more (marks, the rest
         in mix.ghostBridgeMarked), at every period and every length of note and rest a run allows; starts from
         runStartMinSpacing px to less than that (marks, the rest in the body tone), at every such period; and
         starts closer than runStartMinSpacing px (no marks, the rest in mix.ghostBridge). A mark is one pixel
         wide: like every hairline it is held by c1, and the Michelson and CIEDE2000 limits are taken between
         the two wide parts of a run, the body and what fills the rest
  CT-02  small repetitive patterns (0.1 to 1% of the window, meters, progress bars): c1 <= 0.30; Michelson <= 0.35
         for a bright duty of 0.25 or more; structure in the unlit part of a meter: Michelson <= 0.10
  CT-03  resting empty areas: visible-edge share <= 0.02; largest all-calm square >= 4 tiles of 32 px;
         calm tiles in the main window at 1600 x 1000 >= 0.20
  CT-04  key column. v3: natural keys L* 62 to 75 (was 40 to 55); v3: sharp keys L* <= 25 (new);
         v3: natural against sharp key, displayed Michelson <= 0.90 (was 0.70); v3: the column (label gutter
         included) takes <= 5% of the window (new); v3: mean Y of the keys <= 5.0 times the window mean (was 3.0),
         measured on the keys alone, without the label gutter, so that the gutter does not dilute it;
         key labels >= 4.5:1
  CT-05  v3: brightest rectangle of 0.5% of the window or more <= 5.0 times the window mean (was 3.0), text included.
         v3: fills with Y > 0.85 only inside the hero of a pane (the selected note or the selected clip, where its
         name plate sits): none anywhere else (= 0), at most one such hero in a pane (<= 1), and all of them
         together <= 0.15% of the window (was: no such fill at all)
  CT-06  text >= 4.5:1 (disabled text exempt); APCA magnitude <= 90 for text under 24 px and <= 85 for text of
         24 px and up or bold 16 px and up; primary text >= 75 on every surface it stands on; waveforms and note
         thumbnails on their clip body 3.0 to 3.3:1 for all eight identity colours, for every pair the pages draw
         (wave on body, waveSel on bodySel, inkWave on ink).
         One exception, new with the ghost notes: the lyric of a ghost note (a note of another track shown for
         reference) is reference content, not a control or a label, and is held to a range of its own against the
         body of its ghost note instead of 4.5:1: at least 3.0, and clearly under the 5.26 of a lyric of the
         edited track, so that it stays the quieter of the two: 3.0 to 4.2 on the lit stage of a detached roll,
         3.0 to 5.2 on the docked tray (whose rows are darker; a dimmer ink there would be a fifteenth text style
         in the main window). It is measured apart (ghost-lyric-contrast, ghost-lyric-contrast-tray), on the
         screenshots and from the tokens for all eight identity colours on every row a ghost note can lie on; the
         probe marks these texts by their element (a .ghost-lyric in the grid of a roll that names its ghost
         note), and no other text may use the lower floor. The range holds where the lyric stands on the body of
         its note. A lyric that does not fit its note runs past its end onto the row (a decision of the lead); the
         row is darker than the body, so that part reads at a higher ratio, which is measured apart and held to the
         floor alone (ghost-lyric-contrast-row >= 3.0, on the screenshots and from the tokens for every row).
         The box of a ghost lyric holds the frame of its note, the top and the bottom edge in its two top and two
         bottom rows, which no glyph touches: a colour found in those rows alone is no ground. Nothing else is
         left out. An edge of a ghost note that crosses the rows of the glyphs (a colour of the frame that is
         also found between the frame rows) is a ground and is held to the same floor; the design draws none,
         because a ghost note gives up the side edge a lyric runs over.
         Nothing lies across a ghost lyric: not the lyric of another ghost note, and no note or lyric plate of
         the edited track (ghost-lyric-clash = 0)
  CT-07  token roles on the full signal besides the computed pitch curve and the keyboard focus edge: 0; pixels
         within OKLab 0.06 of the signal <= 0.15% of the window, in <= 2 panes; elements with a blurred light shadow: 0
  CT-08  vivid point marks <= 4 a window; elements at 70% of peak salience or more <= 5; track-lane pixels with
         C*ab >= 25 while a roll is open <= 0.25. v3: the salience rank of the selected note or clip is reported
         and carries no limit (was: among the top 3; see the note on CT-08 below). v3: clip and note bodies
         (the steps body, bodySel, fill, sel) C*ab <= 25.5 (new; version 2 held clip bodies near 7). v3: the body
         of a vocal clip stands further from the track-view ground than the body of an audio clip, CIEDE2000
         difference > 0 (new)
  CT-09  violet pixels touching green, mint or orange: 0; saturated pixels (C*ab >= 40) touching another saturated
         hue (C*ab >= 30, more than 40 degrees away): 0, for thin lines and for shapes of any size; touching
         means the eight neighbours of a pixel. Left out of the two saturated counts: the pixels of text glyphs,
         the pixels of icons, and meters; nothing else (a note, a lyric plate, a rim or a curve that lies inside
         a text box is counted). A pixel is a glyph or icon pixel when it lies within 8 RGB units of the line
         from the ground to the ink colour and holds 10% of ink or more (INK_TOL, INK_MIN). New in this revision:
         the same count with glyphs and icons included, only meters left out: 0 as well
  CT-10  adjacent work areas dE00 4 to 12, none sharing a ground; every work area >= 3 from the frame bars; >= 4
         distinct pane grounds in the main window; no colour over 45% of a page; ground chroma C*ab <= 7.5 on
         canvases and <= 4.0 on frame, desk and chrome grounds. v3: the rows under the follow spot are held to
         the same limits from the tokens: C*ab <= 7.5, and dE00 4 to 12 against the ruler above and the lanes
         below, for natural and sharp rows of the tray (resting and lit) and of the stage (new)
  CT-11  v3: of the chromatic pixels of a window (OKLCH C >= 0.004), <= 70% lie in OKLCH hue 140 to 200 (was
         60%). The denominator is the chromatic pixels, as the diagnosis counted version 1; the share of all
         pixels is reported beside it and carries no limit. Chromatic pixels below L* 20 in one 35 degree hue
         band: <= 40% of the chromatic pixels (the share of all pixels is reported); median L* of the page 15
         to 22. v3: no ground of the palette lies near the chroma floor (OKLCH C between 0.0025 and 0.006), so
         that no share turns on a rounding step (new)
  CT-12  characters at 12 px or less <= 50%; Japanese and Chinese text >= 13 px; text styles <= 14 a window;
         monospace characters <= 20%; style switches along a row <= 2 (mean of a row kind). A design with a
         display face for its readouts (font.family.display) has three faces: a text style is counted by the face
         it is set in (interface, monospace or display), and the characters in the display face count with the
         monospace characters, because the limit is on how much of a window is not set in the interface face
  CT-13  chromatic fringe pixels among text pixels < 5%; shoot.py renders with grayscale antialiasing
  CT-14  follow playback is specified in the tokens: default Page, overlap >= 10%, at most one turn per 2 s,
         one frame per turn, continuous only in the focused pane. v3: the follow spot is specified: it follows
         the selection, changes in one frame, is placed on drop and not while dragging, and moves at most 4
         times a second under key auto-repeat (new)
  CT-15  meter release <= 11.8 dB/s, peak hold 1.5 s, a steady over lamp; only the caret blinks; no animation
         on the pages. New with the hardware usage: its live numbers and bars are specified (motion.usage,
         scale.usage): at most one update a second, no transition, no blinking; a dead band, so that a reading
         that hovers leaves the display still; the warning colour only for memory from a high mark of 80% or more
         and for the load other programs cause from 40% of a device or more, each with a lower mark to clear it,
         never for the load of the application itself; a warning that stays 5 s or more once shown; one update
         in 5 s or more under reduced motion; and a setting that hides the readings

What is measured (colour maths in tokenlib.py; Y is relative luminance; every "displayed"
contrast adds a flare of 0.002 to both luminances):

CT-01, CT-02  Repetitive patterns. Every row and every column is run-length encoded. A stripe chain is
       five or more ground/bar pairs with one ground colour, one dominant bar colour (80% of the bars),
       runs of at most 64 px and a spacing whose coefficient of variation is at most 0.35. Chains are
       grouped into families (ground, bar, period bucket) and the union area of a family decides the
       class: over 1% of the window (CT-01) or 0.1 to 1% (CT-02). For each family the first-harmonic
       contrast c1 = (2/pi) * dY * sin(pi * duty) / mean and the Michelson contrast are computed.
       Text boxes, badges, the notes of the edited track, clips (waveforms), icons, value controls (sliders,
       faders), meters and the key column are masked out: they are content or have their own rule. Ghost notes
       are not masked. Because a ghost note has three colours along a scan line (edge, body, edge), which the
       chain search does not follow, every run of ghost notes is also measured on its own from the page geometry
       (ghost-run-*): the luminance profile along a scan line through the run, free of lyric glyphs, gives the
       first-harmonic contrast at the period of the run, 2 |F1| / F0, with every edge in it and with the mark at
       the start of each note (the free pixel before it and its left edge); the two most common
       colours of that line give the Michelson contrast and the colour difference. Meters
       and progress bars are measured on their centre line: lit segment against gap, and any ladder
       left in the unlit part. For every family over 1% of the window whose bars cover 25 to 75% of the
       period, the CIEDE2000 difference of its two colours is measured as well: luminance contrast does not
       see a stripe of two hues. Hairlines on a ground (a duty under 0.25) are left to c1.
CT-03  Edges: g = max(|dL*| to the right, |dL*| downwards); visible g >= 5, strong g >= 20. A 32 px tile
       is calm when strong <= 0.5% and visible <= 2%. Reported: visible-edge share of every resting empty
       area, side of the largest all-calm square, share of calm tiles.
CT-04  Key column from the pixels of the column (the label gutter, the keys and the gap before the canvas):
       natural key = lightest colour with 10% of the column; sharp key = the colour the tokens name
       (color.pianoRoll.keySharp) when it fills 4% of the column, otherwise the darkest colour with 10% of the
       column; labels from the page; the share of the window the column takes (gutter included). The mean Y
       against the window mean is taken on the keys alone (the rectangle of the key elements, which leaves the
       label gutter out); the detail gives the diluted figure of the whole column beside it.
CT-05  Bright fills: pixels with Y > 0.85 that form a 3 x 3 block (text glyphs replaced by their ground), on
       a surround darker than L* 30. A fill counts as the hero's when its centre lies inside a selected note or
       clip. Hot spots: the brightest rectangle of 0.5% of the window or more against the window mean, on the
       screenshot as it is (text, icons, marks and the key column included; the target names no exemption).
       The search is complete inside its range of shapes: every whole-pixel
       rectangle with sides from 1:8 to 8:1 and an area from A = ceil(0.005 * pixels) up to twice
       that (a larger one splits into two that qualify), at every 1 px position, on a summed-area
       table of the image; see hot_shapes() and brightest_rectangle(). The range of shapes is this
       lint's choice, the target names none: --hot-aspect N reruns the search for 1:N to N:1 and
       only reports. The same search with the text line boxes replaced by their ground is listed
       beside it, to tell fills from text. --hot-self-test compares the list of shapes with a
       brute-force list and, on random small images, the search with its bound against the search
       without it and against a plain summation; --hot-exhaustive runs the search without the bound
       on screenshots.
CT-06  Text: colour from the page, ground = most common pixel colour in the first line box that is not the
       text colour; WCAG ratio
       and APCA Lc. Waveform and thumbnail contrast from the tokens.
CT-07  Signal budget: token roles that resolve to the full signal colour; pixels within OKLab 0.06 of
       it, their share and the panes they fall in; blurred light shadows (glow) on any element.
CT-08  Vivid point marks (painted elements of at most 10 x 10 px, OKLCH C >= 0.10; marks inside a meter
       are not counted, because the target is stated for the state at rest; the control points of a
       hand-drawn pitch segment are drawn hollow, a 1 px outline round a dark centre, and are part of the
       curve, so they are not counted either); a centre-surround
       salience map at half resolution (L* and a*b*, surrounds of 34 and 66 px, Itti normalisation;
       chroma inside neutral text boxes set to zero) with the number of elements at 70% of the peak and
       the rank of the selection; share of track-lane pixels with C*ab >= 25 while a roll is open.
       The salience map is a small model, not an eye: it adds a lightness part and a colour part with equal
       weight, and its 6 px centre favours small saturated points over a pale plate. For version 3 the lead
       decided that the art critique judges whether the hero is obvious at a glance, that the model is a hint
       only, and that the hero plate must not be made garish to satisfy it. The rank of the selection is
       therefore reported for every screenshot, with its share of the peak, and no screenshot fails on it.
       Body chroma and the lead of vocal over audio clips come from the tokens.
CT-09  Contact (8-neighbourhood) of violet pixels with green, mint or orange ones; contact (8-neighbourhood)
       of saturated pixels (C*ab >= 40) with another hue of C*ab >= 30 (hue more than 40 degrees away): once
       for thin lines (at most 2 px across) and once for shapes of any size. Notes, lyric plates, rims and
       curves are inside this check. Three things are left out, pixel by pixel and not as rectangles:
       - glyph pixels: inside the line box of a text (grown by 1 px for the antialiasing), the pixels whose
         colour is the text colour or a blend of it with the ground of the box, that is, within INK_TOL (8) of
         the straight line between the two colours in RGB with an ink share of INK_MIN (0.10) or more. The ground
         is the most common colour of the box that is not the text colour. A row or a column of
         the box that is one colour from edge to edge is a rule or a rim, not a glyph, and stays in the count.
         A design whose shoot.py does not turn sub-pixel text rendering off (version 1) has glyph pixels with a
         coverage of their own in each channel; for such a design the test is made channel by channel (every
         channel between ground and ink), so that its colour fringes are counted by CT-13 and not here as well;
       - icon pixels: the same test inside the rectangle of an icon, for the colours the page draws it in;
       - meters, whole: a meter at rest is an empty well, and the lit zones of a meter stand on one another.
       Until this revision the lint left out every text line box and every element of 20 x 20 px or less as
       whole rectangles. That hid a pitch curve that ended on the lit rim of a lyric plate: both pixels of such
       a contact lie inside the line box of the lyric. As a guard against a mistake of that kind the count is
       repeated with glyphs and icons included ("open-contact", only meters left out) and held to 0 as well;
       its detail gives the contacts inside meters, which no check limits. --contact-self-test runs the count
       on small made-up images: a curve end on a rim inside a lyric box must be found, a coloured glyph on a
       coloured ground must be left out of the first count and found by the second.
CT-10  Pane ground = the background the page declares for the pane when it covers a fifth of the pane
       rectangle, otherwise the most common colour there; CIEDE2000 between adjacent work areas
       and against the frame bars; number of distinct grounds; largest single colour; ground chroma
       by ground family (the probe names the family of every pane): canvases (track view, piano
       roll, lanes, component detail) up to 7.5, frame, desk and chrome grounds up to 4.0.
       The follow spot, from the tokens: color.pane.spot composited over the natural and the sharp row of
       each roll (resting tray, lit tray, stage); chroma of the result, and CIEDE2000 against the ruler and
       the lanes of that roll.
CT-11  Chromatic pixels are the pixels with OKLCH C >= 0.004. Share of the chromatic pixels that lie in OKLCH
       hue 140 to 200; among the chromatic pixels below L* 20, the largest number in one 35 degree band of
       hue, as a share of the chromatic pixels; both also as shares of all pixels (reported); median L*.
       A ground near the chroma floor can flip a share, so the theme keeps its grounds clear of it: every
       large ground is either a bezel grey under C*ab 0.6 or a tinted ground of C*ab 3.3 or more.
CT-12  Type, from the page: characters at 12 px or less, smallest Japanese or Chinese text, number of
       text styles (face, size, weight, colour, tracking), monospace share, style switches per row
       (track header, component row, form row; text runs in reading order). The face of a text is the first
       family of its stack: the display face when it is the family the tokens name (font.family.display),
       monospace when its name says so, otherwise the interface face.
CT-13  Colour fringes: chromatic pixels (OKLCH C > 0.04, hue outside 140 to 200) among the text pixels
       of neutral text; shoot.py must pass --disable-lcd-text.
CT-14, CT-15  Motion is specified in tokens.json (motion.follow, motion.spot, motion.meter, motion.blink) and the
       pages carry no animation. The frame captures the targets ask for need the running application
       and are not part of this lint.
"""
import hashlib
import json
import math
import re
import sys
from collections import Counter
from concurrent.futures import ProcessPoolExecutor
from itertools import accumulate
from operator import add as plus, sub
from pathlib import Path

sys.stdout.reconfigure(encoding="utf-8", errors="replace")
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import comfort_probe  # noqa: E402
import pngtool  # noqa: E402
import shoot  # noqa: E402
import tokenlib as tl  # noqa: E402

ROOT = HERE.parent
OUT_JSON = ROOT / "comfort.json"
DOC = ROOT / "design-direction.md"
FLARE = 0.002
TILE = 32
MIN_PAIRS, MAX_RUN, CV_MAX = 5, 64, 0.35
DEFAULT_SIGNAL = (0x52, 0xFF, 0xC0)
HOT_SHARE, HOT_ASPECT, HOT_LIMIT = 0.005, 8, 5.0
HERO_SHARE = 0.0015        # fills with Y > 0.85 inside the heroes, all together: largest share of the window
HERO_PER_PANE = 1          # heroes with such a fill in one pane
KEY_NATURAL = (62, 75)     # L* of natural keys
KEY_SHARP_MAX = 25.0       # L* of sharp keys
KEY_MICHELSON = 0.90       # natural against sharp key, displayed Michelson
KEY_SHARE = 0.05           # key column, share of the window
KEY_RATIO = 5.0            # mean Y of the key column against the window mean
CHROMA_FLOOR = 0.004       # OKLCH C from which a pixel counts as chromatic (CT-11)
GREEN_SHARE = 0.70         # chromatic pixels in OKLCH hue 140 to 200, share of the chromatic pixels
DARK_BAND_SHARE = 0.40     # chromatic pixels below L* 20 in one 35 degree hue band, share of the chromatic pixels
PATTERN_DE = 3.0           # CIEDE2000 between the two colours of a large repetitive pattern
FLOOR_CLEAR = (0.0025, 0.006)   # no palette ground has an OKLCH C inside this window round the floor
SPOT_DE = (4, 12)          # a row under the follow spot against the ruler and the lanes it can touch
CANVAS_CHROMA = 7.5        # ground chroma of canvases, C*ab
SPOT_UPDATES = 4           # follow spot: updates a second under key auto-repeat, at most
BODY_CHROMA = 25.5         # clip and note bodies, C*ab
GHOST_TEXT = (3.0, 4.2)    # CT-06: the lyric of a ghost note against its body on the lit stage, WCAG ratio (every other text: 4.5 or more)
GHOST_TEXT_TRAY = (3.0, 5.2)   # CT-06: the same on the docked tray, whose rows are darker
GHOST_RUN = (5, 64)        # CT-01: a run of ghost notes: this many or more on one row, each at most this long and this far apart, px
GHOST_RUN_C1, GHOST_RUN_M, GHOST_RUN_DE = 0.12, 0.15, 3.0   # CT-01: a run is held to the limits of a large pattern
GHOST_TEXT_ROW = 3.0       # CT-06: the part of a ghost lyric that runs past its note, against the row: the floor of a ghost lyric
USAGE_UPDATES = 1          # CT-15: hardware usage, updates a second, at most
USAGE_HIGH_MIN = 80        # CT-15: the warning colour of a memory reading starts at this percentage or above
USAGE_OTHER_MIN = 40       # CT-15: the warning colour of a load reading starts when other programs take this much of a device or more
USAGE_DWELL = 5            # CT-15: a warning stays at least this many seconds once it shows
USAGE_REDUCED = 5          # CT-15: under reduced motion, seconds for one update, at least
INK_TOL = 8.0              # CT-09: a glyph or icon pixel lies within this distance (RGB) of the line ground -> ink
INK_MIN = 0.10             # CT-09: and holds at least this share of ink (below it the pixel is ground)

# key: (target, what, limit as text, kind) ; kind tells how to pick the worst value over the screenshots
CHECKS = {
    "large-pattern-c1": ("CT-01", "c1 of patterns over 1% of the window", "<= 0.12", "max"),
    "large-pattern-michelson": ("CT-01", "Michelson of such patterns, bright duty 0.25 or more", "<= 0.15", "max"),
    "large-pattern-de": ("CT-01", "dE00 between the two colours of such patterns, both parts with a duty of 0.25 or more", "<= 3.0", "max"),
    "ghost-run-c1": ("CT-01", "c1 of a run of ghost notes (reference notes), whatever its size", "<= 0.12", "max"),
    "ghost-run-michelson": ("CT-01", "Michelson of such a run, body against what lies between the notes", "<= 0.15", "max"),
    "ghost-run-de": ("CT-01", "dE00 between the two colours of such a run", "<= 3.0", "max"),
    "small-pattern-c1": ("CT-02", "c1 of patterns on 0.1 to 1% of the window, meters, progress", "<= 0.30", "max"),
    "small-pattern-michelson": ("CT-02", "Michelson of such patterns, bright duty 0.25 or more", "<= 0.35", "max"),
    "meter-unlit-michelson": ("CT-02", "structure in the unlit part of a meter, Michelson", "<= 0.10", "max"),
    "rest-visible-edges": ("CT-03", "visible-edge share of resting empty areas", "<= 0.02", "max"),
    "calm-square": ("CT-03", "largest all-calm square, tiles", ">= 4", "min"),
    "calm-tile-share": ("CT-03", "calm tiles, main window 1600 x 1000", ">= 0.20", "min"),
    "key-natural-lstar": ("CT-04", "natural keys L*", "62 to 75", "range"),
    "key-sharp-lstar": ("CT-04", "sharp keys L*", "<= 25", "max"),
    "key-michelson": ("CT-04", "natural against sharp key, Michelson", "<= 0.90", "max"),
    "key-label-contrast": ("CT-04", "key labels, WCAG ratio", ">= 4.5", "min"),
    "key-column-share": ("CT-04", "key column, share of the window", "<= 0.05", "max"),
    "key-column-ratio": ("CT-04", "mean Y of the keys (without the label gutter) against the window mean", "<= 5.0", "max"),
    "bright-fills": ("CT-05", "fills with Y over 0.85 wider than 2 px on a dark surface, outside the hero of a pane", "= 0", "max"),
    "hero-fills-per-pane": ("CT-05", "selected notes or clips with such a fill, most in one pane", "<= 1", "max"),
    "hero-fill-share": ("CT-05", "pixels with Y over 0.85 inside the heroes, share of the window", "<= 0.0015", "max"),
    "hot-rectangle": ("CT-05", "brightest rectangle of 0.5% of the window or more against the window mean, text included", "<= 5.0", "max"),
    "hot-rectangle-fills": ("CT-05", "the same with text replaced by its ground (fills alone)", "<= 5.0", "max"),
    "text-contrast-min": ("CT-06", "lowest text contrast, WCAG ratio (disabled exempt)", ">= 4.5", "min"),
    "text-apca-max": ("CT-06", "strongest text under 24 px, APCA Lc magnitude", "<= 90", "max"),
    "large-text-apca-max": ("CT-06", "strongest text of 24 px or bold 16 px and up, APCA Lc magnitude", "<= 85", "max"),
    "primary-apca-min": ("CT-06", "weakest primary text, APCA Lc magnitude", ">= 75", "min"),
    "wave-contrast": ("CT-06", "waveform or thumbnail on its clip body, WCAG ratio, eight identities, every pair drawn", "3.0 to 3.3", "range"),
    "ghost-lyric-contrast": ("CT-06", "lyric of a ghost note on its body, lit stage, WCAG ratio (reference content, the one exception to 4.5)", "3.0 to 4.2", "range"),
    "ghost-lyric-contrast-tray": ("CT-06", "the same on the docked tray, whose rows are darker", "3.0 to 5.2", "range"),
    "ghost-lyric-contrast-row": ("CT-06", "a ghost lyric where it runs past a short note, on the row (darker than the body, so the ratio is higher) and on any line across it", ">= 3.0", "min"),
    "ghost-lyric-clash": ("CT-06", "ghost lyrics with another ghost lyric, or a note or lyric plate of the edited track, across them", "= 0", "max"),
    "signal-roles": ("CT-07", "token roles on the full signal besides pitch curve and focus edge", "= 0", "max"),
    "signal-pixels": ("CT-07", "pixels within OKLab 0.06 of the signal, share of the window", "<= 0.0015", "max"),
    "signal-pane-groups": ("CT-07", "panes that hold such pixels", "<= 2", "max"),
    "glow": ("CT-07", "elements with a blurred light shadow", "= 0", "max"),
    "vivid-point-marks": ("CT-08", "vivid point marks per window", "<= 4", "max"),
    "near-peak-elements": ("CT-08", "elements at 70% of peak salience or more", "<= 5", "max"),
    "selection-rank": ("CT-08", "salience rank of the selected note or clip (a hint: reported, no limit)", "reported", "max"),
    "lane-chroma-share": ("CT-08", "track-lane pixels with C*ab 25 or more, roll open", "<= 0.25", "max"),
    "body-chroma": ("CT-08", "chroma C*ab of clip and note bodies (body, bodySel, fill, sel)", "<= 25.5", "max"),
    "vocal-over-audio": ("CT-08", "dE00 to the track-view ground, vocal clip body minus audio clip body", "> 0", "min"),
    "violet-contact": ("CT-09", "violet pixels touching green, mint or orange, px", "= 0", "max"),
    "thin-line-contact": ("CT-09", "saturated thin-line pixels touching another saturated hue, px", "= 0", "max"),
    "shape-contact": ("CT-09", "saturated pixels of any shape touching another saturated hue, px", "= 0", "max"),
    "open-contact": ("CT-09", "the same count with text glyphs and icons included (only meters left out), px", "= 0", "max"),
    "adjacent-pane-de": ("CT-10", "dE00 between adjacent work areas", "4 to 12", "range"),
    "shared-ground": ("CT-10", "adjacent work areas that share a ground", "= 0", "max"),
    "frame-de-min": ("CT-10", "smallest dE00 between a work area and a frame bar", ">= 3", "min"),
    "pane-grounds": ("CT-10", "distinct pane grounds in the main window", ">= 4", "min"),
    "largest-colour-share": ("CT-10", "largest share of one colour on a page", "<= 0.45", "max"),
    "canvas-chroma": ("CT-10", "ground chroma C*ab of canvases (track view, roll, lanes, detail)", "<= 7.5", "max"),
    "frame-chroma": ("CT-10", "ground chroma C*ab of frame grounds (bars, empty mixer area)", "<= 4.0", "max"),
    "desk-chrome-chroma": ("CT-10", "ground chroma C*ab of desk and chrome grounds", "<= 4.0", "max"),
    "spot-chroma": ("CT-10", "chroma C*ab of the rows under the follow spot (tokens)", "<= 7.5", "max"),
    "spot-pane-de": ("CT-10", "dE00 between a row under the follow spot and the ruler or the lanes (tokens)", "4 to 12", "range"),
    "green-cyan-share": ("CT-11", "chromatic pixels in OKLCH hue 140 to 200, share of the chromatic pixels", "<= 0.70", "max"),
    "green-cyan-share-all": ("CT-11", "the same pixels as a share of all pixels (reported, no limit)", "reported", "max"),
    "dark-hue-band-share": ("CT-11", "chromatic pixels below L* 20 in one 35 degree hue band, share of the chromatic pixels", "<= 0.40", "max"),
    "dark-hue-band-share-all": ("CT-11", "the same pixels as a share of all pixels (reported, no limit)", "reported", "max"),
    "floor-grounds": ("CT-11", "palette grounds with an OKLCH C near the chroma floor (0.0025 to 0.006)", "= 0", "max"),
    "median-lstar": ("CT-11", "median L* of the page", "15 to 22", "range"),
    "small-char-share": ("CT-12", "characters at 12 px or less", "<= 0.50", "max"),
    "cjk-min-size": ("CT-12", "smallest Japanese or Chinese text, px", ">= 13", "min"),
    "text-styles": ("CT-12", "text styles per window", "<= 14", "max"),
    "mono-share": ("CT-12", "monospace characters (with those in the display face of the readouts, where a design has one)", "<= 0.20", "max"),
    "row-style-switches": ("CT-12", "style switches per row (mean of a row kind)", "<= 2", "max"),
    "fringe-share": ("CT-13", "chromatic fringe pixels among text pixels", "< 0.05", "max"),
    "grayscale-flag": ("CT-13", "shoot.py renders with grayscale antialiasing", "yes", "flag"),
    "follow-spec": ("CT-14", "follow playback specified, default Page", "yes", "flag"),
    "spot-spec": ("CT-14", "follow spot specified: the selection, one frame, placed on drop, at most 4 updates a second", "yes", "flag"),
    "meter-spec": ("CT-15", "meter release 11.8 dB/s or slower, hold 1.5 s", "yes", "flag"),
    "blink-spec": ("CT-15", "only the caret blinks; no animation on the pages", "yes", "flag"),
    "usage-spec": ("CT-15", "hardware usage specified: one update a second at most, no transition, no blinking, a dead band, warnings for memory and for the load of other programs only, a dwell, a way to hide it", "yes", "flag"),
}
RANGES = {"key-natural-lstar": KEY_NATURAL, "wave-contrast": (3.0, 3.3), "adjacent-pane-de": (4, 12), "median-lstar": (15, 22), "spot-pane-de": SPOT_DE,
          "ghost-lyric-contrast": GHOST_TEXT, "ghost-lyric-contrast-tray": GHOST_TEXT_TRAY}


# ---------------------------------------------------------------- image
class Shot:
    """A screenshot as palette indices P[y * w + x] with colour properties per palette entry."""

    def __init__(self, path=None, image=None):
        # image: (width, height, bytes per pixel, rows) instead of a file, for the self-tests
        self.w, self.h, bpp, rows = image or pngtool.decode(str(path))
        index, pal, P = {}, [], []
        for row in rows:
            px = list(zip(row[0::bpp], row[1::bpp], row[2::bpp]))
            for rgb in set(px):
                if rgb not in index:
                    index[rgb] = len(pal)
                    pal.append(rgb)
            P.extend(map(index.__getitem__, px))
        self.P, self.pal, self.index = P, pal, index
        self.count = Counter(P)
        self.Y, self.L, self.A, self.B, self.C, self.okC, self.okH, self.ok = [], [], [], [], [], [], [], []
        for rgb in pal:
            y = tl.luminance(rgb)
            _, a, b = tl.lab(tl.hex_of(rgb))
            ok = tl.oklab(rgb)
            self.Y.append(y)
            self.L.append(tl.lstar_of_y(y))
            self.A.append(a)
            self.B.append(b)
            self.C.append(math.hypot(a, b))
            self.ok.append(ok)
            self.okC.append(math.hypot(ok[1], ok[2]))
            self.okH.append(math.degrees(math.atan2(ok[2], ok[1])) % 360)
        self.n = self.w * self.h
        self.mean_y = sum(self.Y[i] * c for i, c in self.count.items()) / self.n

    def clip(self, r, grow=0):
        x0, y0 = max(0, r[0] - grow), max(0, r[1] - grow)
        x1, y1 = min(self.w, r[0] + r[2] + grow), min(self.h, r[1] + r[3] + grow)
        return x0, y0, max(x0, x1), max(y0, y1)

    def counts(self, r, source=None):
        P = source or self.P
        x0, y0, x1, y1 = self.clip(r)
        c = Counter()
        for y in range(y0, y1):
            c.update(P[y * self.w + x0:y * self.w + x1])
        return c

    def modal(self, r):
        c = self.counts(r)
        return c.most_common(1)[0][0] if c else None

    def ground(self, pane):
        """Ground colour of a pane: the background the page declares for it when that colour covers a fifth
        of the rectangle, otherwise the most common colour (content such as a filled curve can outweigh the ground)."""
        c = self.counts(pane["r"])
        if not c:
            return None
        total = sum(c.values())
        declared = self.index.get(tuple(pane["bg"])) if pane.get("bg") else None
        if declared is not None and c[declared] >= 0.2 * total:
            return declared
        return c.most_common(1)[0][0]

    def hex(self, i):
        return tl.hex_of(self.pal[i])


def fill(buf, w, h, r, value, grow=0):
    x0, y0 = max(0, r[0] - grow), max(0, r[1] - grow)
    x1, y1 = min(w, r[0] + r[2] + grow), min(h, r[1] + r[3] + grow)
    if x1 <= x0:
        return
    for y in range(y0, y1):
        buf[y * w + x0:y * w + x1] = value * (x1 - x0)


def text_boxes(probe):
    for t in probe["texts"]:
        for r in t["r"]:
            yield t, r


def inside(r, x, y):
    return r[0] <= x < r[0] + r[2] and r[1] <= y < r[1] + r[3]


def pane_at(probe, x, y):
    best = None
    for p in probe["panes"]:
        if inside(p["r"], x, y) and (best is None or p["r"][2] * p["r"][3] < best["r"][2] * best["r"][3]):
            best = p
    return best["name"] if best else "other"


def michelson(y1, y2):
    return tl.michelson(y1, y2, FLARE)


def first_harmonic(y_ground, y_bar, duty):
    lg, lb = y_ground + FLARE, y_bar + FLARE
    mean = lg * (1 - duty) + lb * duty
    return (2 / math.pi) * abs(lb - lg) * math.sin(math.pi * duty) / mean


_TURNS = {}


def marked_run_harmonic(y_row, y_bridge, y_body, y_edge, gap, min_period, max_span, max_period=None):
    """The largest first-harmonic contrast 2 |F1| / F0 of a run of ghost notes whose starts are marked.

    One period, from the start of a note: its left edge (1 px, y_edge), the rest of its body (y_body), the bridge
    (y_bridge) and `gap` px of the bare row (y_row) before the next note. Every period from min_period px up to
    max_period (2 * max_span when it is not given) and every split into a note and a rest of at most max_span px
    each is tried.
    Returns (contrast, period, length of the note)."""
    values = [v + FLARE for v in (y_edge, y_body, y_bridge, y_row)]
    worst = (0.0, 0, 0)
    for period in range(max(min_period, gap + 3), (2 * max_span if max_period is None else max_period) + 1):
        if period not in _TURNS:
            acc, cum = 0j, [0j]
            for k in range(period):
                acc += complex(math.cos(2 * math.pi * k / period), -math.sin(2 * math.pi * k / period))
                cum.append(acc)
            _TURNS[period] = cum
        cum = _TURNS[period]
        for note in range(max(2, period - max_span), min(max_span, period - gap) + 1):
            cuts = (0, 1, note, period - gap, period)
            f1 = sum(v * (cum[b] - cum[a]) for v, a, b in zip(values, cuts, cuts[1:]))
            f0 = sum(v * (b - a) for v, a, b in zip(values, cuts, cuts[1:]))
            c1 = 2 * abs(f1) / f0
            if c1 > worst[0]:
                worst = (c1, period, note)
    return worst


# ---------------------------------------------------------------- CT-01, CT-02
def rle(seq):
    cuts = [0] + [i for i, (a, b) in enumerate(zip(seq, seq[1:]), 1) if a != b] + [len(seq)]
    return [(seq[s], s, e - s) for s, e in zip(cuts, cuts[1:])]


def chains(runs):
    """(ground, bar, start, end, gaps, bar lengths) for every stripe chain of one scan line."""
    n = len(runs)
    i = 0
    while i < n - 2 * MIN_PAIRS:
        g = runs[i][0]
        if g < 0 or runs[i][2] > MAX_RUN:
            i += 1
            continue
        j = i
        bars = []
        while (j + 2 < n and runs[j][0] == g and runs[j][2] <= MAX_RUN and runs[j + 1][2] <= MAX_RUN
               and runs[j + 1][0] != g and runs[j + 1][0] >= 0 and runs[j + 2][0] == g and runs[j + 2][2] <= MAX_RUN):
            bars.append(runs[j + 1])
            j += 2
        if len(bars) >= MIN_PAIRS:
            cols = Counter(b[0] for b in bars)
            bar_col, cnt = cols.most_common(1)[0]
            starts = [b[1] for b in bars]
            gaps = [b - a for a, b in zip(starts, starts[1:])]
            mean = sum(gaps) / len(gaps)
            sd = math.sqrt(sum((x - mean) ** 2 for x in gaps) / len(gaps))
            if cnt >= 0.8 * len(bars) and mean > 0 and sd / mean <= CV_MAX:
                yield g, bar_col, runs[i][1], runs[j][1] + runs[j][2], gaps, [b[2] for b in bars]
                i = j
                continue
        i += 1


def bucket(p):
    for lo, hi in ((2, 3.5), (3.5, 4.6), (4.6, 5.6), (5.6, 7.0), (7.0, 10.5), (10.5, 14), (14, 20), (20, 30), (30, 60), (60, 200)):
        if lo <= p < hi:
            return "%g-%g" % (lo, hi)
    return "other"


def stripe_families(shot, probe):
    w, h = shot.w, shot.h
    masked = list(shot.P)
    for _, r in text_boxes(probe):
        fill(masked, w, h, r, [-1], grow=1)
    for r in probe["masks"]:
        fill(masked, w, h, r, [-1])
    fam = {}

    def add(key, orient, fixed, s, e, gaps, lens):
        f = fam.setdefault(key, {"h": [0, 0, 0, 0, 0], "v": [0, 0, 0, 0, 0], "segs": []})
        o = f[orient]
        o[0] += sum(gaps)
        o[1] += len(gaps)
        o[2] += sum(lens)
        o[3] += len(lens)
        o[4] += 1
        f["segs"].append((orient, fixed, s, e))

    prev, prev_found = None, []
    for y in range(h):
        row = masked[y * w:(y + 1) * w]
        if row != prev:
            prev, prev_found = row, list(chains(rle(row)))
        for g, b, s, e, gaps, lens in prev_found:
            add((g, b, bucket(sum(gaps) / len(gaps))), "h", y, s, e, gaps, lens)
    prev, prev_found = None, []
    for x in range(w):
        col = masked[x::w]
        if col != prev:
            prev, prev_found = col, list(chains(rle(col)))
        for g, b, s, e, gaps, lens in prev_found:
            add((g, b, bucket(sum(gaps) / len(gaps))), "v", x, s, e, gaps, lens)

    out = []
    for (g, b, bk), f in fam.items():
        rough = sum(e - s for _, _, s, e in f["segs"])
        if rough < 0.0005 * shot.n or rough < 300:
            continue
        mark = bytearray(shot.n)
        x0, y0, x1, y1 = w, h, 0, 0
        for orient, fixed, s, e in f["segs"]:
            if orient == "h":
                mark[fixed * w + s:fixed * w + e] = b"\x01" * (e - s)
                x0, y0, x1, y1 = min(x0, s), min(y0, fixed), max(x1, e), max(y1, fixed + 1)
            else:
                mark[s * w + fixed:e * w + fixed:w] = b"\x01" * (e - s)
                x0, y0, x1, y1 = min(x0, fixed), min(y0, s), max(x1, fixed + 1), max(y1, e)
        area = mark.count(1)
        hh, vv = f["h"], f["v"]
        ph = hh[0] / hh[1] if hh[1] else None
        pv = vv[0] / vv[1] if vv[1] else None
        lh = hh[2] / hh[3] if hh[3] else None
        lv = vv[2] / vv[3] if vv[3] else None
        if ph and pv and hh[4] > 3 and vv[4] > 3:
            orient, period, duty = "oblique", ph * pv / math.hypot(ph, pv), lh / ph
        elif ph and (not pv or hh[4] >= vv[4]):
            orient, period, duty = "vertical lines", ph, lh / ph
        else:
            orient, period, duty = "horizontal lines", pv, lv / pv
        duty = max(0.0, min(1.0, duty))
        yg, yb = shot.Y[g], shot.Y[b]
        out.append({
            "ground": shot.hex(g), "bar": shot.hex(b), "orientation": orient, "period": round(period, 1), "duty": round(duty, 3),
            "bright_duty": round(duty if yb > yg else 1 - duty, 3), "area": round(area / shot.n, 4), "box": [x0, y0, x1 - x0, y1 - y0],
            "michelson": round(michelson(yg, yb), 3), "c1": round(first_harmonic(yg, yb, duty), 3),
            "de": round(tl.delta_e(shot.hex(g), shot.hex(b)), 2)})
    out.sort(key=lambda r: -r["area"])
    return out


def line_patterns(shot, r, vertical):
    """Periodic structure on the centre line of a meter or progress bar: [(bright Y, Michelson, c1, duty, pairs)]."""
    x0, y0, x1, y1 = shot.clip(r)
    if x1 - x0 < 2 or y1 - y0 < 2:
        return []
    if vertical:
        x = (x0 + x1) // 2
        seq = shot.P[y0 * shot.w + x:y1 * shot.w + x:shot.w]
    else:
        y = (y0 + y1) // 2
        seq = shot.P[y * shot.w + x0:y * shot.w + x1]
    runs = rle(seq)
    pairs = {}
    for a, b in zip(runs, runs[1:]):
        if a[2] > 12 or b[2] > 12:
            continue
        hi, lo = (a, b) if shot.Y[a[0]] >= shot.Y[b[0]] else (b, a)
        pairs.setdefault((hi[0], lo[0]), []).append((hi[2], lo[2]))
    out = []
    for (hi, lo), items in pairs.items():
        if len(items) < 3:
            continue
        lh = sum(i[0] for i in items) / len(items)
        ll = sum(i[1] for i in items) / len(items)
        duty = lh / (lh + ll)
        out.append((shot.Y[hi], michelson(shot.Y[hi], shot.Y[lo]), first_harmonic(shot.Y[lo], shot.Y[hi], duty), duty, len(items)))
    return out


def check_patterns(shot, probe, add):
    fams = stripe_families(shot, probe)
    big = [f for f in fams if f["area"] > 0.01]
    small = [f for f in fams if 0.001 <= f["area"] <= 0.01]

    def describe(f):
        return "%s on %s, %s, period %s px, duty %.2f, %.1f%% of the window, within %s" % (
            f["bar"], f["ground"], f["orientation"], f["period"], f["duty"], 100 * f["area"], tuple(f["box"]))

    for key_c, key_m, group, lim_c, lim_m in (("large-pattern-c1", "large-pattern-michelson", big, 0.12, 0.15),
                                              ("small-pattern-c1", "small-pattern-michelson", small, 0.30, 0.35)):
        worst = max(group, key=lambda f: f["c1"], default=None)
        add(key_c, worst["c1"] if worst else 0.0, (worst["c1"] if worst else 0.0) <= lim_c, describe(worst) if worst else "no such pattern")
        wide = [f for f in group if f["bright_duty"] >= 0.25]
        worst = max(wide, key=lambda f: f["michelson"], default=None)
        add(key_m, worst["michelson"] if worst else 0.0, (worst["michelson"] if worst else 0.0) <= lim_m, describe(worst) if worst else "no such pattern")
    # a stripe of two hues is a pattern even at equal luminance: the two colours of a large pattern stay close.
    # Only stripes count (both parts wide); a hairline on a ground is measured by c1
    worst = max((f for f in big if 0.25 <= f["duty"] <= 0.75), key=lambda f: f["de"], default=None)
    add("large-pattern-de", worst["de"] if worst else 0.0, (worst["de"] if worst else 0.0) <= PATTERN_DE, describe(worst) if worst else "no such pattern")
    lit_c1 = lit_m = unlit = 0.0
    for m in probe["meters"]:
        for y_hi, mich, c1, duty, _ in line_patterns(shot, m["r"], m["vertical"]):
            if y_hi < 0.08:
                unlit = max(unlit, mich)
            else:
                lit_c1 = max(lit_c1, c1)
                if duty >= 0.25:
                    lit_m = max(lit_m, mich)
    for r in probe["progress"]:
        for y_hi, mich, c1, duty, _ in line_patterns(shot, r, r[3] > r[2]):
            lit_c1 = max(lit_c1, c1)
            if duty >= 0.25:
                lit_m = max(lit_m, mich)
    if probe["meters"] or probe["progress"]:
        add("small-pattern-c1", round(lit_c1, 3), lit_c1 <= 0.30, "meter or progress segments")
        add("small-pattern-michelson", round(lit_m, 3), lit_m <= 0.35, "meter or progress segments")
    if probe["meters"]:
        add("meter-unlit-michelson", round(unlit, 3), unlit <= 0.10, "unlit meter ladder")
    return fams


def ghost_runs(probe):
    """Runs of ghost notes: GHOST_RUN[0] or more notes of one track on one row, each at most GHOST_RUN[1] px long and
    at most that far from the next. Returns lists of note rectangles, left to right."""
    need, span = GHOST_RUN
    rows = {}
    for g in probe.get("ghosts", []):
        rows.setdefault((g["r"][1], g["track"]), []).append(g["r"])
    out = []
    for notes in rows.values():
        notes.sort()
        a = 0
        while a < len(notes):
            b = a
            while (b + 1 < len(notes) and notes[b][2] <= span and notes[b + 1][2] <= span
                   and 0 <= notes[b + 1][0] - (notes[b][0] + notes[b][2]) <= span):
                b += 1
            if b - a + 1 >= need:
                out.append(notes[a:b + 1])
            a = b + 1
    return out


def check_ghost_runs(shot, probe, add):
    """Every run of ghost notes as a pattern (CT-01 limits, whatever the size of the run).
    The profile is read on a scan line through the run that no text box and no note of the edited track crosses;
    it spans whole periods, from the start of the first note to the start of the last."""
    if "ghosts" not in probe:
        return
    blocked = [r for _, r in text_boxes(probe)] + list(probe["masks"])
    worst = {"c1": (0.0, "no run of ghost notes"), "m": (0.0, "no run of ghost notes"), "de": (0.0, "no run of ghost notes")}
    for notes in ghost_runs(probe):
        x0, x1 = notes[0][0], notes[-1][0]
        y0, h = notes[0][1], notes[0][3]
        if x1 - x0 < 8 or x0 < 0 or x1 > shot.w:
            continue
        period = (x1 - x0) / (len(notes) - 1)
        # where the start of a note is marked: the pixel before the note and its first pixel, counted from x0
        marks = set()
        for n in notes:
            marks.update((n[0] - 1 - x0, n[0] - x0))
        # scan lines inside the notes (the top and the bottom edge row left out) that nothing else covers
        lines = [y for y in range(y0 + 1, y0 + h - 1)
                 if 0 <= y < shot.h and not any(r[1] <= y < r[1] + r[3] and r[0] < x1 and r[0] + r[2] > x0 for r in blocked)]
        for y in lines[:1] + lines[len(lines) // 2:len(lines) // 2 + 1]:
            seq = shot.P[y * shot.w + x0:y * shot.w + x1]
            # a line that crosses the run once (the playhead with its dark edges) is no part of its pattern: a
            # colour that takes under 2% of the scan line gives way to the colour before it. The marks at the
            # start of each note stay, whatever their share: they repeat with the notes
            rare = set(c for c, n in Counter(seq).items() if n < 0.02 * len(seq))
            for k, c in enumerate(seq):
                if c in rare and k and k not in marks:
                    seq[k] = seq[k - 1]
            lum = [shot.Y[i] + FLARE for i in seq]
            re = sum(v * math.cos(2 * math.pi * k / period) for k, v in enumerate(lum))
            im = sum(v * math.sin(2 * math.pi * k / period) for k, v in enumerate(lum))
            c1 = 2 * math.hypot(re, im) / sum(lum)
            # the two wide parts of the run: the marks, one pixel wide, are hairlines and are held by c1 above
            common = Counter(c for k, c in enumerate(seq) if k not in marks).most_common(2)
            where = "%d notes at (%d, %d), period %.1f px" % (len(notes), x0, y0, period)
            if c1 > worst["c1"][0]:
                worst["c1"] = (c1, where)
            if len(common) == 2:
                (a, na), (b, nb) = common
                mich = michelson(shot.Y[a], shot.Y[b])
                detail = "%s: %s and %s" % (where, shot.hex(a), shot.hex(b))
                if mich > worst["m"][0]:
                    worst["m"] = (mich, detail)
                de = tl.delta_e(shot.hex(a), shot.hex(b))
                if de > worst["de"][0]:
                    worst["de"] = (de, detail)
    add("ghost-run-c1", round(worst["c1"][0], 3), worst["c1"][0] <= GHOST_RUN_C1, worst["c1"][1])
    add("ghost-run-michelson", round(worst["m"][0], 3), worst["m"][0] <= GHOST_RUN_M, worst["m"][1])
    add("ghost-run-de", round(worst["de"][0], 2), worst["de"][0] <= GHOST_RUN_DE, worst["de"][1])


# ---------------------------------------------------------------- CT-03
def edge_maps(shot):
    w, h, P, L = shot.w, shot.h, shot.P, shot.L
    vis, strong = bytearray(shot.n), bytearray(shot.n)
    nxt = [L[i] for i in P[0:w]]
    for y in range(h - 1):
        cur = nxt
        nxt = [L[i] for i in P[(y + 1) * w:(y + 2) * w]]
        g = [max(abs(a - b), abs(a - c)) for a, b, c in zip(cur, cur[1:], nxt)]
        base = y * w
        vis[base:base + w - 1] = bytes([1 if v >= 5.0 else 0 for v in g])
        strong[base:base + w - 1] = bytes([1 if v >= 20.0 else 0 for v in g])
    return vis, strong


def check_edges(shot, probe, add, page, size):
    w, h = shot.w, shot.h
    vis, strong = edge_maps(shot)
    tw, th = w // TILE, h // TILE
    calm = []
    for ty in range(th):
        row = []
        for tx in range(tw):
            sv = ss = 0
            for y in range(ty * TILE, ty * TILE + TILE):
                k0 = y * w + tx * TILE
                sv += vis.count(1, k0, k0 + TILE)
                ss += strong.count(1, k0, k0 + TILE)
            row.append(ss / (TILE * TILE) <= 0.005 and sv / (TILE * TILE) <= 0.02)
        calm.append(row)
    dp = [[0] * (tw + 1) for _ in range(th + 1)]
    best, at = 0, None
    for y in range(th):
        for x in range(tw):
            if calm[y][x]:
                dp[y + 1][x + 1] = 1 + min(dp[y][x + 1], dp[y + 1][x], dp[y][x])
                if dp[y + 1][x + 1] > best:
                    best, at = dp[y + 1][x + 1], ((x - dp[y + 1][x + 1] + 1) * TILE, (y - dp[y + 1][x + 1] + 1) * TILE)
    add("calm-square", best, best >= 4, "%d x %d tiles at %s" % (best, best, at))
    share = sum(sum(r) for r in calm) / (tw * th)
    if page.startswith("main-window") and size == (1600, 1000):
        add("calm-tile-share", round(share, 3), share >= 0.20, "%d of %d tiles" % (sum(sum(r) for r in calm), tw * th))
    worst, where = 0.0, "no resting area on this page"
    for rest in probe["rests"]:
        # the last row and column are left out: their gradient compares with pixels outside the area
        x0, y0, x1, y1 = shot.clip(rest["r"])
        x1, y1 = x1 - 1, y1 - 1
        area = (x1 - x0) * (y1 - y0)
        if area <= 0:
            continue
        sv = sum(vis.count(1, y * w + x0, y * w + x1) for y in range(y0, y1))
        if sv / area >= worst:
            worst, where = sv / area, rest["name"]
    if probe["rests"]:
        add("rest-visible-edges", round(worst, 4), worst <= 0.02, where)
    return {"calm_share": round(share, 3), "calm_square": best}


# ---------------------------------------------------------------- CT-04
def check_keys(shot, probe, add, ctx):
    areas = probe.get("keyAreas") or []
    for n_col, r in enumerate(probe["keys"]):
        c = shot.counts(r)
        total = sum(c.values())
        if not total:
            continue
        wide = [i for i, n in c.items() if n >= 0.10 * total]
        natural = max(wide, key=lambda i: shot.Y[i])
        # the sharp key: the colour the tokens name (color.pianoRoll.keySharp) when it fills 4% of the column;
        # otherwise the darkest colour with 10% of the column. The bed between the keys and the label gutter
        # are not keys
        named = shot.index.get(ctx.get("key_sharp"))
        if named is not None and c.get(named, 0) >= 0.04 * total:
            sharp = named
        else:
            sharp = min(wide, key=lambda i: shot.Y[i])
        ls = shot.L[natural]
        add("key-natural-lstar", round(ls, 1), KEY_NATURAL[0] <= ls <= KEY_NATURAL[1], "natural key %s on %.1f%% of the column" % (shot.hex(natural), 100.0 * c[natural] / total))
        add("key-sharp-lstar", round(shot.L[sharp], 1), shot.L[sharp] <= KEY_SHARP_MAX, "sharp key %s" % shot.hex(sharp))
        m = michelson(shot.Y[natural], shot.Y[sharp])
        add("key-michelson", round(m, 3), m <= KEY_MICHELSON, "%s against %s" % (shot.hex(natural), shot.hex(sharp)))
        share = r[2] * r[3] / shot.n
        add("key-column-share", round(share, 4), share <= KEY_SHARE, "column %d x %d px" % (r[2], r[3]))
        mean = sum(shot.Y[i] * n for i, n in c.items()) / total
        # the keys alone: the rectangle of the key elements, without the label gutter that would dilute the mean
        area = areas[n_col] if n_col < len(areas) and areas[n_col] else r
        ck = shot.counts(area)
        keys_mean = sum(shot.Y[i] * n for i, n in ck.items()) / max(1, sum(ck.values()))
        ratio = keys_mean / shot.mean_y
        add("key-column-ratio", round(ratio, 2), ratio <= KEY_RATIO, "keys %d px wide: mean Y %.4f; whole column %d px wide: mean Y %.4f (%.2f); window mean Y %.4f" % (
            area[2], keys_mean, r[2], mean, mean / shot.mean_y, shot.mean_y))
        worst = None
        for t, box in text_boxes(probe):
            if inside(r, box[0] + box[2] / 2, box[1] + box[3] / 2) and t["fg"]:
                ground = shot.modal(box)
                ratio_t = tl.contrast(tl.hex_of(t["fg"]), shot.hex(ground))
                if worst is None or ratio_t < worst[0]:
                    worst = (ratio_t, "%s on %s '%s'" % (tl.hex_of(t["fg"]), shot.hex(ground), t["t"]))
        if worst:
            add("key-label-contrast", round(worst[0], 2), worst[0] >= 4.5, worst[1])


# ---------------------------------------------------------------- CT-05
def without_text(shot, probe):
    """Palette indices with every text line box replaced by the most common colour of that box."""
    flat = list(shot.P)
    for _, r in text_boxes(probe):
        m = shot.modal(r)
        if m is not None:
            fill(flat, shot.w, shot.h, r, [m])
    return flat


def check_hot(shot, probe, add, flat, aspect=HOT_ASPECT, exhaustive=False):
    w, h = shot.w, shot.h
    # a) bright fills
    hot = set(i for i, y in enumerate(shot.Y) if y > 0.85)
    fills = []
    if hot:
        mask = bytearray(1 if i in hot else 0 for i in flat)
        three = b"\x01\x01\x01"
        cells = {}
        pos = mask.find(three)
        while pos >= 0:
            y, x = divmod(pos, w)
            if x <= w - 3 and y <= h - 3 and mask[pos + w:pos + w + 3] == three and mask[pos + 2 * w:pos + 2 * w + 3] == three:
                cells.setdefault((x // 24, y // 24), []).append((x, y))
            pos = mask.find(three, pos + 1)
        for pts in cells.values():
            xs, ys = [p[0] for p in pts], [p[1] for p in pts]
            box = (min(xs), min(ys), max(xs) - min(xs) + 3, max(ys) - min(ys) + 3)
            ring = shot.counts((box[0] - 4, box[1] - 4, box[2] + 8, box[3] + 8))
            for i in hot:
                ring.pop(i, None)
            around = ring.most_common(1)
            if around and shot.L[around[0][0]] < 30:
                fills.append(box)
    # a fill of that brightness is allowed only inside the hero of a pane (the selected note, or the selected clip
    # with its name plate): at most HERO_PER_PANE such heroes in a pane, and all of them together at most
    # HERO_SHARE of the window
    selected = probe.get("selected") or []

    def hero_of(box):
        cx, cy = box[0] + box[2] / 2, box[1] + box[3] / 2
        for k, s in enumerate(selected):
            if s[0] - 2 <= cx <= s[0] + s[2] + 2 and s[1] - 2 <= cy <= s[1] + s[3] + 2:
                return k
        return None

    stray = [b for b in fills if hero_of(b) is None]
    add("bright-fills", len(stray), not stray, "first at %s" % (stray[0],) if stray else "none outside the heroes")
    heroes = sorted(set(k for k in map(hero_of, fills) if k is not None))
    per_pane = Counter(pane_at(probe, selected[k][0] + 1, selected[k][1] + 1) for k in heroes)
    most = max(per_pane.values(), default=0)
    add("hero-fills-per-pane", most, most <= HERO_PER_PANE, ", ".join("%s %d" % kv for kv in per_pane.items()) or "no fill of that brightness")
    lit = 0
    if hot:
        for k in heroes:
            cnt = shot.counts(selected[k], flat)
            lit += sum(n for i, n in cnt.items() if i in hot)
    add("hero-fill-share", round(lit / shot.n, 5), lit / shot.n <= HERO_SHARE, "%d px in %d selected element(s)" % (lit, len(heroes)))
    # b) brightest rectangle of 0.5% of the window or more: the screenshot as it is, then with text replaced by its ground
    shapes = hot_shapes(shot.n, aspect)
    for key, source in (("hot-rectangle", shot.P), ("hot-rectangle-fills", flat)):
        mean, rect = brightest_rectangle(shot, source, shapes, exhaustive)
        ratio = mean / shot.mean_y
        add(key, round(ratio, 2), ratio <= HOT_LIMIT, "%.3f in rectangle %s, %.3f%% of the window, mean Y %.4f, window mean Y %.4f" % (
            ratio, rect, 100.0 * rect[2] * rect[3] / shot.n, mean, shot.mean_y))


def hot_shapes(n, aspect=HOT_ASPECT, smallest_only=False):
    """The rectangle shapes (width, height) of the hot-spot search in a window of n pixels, A = ceil(HOT_SHARE * n).

    Every whole-pixel rectangle with A <= w * h < 2 A + max(w, h) and 1 / aspect <= w / h <= aspect. That covers
    "a rectangle of 0.5% of the window or more" inside this range of shapes: a rectangle of 2 A + max(w, h) pixels or
    more need not be tried, because cut across its longer side it gives two rectangles of at least A pixels that
    are inside the same range of shapes, and one of the two is at least as bright as the whole.
    The list starts with the smallest rectangles, (w, ceil(A / w)) for every width and (ceil(A / h), h) for every
    height from ceil(sqrt(A / aspect)) to floor(sqrt(A * aspect)); smallest_only stops there. The full list is
    symmetric: with (w, h) it holds (h, w)."""
    area = math.ceil(HOT_SHARE * n)
    lo, hi = math.ceil(math.sqrt(area / aspect)), math.floor(math.sqrt(area * aspect))
    shapes = dict.fromkeys((side, math.ceil(area / side)) for side in range(lo, hi + 1))
    shapes.update(dict.fromkeys((math.ceil(area / side), side) for side in range(lo, hi + 1)))
    if not smallest_only:
        # no side is longer than this: beyond it, side * side / aspect is at least 2 A + side
        longest = math.floor((aspect + math.sqrt(aspect * aspect + 8 * aspect * area)) / 2) + 1
        for rw in range(lo, longest + 1):
            rh = max(math.ceil(area / rw), math.ceil(rw / aspect))
            while rw * rh < 2 * area + max(rw, rh) and rh <= aspect * rw:
                shapes[(rw, rh)] = None
                rh += 1
    return list(shapes)


def brightest_rectangle(shot, flat, shapes=None, exhaustive=False):
    """(mean Y, rectangle) of the brightest rectangle of at least 0.5% of the window in the palette indices 'flat'.

    Every shape of hot_shapes() is tried at every 1 px position, on a summed-area table of the whole image.
    To keep that fast, positions are first bounded in blocks of 4 x 4 px: the sum of a rectangle can not exceed
    the sum of the whole 4 px cells it can touch from any position in its block (Y is never negative). Shapes that
    touch the same number of cells share one pass over the blocks; a block is skipped for a shape when that bound,
    divided by the area of the shape, is not above the best mean found so far, and is evaluated position by
    position otherwise. 'exhaustive' skips nothing; it is there to check the bound (same result, far slower)."""
    w, h, Y = shot.w, shot.h, shot.Y
    S = [[0.0] * (w + 1)]
    for y in range(h):
        cum = list(accumulate(map(Y.__getitem__, flat[y * w:(y + 1) * w]), initial=0.0))
        S.append(list(map(plus, S[-1], cum)))
    best_mean, best_rect = 0.0, None
    shapes = [(rw, rh) for rw, rh in (shapes or hot_shapes(shot.n)) if rw <= w and rh <= h]
    if exhaustive:
        for rw, rh in shapes:
            area = rw * rh
            for y0 in range(h - rh + 1):
                d = list(map(sub, S[y0 + rh], S[y0]))
                m = max(map(sub, d[rw:], d))
                if m / area > best_mean:
                    x0 = next(x for x in range(w - rw + 1) if d[x + rw] - d[x] == m)
                    best_mean, best_rect = m / area, (x0, y0, rw, rh)
        return best_mean, best_rect
    step = 4
    gw, gh = -(-w // step), -(-h // step)
    xs = [min(i * step, w) for i in range(gw + 1)]
    pad_x = max(rw for rw, _ in shapes) // step + 2
    pad_y = max(rh for _, rh in shapes) // step + 2
    coarse = []
    for j in range(gh + 1):
        row = S[min(j * step, h)]
        line = [row[x] for x in xs]
        coarse.append(line + [line[-1]] * pad_x)
    coarse += [coarse[-1]] * pad_y

    def block(i, j, rw, rh, area):
        nonlocal best_mean, best_rect
        for y0 in range(j * step, min(j * step + step, h - rh + 1)):
            a, b = S[y0], S[y0 + rh]
            for x0 in range(i * step, min(i * step + step, w - rw + 1)):
                m = (b[x0 + rw] - b[x0] - a[x0 + rw] + a[x0]) / area
                if m > best_mean:
                    best_mean, best_rect = m, (x0, y0, rw, rh)

    # shapes by the number of whole cells a rectangle can touch from the positions of one block
    groups = {}
    for rw, rh in shapes:
        groups.setdefault((-(-(rw + step - 1) // step), -(-(rh + step - 1) // step)), []).append((rw * rh, rw, rh))
    slack = 1e-9
    for (cw, ch), members in groups.items():
        members.sort()
        least = members[0][0]
        ni = (w - min(m[1] for m in members)) // step + 1
        nj = (h - min(m[2] for m in members)) // step + 1
        bounds = []
        top = (-1.0, 0, 0)
        for j in range(nj):
            d = list(map(sub, coarse[j + ch], coarse[j]))
            ub = list(map(sub, d[cw:cw + ni], d))
            bounds.append(ub)
            m = max(ub)
            if m > top[0]:
                top = (m, ub.index(m), j)
        if top[0] <= best_mean * least - slack:
            continue
        for area, rw, rh in members:
            block(top[1], top[2], rw, rh, area)
        for j, ub in enumerate(bounds):
            if max(ub) > best_mean * least - slack:
                for i, v in enumerate(ub):
                    if v > best_mean * least - slack:
                        for area, rw, rh in members:
                            if v <= best_mean * area - slack:
                                break
                            block(i, j, rw, rh, area)
    return best_mean, best_rect


def hot_self_test(trials=60, seed=7):
    """Check the hot-spot search against plain code; returns the number of failures.

    1. The list of shapes equals a brute-force list of every rectangle that meets the two conditions, and every
       larger rectangle in the range of shapes splits across its longer side into two that qualify.
    2. On random small images, with sides that are not multiples of the block size, the search with the bound
       gives the same mean as the search without it and, for the first third of the images, as a plain
       summation over every position of every shape."""
    import random
    from types import SimpleNamespace
    failures = 0
    for n in (1280 * 800, 1600 * 1000):
        for aspect in (HOT_ASPECT, 2 * HOT_ASPECT):
            area = math.ceil(HOT_SHARE * n)
            top = 4 * int(math.sqrt(aspect * area))

            def qualifies(rw, rh):
                return rw * rh >= area and rw <= aspect * rh and rh <= aspect * rw

            got = set(hot_shapes(n, aspect))
            want, unsplit = set(), 0
            for rw in range(1, top):
                for rh in range(1, top):
                    if not qualifies(rw, rh):
                        continue
                    if rw * rh < 2 * area + max(rw, rh):
                        want.add((rw, rh))
                    else:
                        halves = ((rw // 2, rh), (rw - rw // 2, rh)) if rw >= rh else ((rw, rh // 2), (rw, rh - rh // 2))
                        unsplit += sum(1 for a, b in halves if not qualifies(a, b))
            good = got == want and not unsplit
            failures += not good
            print("%s shapes for %d px, 1:%d to %d:1: %d in the list, %d by brute force, halves that do not qualify: %d" % (
                "ok  " if good else "FAIL", n, aspect, aspect, len(got), len(want), unsplit))
    rng = random.Random(seed)
    worst = 0.0
    for trial in range(trials):
        w, h = rng.randint(37, 90), rng.randint(29, 70)
        Y = [0.0] + [rng.random() ** 3 for _ in range(15)]
        flat = [0] * (w * h)
        for _ in range(rng.randint(1, 12)):
            bw, bh = rng.randint(1, w // 2), rng.randint(1, h // 2)
            bx, by = rng.randint(0, w - bw), rng.randint(0, h - bh)
            colour = rng.randint(1, 15)
            for y in range(by, by + bh):
                for x in range(bx, bx + bw):
                    if trial % 3 != 2 or (x + y) % 3:
                        flat[y * w + x] = colour
        if trial % 3 == 1:
            for i in range(0, w * h, 7):
                flat[i] = rng.randint(0, 15)
        shot = SimpleNamespace(w=w, h=h, n=w * h, Y=Y)
        shapes = hot_shapes(shot.n)
        bounded = brightest_rectangle(shot, flat, shapes)[0]
        results = [brightest_rectangle(shot, flat, shapes, exhaustive=True)[0]]
        if trial < trials // 3:
            plain = 0.0
            for rw, rh in shapes:
                for y0 in range(h - rh + 1):
                    for x0 in range(w - rw + 1):
                        total = sum(Y[i] for y in range(y0, y0 + rh) for i in flat[y * w + x0:y * w + x0 + rw])
                        plain = max(plain, total / (rw * rh))
            results.append(plain)
        worst = max([worst] + [abs(bounded - r) for r in results])
    good = worst < 1e-9
    failures += not good
    print("%s %d random images: largest difference between the search with the bound, the search without it and a plain summation: %.1e" % (
        "ok  " if good else "FAIL", trials, worst))
    print("hot-spot self-test failures: %d" % failures)
    return failures


# ---------------------------------------------------------------- CT-06
def check_text(shot, probe, add, ctx):
    low = None
    small_max = large_max = None
    primary_min = None
    ghost, ghost_row, clashes = [], [], []
    for t in probe["texts"]:
        if not t["fg"] or not t["r"]:
            continue
        # the ground is the most common colour in the first line box that is not the text colour itself
        # (bold or glowing glyphs can cover more of their box than the ground does)
        drawn = t["fg"][:3]

        def frame_and_between(r):
            # the box of a ghost lyric is as high as its note and holds the frame of the note: the colours that form a
            # horizontal run of 4 px or more in its two top or two bottom rows, and the colours between those rows
            x0, y0, x1, y1 = shot.clip(r)
            frame, between = set(), set()
            for y in range(y0, y1):
                line = shot.P[y * shot.w + x0:y * shot.w + x1]
                if y0 + 2 <= y < y1 - 2:
                    between.update(line)
                    continue
                run = 1
                for a, b in zip(line, line[1:]):
                    run = run + 1 if a == b else 1
                    if run >= 4:
                        frame.add(b)
            return frame, between

        def ground_of(r, no_frame=False):
            # no_frame: a colour found in the frame rows alone (the top or the bottom edge of a ghost note, which no
            # glyph touches) is no ground under the text
            frame, between = frame_and_between(r) if no_frame else (set(), set())
            for i, _ in shot.counts(r).most_common(6):
                if max(abs(shot.pal[i][k] - drawn[k]) for k in range(3)) <= 40:
                    continue
                if i in frame and i not in between:
                    continue
                return i
            return None

        box = t["r"][0]
        past = None
        if t.get("ghost") and t.get("body"):
            # a ghost lyric starts on the body of its note and may run past its end: the part on the body is held
            # to the range of a ghost lyric, the part on the row (2 px or more of it) to the floor alone
            end = t["body"][0] + t["body"][2]
            on_body = [box[0], box[1], max(0, min(box[0] + box[2], end) - box[0]), box[3]]
            if box[0] + box[2] - end >= 2:
                past = [end, box[1], box[0] + box[2] - end, box[3]]
            if on_body[2] >= 4:
                box = on_body
        ground = ground_of(box)
        if ground is None:
            continue
        g = shot.pal[ground]
        a = t["fg"][3] * t["alpha"]
        fg = tuple(round(t["fg"][i] * a + g[i] * (1 - a)) for i in range(3))
        ratio = tl.contrast(tl.hex_of(fg), tl.hex_of(g))
        lc = abs(tl.apca(fg, g))
        label = "%s on %s, %g px, '%s'" % (tl.hex_of(fg), tl.hex_of(g), t["size"], t["t"])
        if t.get("ghost"):
            # the one exception to 4.5:1: the lyric of a ghost note has a range of its own and is kept out of the floor of the other texts
            ghost.append((ratio, label, "tray" if t["ghost"] == "tray" else "stage"))
            if t.get("clash"):
                clashes.append(label)
            # past the end of its note a lyric stands on the row, or on the body of the next ghost note, which has
            # the colour of its own and is held by the range above
            row = ground_of(past, no_frame=True) if past else None
            if row is not None and row != ground:
                rg = shot.pal[row]
                rfg = tuple(round(t["fg"][i] * a + rg[i] * (1 - a)) for i in range(3))
                ghost_row.append((tl.contrast(tl.hex_of(rfg), tl.hex_of(rg)), "%s on the row %s, '%s'" % (tl.hex_of(rfg), tl.hex_of(rg), t["t"])))
            # an edge of a ghost note that crosses the lyric: a colour of the frame that is also found between the
            # frame rows. The design draws none (a ghost note gives up the side edge a lyric runs over); one that
            # is there is a ground the glyphs stand on and is held to the floor like the row
            frame, between = frame_and_between(t["r"][0])
            for i in frame & between:
                if i in (ground, row) or max(abs(shot.pal[i][k] - drawn[k]) for k in range(3)) <= 40:
                    continue
                eg = shot.pal[i]
                efg = tuple(round(t["fg"][k] * a + eg[k] * (1 - a)) for k in range(3))
                ghost_row.append((tl.contrast(tl.hex_of(efg), tl.hex_of(eg)), "%s on a line %s across the lyric, '%s'" % (tl.hex_of(efg), tl.hex_of(eg), t["t"])))
            continue
        disabled = t["disabled"] or tuple(t["fg"][:3]) == ctx["disabled"]
        if not disabled and (low is None or ratio < low[0]):
            low = (ratio, label)
        big = t["size"] >= 24 or (t["size"] >= 16 and t["weight"] >= 600)
        if big:
            if large_max is None or lc > large_max[0]:
                large_max = (lc, label)
        elif small_max is None or lc > small_max[0]:
            small_max = (lc, label)
        if tuple(t["fg"][:3]) == ctx["primary"] and a >= 0.999 and (primary_min is None or lc < primary_min[0]):
            primary_min = (lc, label)
    if low:
        add("text-contrast-min", round(low[0], 2), low[0] >= 4.5, low[1])
    if small_max:
        add("text-apca-max", round(small_max[0], 1), small_max[0] <= 90, small_max[1])
    if large_max:
        add("large-text-apca-max", round(large_max[0], 1), large_max[0] <= 85, large_max[1])
    if primary_min:
        add("primary-apca-min", round(primary_min[0], 1), primary_min[0] >= 75, primary_min[1])
    for where, key, limits in (("stage", "ghost-lyric-contrast", GHOST_TEXT), ("tray", "ghost-lyric-contrast-tray", GHOST_TEXT_TRAY)):
        here = [g for g in ghost if g[2] == where]
        for ratio, label, _ in (min(here), max(here)) if here else ():
            add(key, round(ratio, 2), limits[0] <= round(ratio, 2) <= limits[1], "%s (%d ghost lyrics)" % (label, len(here)))
    for ratio, label in (min(ghost_row), max(ghost_row)) if ghost_row else ():
        add("ghost-lyric-contrast-row", round(ratio, 2), round(ratio, 2) >= GHOST_TEXT_ROW, "%s (%d ghost lyrics run past their note)" % (label, len(ghost_row)))
    if ghost:
        add("ghost-lyric-clash", len(clashes), not clashes, clashes[0] if clashes else "%d ghost lyrics, %d of them past the end of their note, nothing across any" % (len(ghost), len(ghost_row)))


# ---------------------------------------------------------------- CT-07
def check_signal(shot, probe, add, ctx):
    sig = tl.oklab(ctx["signal"])
    near = set(i for i, ok in enumerate(shot.ok) if math.dist(ok, sig) < 0.06)
    total = sum(shot.count[i] for i in near)
    share = total / shot.n
    panes = Counter()
    if near:
        for k, i in enumerate(shot.P):
            if i in near:
                y, x = divmod(k, shot.w)
                panes[pane_at(probe, x, y)] += 1
    groups = sorted(((n, name) for name, n in panes.items() if n >= 12), reverse=True)
    add("signal-pixels", round(share, 5), share <= 0.0015, "%d px" % total)
    add("signal-pane-groups", len(groups), len(groups) <= 2, ", ".join("%s %d px" % (name, n) for n, name in groups) or "none")
    glows = []
    for g in probe["glow"]:
        col = g.get("color")
        if col is None or tl.luminance(col[:3]) > 0.05:
            glows.append(g["c"])
    add("glow", len(glows), not glows, "; ".join(sorted(set(glows))[:4]) or "none")


# ---------------------------------------------------------------- CT-08
def box_mean(integral, w, h, r):
    """Mean over a (2r+1) square window clipped at the borders, from an integral image given as rows."""
    x0 = [max(0, x - r) for x in range(w)]
    x1 = [min(w, x + r + 1) for x in range(w)]
    inv = [1.0 / (b - a) for a, b in zip(x0, x1)]
    out = []
    for y in range(h):
        y0, y1 = max(0, y - r), min(h, y + r + 1)
        d = [b - a for a, b in zip(integral[y0], integral[y1])]
        k = 1.0 / (y1 - y0)
        out.append([(d[b] - d[a]) * i * k for a, b, i in zip(x0, x1, inv)])
    return out


def integral_of(rows):
    out = [[0.0] * (len(rows[0]) + 1)]
    for row in rows:
        cum = list(accumulate(row, initial=0.0))
        out.append([a + b for a, b in zip(out[-1], cum)])
    return out


def normalise(m, w, h, block=16):
    mx = max(max(row) for row in m) or 1.0
    peaks = []
    for by in range(0, h, block):
        for bx in range(0, w, block):
            peaks.append(max(max(row[bx:bx + block]) for row in m[by:by + block]) / mx)
    peaks.sort()
    others = peaks[:-1]
    mean_other = sum(others) / len(others) if others else 0.0
    k = (1.0 - mean_other) ** 2 / mx
    return [[v * k for v in row] for row in m]


def salience(shot, probe):
    w, h, P = shot.w, shot.h, shot.P
    w2, h2 = w // 2, h // 2
    # chroma is ignored inside the line boxes of neutral text (removes renderer colour fringes)
    plain = list(P)
    grey = len(shot.pal)
    for t, r in text_boxes(probe):
        if t["fg"]:
            _, c, _ = tl.lch_ab(tl.hex_of(t["fg"]))
            if c < 12:
                fill(plain, w, h, r, [grey])
    L, A, B = shot.L, shot.A + [0.0], shot.B + [0.0]
    Lh, Ah, Bh = [], [], []
    for y in range(h2):
        r0, r1 = P[2 * y * w:2 * y * w + 2 * w2], P[(2 * y + 1) * w:(2 * y + 1) * w + 2 * w2]
        Lh.append([(L[a] + L[b] + L[c] + L[d]) / 4 for a, b, c, d in zip(r0[0::2], r0[1::2], r1[0::2], r1[1::2])])
        q0, q1 = plain[2 * y * w:2 * y * w + 2 * w2], plain[(2 * y + 1) * w:(2 * y + 1) * w + 2 * w2]
        quad = list(zip(q0[0::2], q0[1::2], q1[0::2], q1[1::2]))
        Ah.append([(A[a] + A[b] + A[c] + A[d]) / 4 for a, b, c, d in quad])
        Bh.append([(B[a] + B[b] + B[c] + B[d]) / 4 for a, b, c, d in quad])
    ints = [integral_of(p) for p in (Lh, Ah, Bh)]
    centre = [box_mean(i, w2, h2, 1) for i in ints]
    S = [[0.0] * w2 for _ in range(h2)]
    for r in (8, 16):
        sur = [box_mean(i, w2, h2, r) for i in ints]
        inten = [[abs(a - b) for a, b in zip(ra, rb)] for ra, rb in zip(centre[0], sur[0])]
        col = [[math.hypot(a - b, c - d) for a, b, c, d in zip(ra, rb, rc, rd)] for ra, rb, rc, rd in zip(centre[1], sur[1], centre[2], sur[2])]
        for m in (inten, col):
            nm = normalise(m, w2, h2)
            S = [[a + b for a, b in zip(ra, rb)] for ra, rb in zip(S, nm)]
    return S, w2, h2


def salient_groups(S):
    """Elements of a salience map: connected areas at half of its peak or more, merged when 10 px or less apart; strongest first."""
    mx = max(max(row) for row in S) or 1.0
    cut = 0.5 * mx
    todo = set()
    for y, row in enumerate(S):
        for x, v in enumerate(row):
            if v >= cut:
                todo.add((x, y))
    objs = []
    while todo:
        start = todo.pop()
        stack, pix = [start], [start]
        while stack:
            x, y = stack.pop()
            for dy in (-1, 0, 1):
                for dx in (-1, 0, 1):
                    q = (x + dx, y + dy)
                    if q in todo:
                        todo.discard(q)
                        stack.append(q)
                        pix.append(q)
        if len(pix) < 2:
            continue
        xs, ys = [p[0] for p in pix], [p[1] for p in pix]
        objs.append({"peak": max(S[y][x] for x, y in pix) / mx, "box": [2 * min(xs), 2 * min(ys), 2 * max(xs) + 2, 2 * max(ys) + 2]})
    objs.sort(key=lambda o: -o["peak"])
    groups = []
    for o in objs:
        x0, y0, x1, y1 = o["box"]
        for g in groups:
            gx0, gy0, gx1, gy1 = g["box"]
            if x0 <= gx1 + 10 and x1 >= gx0 - 10 and y0 <= gy1 + 10 and y1 >= gy0 - 10:
                g["box"] = [min(gx0, x0), min(gy0, y0), max(gx1, x1), max(gy1, y1)]
                g["peak"] = max(g["peak"], o["peak"])
                break
        else:
            groups.append({"box": [x0, y0, x1, y1], "peak": o["peak"]})
    groups.sort(key=lambda g: -g["peak"])
    return groups


def selection_rank(groups, selected):
    """Rank (from 1) of the first element that touches a selected note or clip; None when no element does."""
    for i, g in enumerate(groups, 1):
        b = g["box"]
        if any(b[0] <= s[0] + s[2] + 4 and b[2] >= s[0] - 4 and b[1] <= s[1] + s[3] + 4 and b[3] >= s[1] - 4 for s in selected):
            return i
    return None


def check_salience(shot, probe, add):
    S, w2, h2 = salience(shot, probe)
    groups = salient_groups(S)
    top = [g for g in groups if g["peak"] >= 0.7]

    def where(g):
        b = g["box"]
        return "%s at (%d, %d) %.2f" % (pane_at(probe, (b[0] + b[2]) / 2, (b[1] + b[3]) / 2), b[0], b[1], g["peak"])

    add("near-peak-elements", len(top), len(top) <= 5, "; ".join(where(g) for g in top[:8]))
    if probe["selected"]:
        # version 3 reports the rank as a hint and holds no limit on it (see the note on CT-08 at the top)
        rank = selection_rank(groups, probe["selected"])
        peak = max((g["peak"] for g in groups if selection_rank([g], probe["selected"])), default=0.0)
        add("selection-rank", rank if rank else 99, True, "selection at %.2f of the peak; top elements: %s" % (peak, "; ".join(where(g) for g in groups[:4])))
    return [{"box": g["box"], "peak": round(g["peak"], 3)} for g in groups[:12]]


def check_marks(shot, probe, add):
    vivid = []
    for m in probe["marks"]:
        x, y = m["at"]
        if not (0 <= x < shot.w and 0 <= y < shot.h):
            continue
        if any(inside(mt["r"], x, y) for mt in probe["meters"]):
            continue    # a meter is empty at rest; its reading mark belongs to the live signal
        if tl.oklch(m["bg"])[1] >= 0.10:
            vivid.append("%s %s" % (m["c"].split()[-1] if m["c"] else "mark", tl.hex_of(m["bg"])))
    add("vivid-point-marks", len(vivid), len(vivid) <= 4, ", ".join(vivid[:10]) or "none")
    if probe["rollOpen"] and probe["lanesBox"]:
        c = shot.counts(probe["lanesBox"][0])
        total = sum(c.values())
        sat = sum(n for i, n in c.items() if shot.C[i] >= 25)
        add("lane-chroma-share", round(sat / total, 3), sat / total <= 0.25, "%d of %d px" % (sat, total))


# ---------------------------------------------------------------- CT-09
def hue_class(shot, i, sig):
    c, h = shot.okC[i], shot.okH[i]
    if math.dist(shot.ok[i], sig) < 0.06:
        return "mint"
    if c >= 0.10 and (h >= 346 or h < 16):
        return "pink"
    if c >= 0.08 and 275 <= h <= 305:
        return "violet"
    if c >= 0.06 and 150 <= h <= 180:
        return "green"
    if c >= 0.10 and 60 <= h <= 95:
        return "amber"
    if c >= 0.09 and 225 <= h <= 255:
        return "blue"
    if c >= 0.09 and 40 <= h < 60:
        return "orange"
    return None


def check_contact(shot, probe, add, ctx):
    w, h, P = shot.w, shot.h, shot.P
    sig = tl.oklab(DEFAULT_SIGNAL)
    cls = [hue_class(shot, i, sig) for i in range(len(shot.pal))]
    violet = set(i for i, c in enumerate(cls) if c == "violet")
    other = set(i for i, c in enumerate(cls) if c in ("green", "mint", "orange"))
    touch = 0
    first = None
    if violet and other:
        for k, i in enumerate(P):
            if i not in violet:
                continue
            y, x = divmod(k, w)
            hit = False
            for dy in (-1, 0, 1):
                yy = y + dy
                if 0 <= yy < h:
                    for dx in (-1, 0, 1):
                        xx = x + dx
                        if 0 <= xx < w and P[yy * w + xx] in other:
                            hit = True
            if hit:
                touch += 1
                first = first or (x, y)
    add("violet-contact", touch, touch == 0, "first at %s" % (first,) if first else "none")
    # saturated pixels against another saturated hue. Left out: glyph pixels, icon pixels and meters (see the docstring)
    meter = bytearray(shot.n)
    for m in probe["meters"]:
        fill(meter, w, h, m["r"], b"\x01")
    skip = bytearray(meter)
    glyphs = icons = 0
    for t, r in text_boxes(probe):
        if t["fg"]:
            glyphs += ink_pixels(shot, skip, r, [tuple(t["fg"][:3])], grow=1, per_channel=ctx.get("lcd_text", False))
    for icon in probe.get("icons", []):
        icons += ink_pixels(shot, skip, icon["r"], [tuple(c) for c in icon["c"]])
    sat = set(i for i, c in enumerate(shot.C) if c >= 40)
    mid = set(i for i, c in enumerate(shot.C) if c >= 30)
    hue = [math.degrees(math.atan2(b, a)) % 360 for a, b in zip(shot.A, shot.B)]
    pairs = {}

    def same(i, j):
        key = (i, j)
        if key not in pairs:
            d = abs(hue[i] - hue[j]) % 360
            pairs[key] = min(d, 360 - d) <= 40
        return pairs[key]

    def extent(k, i, step, limit):
        n = 1
        for sign in (-1, 1):
            q = k + sign * step
            for _ in range(3):
                if q < 0 or q >= shot.n or (step == 1 and q // w != k // w):
                    break
                j = P[q]
                if j in sat and same(i, j):
                    n += 1
                    q += sign * step
                else:
                    break
        return n

    # contact: thin lines, glyphs and icons left out; shape: any shape, glyphs and icons left out;
    # open: any shape, glyphs and icons included; every: nothing left out (meters included, reported only)
    contact = shape = open_ = every = 0
    first = first_shape = first_open = None
    if sat:
        for k, i in enumerate(P):
            if i not in sat:
                continue
            y, x = divmod(k, w)
            around = [k - w, k + w] + ([k - 1, k - w - 1, k + w - 1] if x > 0 else []) + ([k + 1, k - w + 1, k + w + 1] if x < w - 1 else [])
            hit_every = hit_open = hit = None
            for q in around:
                if 0 <= q < shot.n:
                    j = P[q]
                    if j in mid and not same(i, j):
                        if hit_every is None:
                            hit_every = j
                        if not meter[k] and not meter[q]:
                            if hit_open is None:
                                hit_open = j
                            if not skip[k] and not skip[q]:
                                hit = j
                                break
            if hit_every is not None:
                every += 1
            if hit_open is not None:
                open_ += 1
                first_open = first_open or (x, y, shot.hex(i), shot.hex(hit_open))
            if hit is not None:
                shape += 1
                first_shape = first_shape or (x, y, shot.hex(i), shot.hex(hit))
                if min(extent(k, i, 1, 3), extent(k, i, w, 3)) <= 2:
                    contact += 1
                    first = first or (x, y, shot.hex(i), shot.hex(hit))
    left_out = "left out: %d glyph and %d icon pixels" % (glyphs, icons)
    add("thin-line-contact", contact, contact == 0, "first at %s" % (first,) if first else "none; " + left_out)
    add("shape-contact", shape, shape == 0, "first at %s" % (first_shape,) if first_shape else "none; " + left_out)
    add("open-contact", open_, open_ == 0, ("first at %s; " % (first_open,) if first_open else "none; ") + "inside meters, not limited: %d px" % (every - open_))


def on_blend(p, g, inks, per_channel=False):
    """True when colour p is one of the ink colours on the ground g or an antialiased blend of the two: it lies within
    INK_TOL of the straight line from g to the ink (in RGB) and holds a share of INK_MIN or more of the ink.
    per_channel: for text rendered with sub-pixel antialiasing, where every channel has a coverage of its own, each
    channel lies between ground and ink (within INK_TOL) and the pixel has moved INK_MIN of the way in all."""
    d = (p[0] - g[0], p[1] - g[1], p[2] - g[2])
    for ink in inks:
        v = (ink[0] - g[0], ink[1] - g[1], ink[2] - g[2])
        vv = v[0] * v[0] + v[1] * v[1] + v[2] * v[2]
        if vv < 1:
            continue
        if per_channel:
            between = all(min(0, v[c]) - INK_TOL <= d[c] <= max(0, v[c]) + INK_TOL for c in range(3))
            if between and sum(abs(x) for x in d) >= INK_MIN * sum(abs(x) for x in v):
                return True
            continue
        t = (d[0] * v[0] + d[1] * v[1] + d[2] * v[2]) / vv
        if INK_MIN <= t <= 1.1 and math.dist(d, (t * v[0], t * v[1], t * v[2])) <= INK_TOL:
            return True
    return False


def ink_pixels(shot, skip, r, inks, grow=0, per_channel=False):
    """Mark in skip the pixels of rectangle r (grown by grow) that are drawn in one of the ink colours, pure or
    blended with the ground of the rectangle; returns the number of pixels marked. The ground is the most common
    colour of the rectangle that is not an ink. A row or a column of the rectangle that is one colour from edge to
    edge is a rule or a rim and is never marked. Used for text glyphs and icons in CT-09: only these pixels are
    left out of the contact count, never the whole rectangle."""
    w, P = shot.w, shot.P
    x0, y0, x1, y1 = shot.clip(r)
    if x1 <= x0 or y1 <= y0:
        return 0
    cnt = shot.counts(r)
    ground = next((i for i, _ in cnt.most_common(8)
                   if all(max(abs(shot.pal[i][c] - ink[c]) for c in range(3)) > 40 for ink in inks)), None)
    if ground is None:
        return 0
    g = shot.pal[ground]
    rule_rows = set(y for y in range(y0, y1) if P[y * w + x0] != ground and len(set(P[y * w + x0:y * w + x1])) == 1)
    rule_cols = set(x for x in range(x0, x1) if P[y0 * w + x] != ground and len(set(P[y * w + x] for y in range(y0, y1))) == 1)
    gx0, gy0, gx1, gy1 = shot.clip(r, grow)
    verdict, marked = {}, 0
    for y in range(gy0, gy1):
        if y in rule_rows:
            continue
        row = y * w
        for x in range(gx0, gx1):
            if x in rule_cols:
                continue
            i = P[row + x]
            if i == ground:
                continue
            v = verdict.get(i)
            if v is None:
                v = verdict[i] = on_blend(shot.pal[i], g, inks, per_channel)
            if v:
                skip[row + x] = 1
                marked += 1
    return marked


def contact_self_test():
    """Check the contact count of CT-09 on small made-up images; returns the number of failures.

    1. A lyric plate with a lit rim inside a note, the line box of its lyric over the plate, and a curve that ends
       on the rim (the case the lint missed while it left out whole text boxes): every count must find it.
    2. The same picture with a dark pixel between the curve end and the rim: no count finds anything.
    3. A saturated glyph on a saturated ground of another hue, inside its own line box: the two counts that leave
       glyphs out find nothing, the count with glyphs included finds the contact.
    4. A saturated icon on such a ground: the same.
    5. A lit meter with two zones: no limited count finds it; it is reported as inside a meter."""
    ground, edge, body, rim = (40, 50, 46), (15, 18, 17), (46, 102, 135), (70, 138, 181)
    mint, soft, amber, blue = (82, 255, 192), (232, 238, 240), (255, 210, 122), (30, 90, 200)

    def run(paint, texts=(), icons=(), meters=()):
        w, h = 60, 30
        px = [[ground] * w for _ in range(h)]
        paint(px)
        rows = [bytearray(v for rgb in row for v in rgb) for row in px]
        shot = Shot(image=(w, h, 3, rows))
        probe = {"texts": [{"fg": list(fg) + [1], "r": [list(r)]} for fg, r in texts],
                 "icons": [{"r": list(r), "c": [list(c)]} for c, r in icons],
                 "meters": [{"r": list(r)} for r in meters], "masks": []}
        got = {}
        check_contact(shot, probe, lambda key, value, ok, detail="": got.__setitem__(key, (value, detail)), {})
        return got

    def rect(px, x, y, w, h, colour):
        for yy in range(y, y + h):
            for xx in range(x, x + w):
                px[yy][xx] = colour

    def note(px, gap):
        rect(px, 10, 10, 40, 17, edge)          # the dark outline of a note
        rect(px, 11, 11, 38, 15, body)
        rect(px, 11, 11, 38, 1, rim)            # its lit rim
        for x, y in ((14, 16), (15, 16), (16, 16), (15, 17), (15, 18)):
            px[y][x] = soft                     # a lyric glyph on the plate
        px[16][17] = tuple((a + b) // 2 for a, b in zip(soft, body))   # and an antialiased pixel of it
        for y in range(4, 10 if gap else 11):
            px[y][12] = mint                    # a curve that comes down on the note and ends on its outline
        if gap:
            px[9][12] = edge

    lyric_box = (12, 11, 17, 15)                # the line box of the lyric: it holds the rim row and, grown by 1, the outline
    failures = 0

    def expect(name, got, want):
        nonlocal failures
        values = tuple(got[k][0] for k in ("thin-line-contact", "shape-contact", "open-contact"))
        good = all((v > 0) == flag for v, flag in zip(values, want))
        failures += not good
        print("%s %-58s thin %d, shape %d, open %d; %s" % ("ok  " if good else "FAIL", name, values[0], values[1], values[2], got["open-contact"][1]))

    expect("curve end on the rim of a lyric plate", run(lambda px: note(px, False), texts=[(soft, lyric_box)]), (True, True, True))
    expect("the same with a dark pixel between", run(lambda px: note(px, True), texts=[(soft, lyric_box)]), (False, False, False))

    def glyph(px):
        rect(px, 10, 8, 30, 14, blue)
        for x in range(14, 30, 4):
            rect(px, x, 11, 2, 8, amber)
            for y in range(11, 19):
                px[y][x + 2] = tuple((a + b) // 2 for a, b in zip(amber, blue))

    expect("a saturated glyph on a saturated ground", run(glyph, texts=[(amber, (13, 9, 20, 12))]), (False, False, True))
    expect("a saturated icon on a saturated ground", run(glyph, icons=[(amber, (13, 9, 20, 12))]), (False, False, True))

    def lit_meter(px):
        rect(px, 20, 4, 6, 10, (194, 147, 65))
        rect(px, 20, 14, 6, 12, (68, 170, 133))

    got = run(lit_meter, meters=[(20, 2, 6, 26)])
    expect("the lit zones of a meter", got, (False, False, False))
    inside = got["open-contact"][1].endswith(": 6 px")
    failures += not inside
    print("%s the meter contact is reported as inside a meter (6 px)" % ("ok  " if inside else "FAIL"))
    print("contact self-test failures: %d" % failures)
    return failures


# ---------------------------------------------------------------- CT-10, CT-11
def adjacent(a, b, gap=6, overlap=16):
    ax0, ay0, ax1, ay1 = a[0], a[1], a[0] + a[2], a[1] + a[3]
    bx0, by0, bx1, by1 = b[0], b[1], b[0] + b[2], b[1] + b[3]
    side = (abs(ax1 - bx0) <= gap or abs(bx1 - ax0) <= gap) and min(ay1, by1) - max(ay0, by0) >= overlap
    stack = (abs(ay1 - by0) <= gap or abs(by1 - ay0) <= gap) and min(ax1, bx1) - max(ax0, bx0) >= overlap
    return side or stack


def check_panes(shot, probe, add, page):
    panes = []
    for p in probe["panes"]:
        m = shot.ground(p)
        if m is not None:
            panes.append((p["name"], p["kind"], p["r"], shot.hex(m), shot.C[m], p.get("family") or ("canvas" if p["kind"] == "work" else p["kind"])))
    work = [p for p in panes if p[1] == "work"]
    frame = [p for p in panes if p[1] == "frame"]
    pairs = []
    for i, a in enumerate(work):
        for b in work[i + 1:]:
            if a[0] != b[0] and adjacent(a[2], b[2]):
                pairs.append((tl.delta_e(a[3], b[3]), a[0], b[0], a[3], b[3]))
    if pairs:
        lo, hi = min(pairs), max(pairs)
        for item in {lo, hi}:
            add("adjacent-pane-de", round(item[0], 1), 4 <= item[0] <= 12, "%s %s against %s %s" % (item[1], item[3], item[2], item[4]))
        shared = [p for p in pairs if p[3] == p[4]]
        add("shared-ground", len(shared), not shared, "; ".join("%s and %s on %s" % (p[1], p[2], p[3]) for p in shared[:3]) or "none")
    if work and frame:
        d = min((tl.delta_e(a[3], f[3]), a[0], f[0], a[3], f[3]) for a in work for f in frame)
        add("frame-de-min", round(d[0], 1), d[0] >= 3, "%s %s against %s %s" % (d[1], d[3], d[2], d[4]))
    if page.startswith("main-window"):
        grounds = []
        for p in work:
            if all(tl.delta_e(p[3], g) >= 3 for g in grounds):
                grounds.append(p[3])
        add("pane-grounds", len(grounds), len(grounds) >= 4, ", ".join(grounds))
    top_i, top_n = shot.count.most_common(1)[0]
    add("largest-colour-share", round(top_n / shot.n, 3), top_n / shot.n <= 0.45, shot.hex(top_i))
    for key, families, limit in (("canvas-chroma", ("canvas",), 7.5), ("frame-chroma", ("frame",), 4.0), ("desk-chrome-chroma", ("desk", "chrome"), 4.0)):
        group = [p for p in panes if p[5] in families]
        if group:
            p = max(group, key=lambda p: p[4])
            add(key, round(p[4], 1), p[4] <= limit, "%s %s" % (p[0], p[3]))
    return {p[0]: p[3] for p in panes}


def check_spread(shot, add, page):
    n = shot.n
    # chromatic pixels: OKLCH C at the floor or above. Both shares of CT-11 are taken of these pixels
    chromatic = sum(c for i, c in shot.count.items() if shot.okC[i] >= CHROMA_FLOOR) or 1
    green = sum(c for i, c in shot.count.items() if shot.okC[i] >= CHROMA_FLOOR and 140 <= shot.okH[i] <= 200)
    add("green-cyan-share", round(green / chromatic, 3), green / chromatic <= GREEN_SHARE, "%.1f%% of the window is chromatic; %.1f%% of all pixels lie in the band" % (
        100.0 * chromatic / n, 100.0 * green / n))
    add("green-cyan-share-all", round(green / n, 3), True, "")
    bins = [0] * 360
    for i, c in shot.count.items():
        if shot.L[i] < 20 and shot.okC[i] >= CHROMA_FLOOR:
            bins[int(shot.okH[i]) % 360] += c
    ring = bins + bins[:35]
    window = sum(ring[:35])
    best, at = window, 0
    for s in range(1, 360):
        window += ring[s + 34] - ring[s - 1]
        if window > best:
            best, at = window, s
    add("dark-hue-band-share", round(best / chromatic, 3), best / chromatic <= DARK_BAND_SHARE, "hue %d to %d" % (at, (at + 35) % 360))
    add("dark-hue-band-share-all", round(best / n, 3), True, "hue %d to %d" % (at, (at + 35) % 360))
    order = sorted(shot.count.items(), key=lambda kv: shot.L[kv[0]])
    run = 0
    median = 0.0
    for i, c in order:
        run += c
        if run >= n / 2:
            median = shot.L[i]
            break
    add("median-lstar", round(median, 1), 15 <= median <= 22, "mean Y %.4f" % shot.mean_y)


# ---------------------------------------------------------------- CT-12, CT-13
MONO = re.compile(r"mono|consolas|courier|cascadia", re.I)


def face_of(family, display=None):
    """The face a text is set in, from the first family of its stack: display, mono or ui."""
    if display and family == display:
        return "display"
    return "mono" if MONO.search(family) else "ui"


def check_type(probe, add, display=None):
    texts = [t for t in probe["texts"] if t["n"] > 0]
    chars = sum(t["n"] for t in texts)
    if not chars:
        return
    small = sum(t["n"] for t in texts if t["size"] <= 12)
    add("small-char-share", round(small / chars, 3), small / chars <= 0.50, "%d of %d characters" % (small, chars))
    cjk = [t for t in texts if t["cjk"]]
    if cjk:
        t = min(cjk, key=lambda t: t["size"])
        add("cjk-min-size", t["size"], t["size"] >= 13, "'%s'" % t["t"])

    def style(t):
        return (face_of(t["family"], display), t["size"], t["weight"], tuple(t["fg"][:3]) if t["fg"] else None, t["spaced"])

    styles = Counter(style(t) for t in texts)
    faces = Counter(face_of(t["family"], display) for t in texts)
    add("text-styles", len(styles), len(styles) <= 14, "%d faces" % len(faces))
    mono = sum(t["n"] for t in texts if face_of(t["family"], display) == "mono")
    shown = sum(t["n"] for t in texts if face_of(t["family"], display) == "display")
    add("mono-share", round((mono + shown) / chars, 3), (mono + shown) / chars <= 0.20,
        "%d monospace and %d display-face characters of %d" % (mono, shown, chars))
    kinds = {r["id"]: r["kind"] for r in probe["rows"]}
    per_kind = {}
    rows = {}
    for t in texts:
        if t["row"] is not None:
            rows.setdefault(t["row"], []).append(t)
    for rid, items in rows.items():
        # reading order: lines by the vertical centre of the first line box, then left to right
        items.sort(key=lambda t: t["r"][0][1] + t["r"][0][3] / 2)
        lines = []
        for t in items:
            centre = t["r"][0][1] + t["r"][0][3] / 2
            if lines and abs(centre - lines[-1][0]) <= 6:
                lines[-1][1].append(t)
            else:
                lines.append((centre, [t]))
        seq = [style(t) for _, line in lines for t in sorted(line, key=lambda t: t["r"][0][0])]
        per_kind.setdefault(kinds[rid], []).append(sum(1 for a, b in zip(seq, seq[1:]) if a != b))
    if per_kind:
        kind, values = max(per_kind.items(), key=lambda kv: sum(kv[1]) / len(kv[1]))
        mean = sum(values) / len(values)
        add("row-style-switches", round(mean, 2), mean <= 2, "%s rows, largest %d" % (kind, max(values)))
    return {"styles": len(styles)}


def check_fringe(shot, probe, add):
    text = fringe = 0
    for t, r in text_boxes(probe):
        if not t["fg"]:
            continue
        _, c, _ = tl.lch_ab(tl.hex_of(t["fg"]))
        if c >= 12:
            continue
        cnt = shot.counts(r)
        if not cnt:
            continue
        ground = cnt.most_common(1)[0][0]
        for i, n in cnt.items():
            if abs(shot.L[i] - shot.L[ground]) > 8:
                text += n
                if shot.okC[i] > 0.04 and not 140 <= shot.okH[i] <= 200:
                    fringe += n
    if text:
        add("fringe-share", round(fringe / text, 4), fringe / text < 0.05, "%d of %d text pixels" % (fringe, text))


# ---------------------------------------------------------------- one screenshot
def analyse(job):
    design, label, shot_name, page, lang, width, height, ctx, only = job
    findings = []

    def add(key, value, ok, detail=""):
        findings.append({"key": key, "value": value, "ok": bool(ok), "detail": detail, "shot": shot_name})

    probe = comfort_probe.load(label, shot_name)
    if probe is None:
        return {"shot": shot_name, "error": "no probe data", "findings": []}
    shot = Shot(Path(design) / ctx.get("folder", "shots") / (shot_name + ".png"))
    if (shot.w, shot.h) != (width, height):
        return {"shot": shot_name, "error": "image is %dx%d" % (shot.w, shot.h), "findings": []}
    extra = {"mean_y": round(shot.mean_y, 4)}

    def want(ct):
        return not only or ct in only

    if want("CT-01") or want("CT-02"):
        extra["patterns"] = check_patterns(shot, probe, add)[:6]
        check_ghost_runs(shot, probe, add)
    if want("CT-03"):
        extra.update(check_edges(shot, probe, add, page, (width, height)))
    if want("CT-04"):
        check_keys(shot, probe, add, ctx)
    if want("CT-05"):
        check_hot(shot, probe, add, without_text(shot, probe), ctx.get("hot_aspect", HOT_ASPECT), ctx.get("hot_exhaustive", False))
    if want("CT-06"):
        check_text(shot, probe, add, ctx)
    if want("CT-07"):
        check_signal(shot, probe, add, ctx)
    if want("CT-08"):
        check_marks(shot, probe, add)
        extra["salient"] = check_salience(shot, probe, add)
    if want("CT-09"):
        check_contact(shot, probe, add, ctx)
    if want("CT-10"):
        extra["grounds"] = check_panes(shot, probe, add, page)
    if want("CT-11"):
        check_spread(shot, add, page)
    if want("CT-12"):
        extra.update(check_type(probe, add, ctx.get("display")) or {})
    if want("CT-13"):
        check_fringe(shot, probe, add)
    if want("CT-15"):
        anims = sorted(set(a for a in probe["anim"] if "caret" not in a))
        if anims:
            add("blink-spec", "no", False, "animated on the page: " + ", ".join(anims[:4]))
    return {"shot": shot_name, "findings": findings, "extra": extra}


# ---------------------------------------------------------------- tokens and sources
def colour_roles(tokens, node=None, path="color"):
    node = tokens["color"] if node is None else node
    for key, value in node.items():
        here = path + "." + key
        value = tl.resolve(tokens, value)
        if isinstance(value, dict):
            yield from colour_roles(tokens, value, here)
        elif isinstance(value, str) and value.startswith("#"):
            yield here, value


# the full signal colour has two jobs: the computed pitch curve and the keyboard focus edge
SIGNAL_ROLES = re.compile(r"(accent\.signal|border\.focus|selection\.focusEdge|pianoRoll\.pitchAuto)$")


def token_checks(design, tokens):
    findings = []

    def add(key, value, ok, detail=""):
        findings.append({"key": key, "value": value, "ok": bool(ok), "detail": detail, "shot": "tokens"})

    color = tokens["color"]
    signal = tl.rgb_of(tl.resolve(tokens, color.get("accent", {}).get("signal", tl.hex_of(DEFAULT_SIGNAL))))
    sig = tl.oklab(signal)
    extra_roles = [name for name, value in colour_roles(tokens)
                   if math.dist(tl.oklab(tl.rgb_of(value)), sig) < 0.06 and not SIGNAL_ROLES.search(name)]
    add("signal-roles", len(extra_roles), not extra_roles, ", ".join(extra_roles[:8]) or "none")
    for name, steps in color.get("track", {}).items():
        steps = {k: tl.resolve(tokens, v) for k, v in steps.items()}
        # every waveform or thumbnail pair an identity defines; an earlier version without a wave step drew the line step on the fill step
        pairs = [(w, b) for w, b in (("wave", "body"), ("waveSel", "bodySel"), ("waveAudio", "bodyAudio")) if w in steps and b in steps]
        for w, b in pairs or [("line", "fill")]:
            ratio = tl.contrast(steps[w], steps[b])
            add("wave-contrast", round(ratio, 2), 3.0 <= ratio <= 3.3, "%s: %s %s on %s %s" % (name, w, steps[w], b, steps[b]))
        bodies = [(tl.lch_ab(steps[k])[1], k) for k in ("body", "bodySel", "fill", "sel") if k in steps]
        if bodies:
            chroma, step = max(bodies)
            add("body-chroma", round(chroma, 1), chroma <= BODY_CHROMA, "%s.%s %s" % (name, step, steps[step]))
        ground = tl.resolve(tokens, color.get("pane", {}).get("trackView"))
        if "bodyAudio" in steps and "body" in steps and isinstance(ground, str):
            lead = tl.delta_e(steps["body"], ground) - tl.delta_e(steps["bodyAudio"], ground)
            add("vocal-over-audio", round(lead, 1), lead > 0, "%s: body %s %.1f, bodyAudio %s %.1f, against %s" % (
                name, steps["body"], tl.delta_e(steps["body"], ground), steps["bodyAudio"], tl.delta_e(steps["bodyAudio"], ground), ground))
    # the lyric of a ghost note on its body, from the tokens: every identity colour on every row a ghost note can lie on
    # (natural and sharp rows of the resting tray, the lit tray and the stage, each with and without the follow spot).
    # The body is the ghost step of the identity colour (the fill step in a design that has no ghost step) at mix.ghostBody
    pane = color.get("pane", {})
    ghost_text = tl.resolve(tokens, color.get("pianoRoll", {}).get("ghostText"))
    ghost_alpha = tokens.get("mix", {}).get("ghostBody")
    bridge_alpha = tokens.get("mix", {}).get("ghostBridge")
    # the bridge of a run whose starts are marked (a design without that token uses one bridge tone)
    marked_alpha = tokens.get("mix", {}).get("ghostBridgeMarked", bridge_alpha)
    edge_alpha = tokens.get("mix", {}).get("ghostEdge")
    refs = tokens.get("layout", {}).get("references", {})
    run_marks = bridge_alpha and edge_alpha and refs.get("runStartGap") and refs.get("runStartMinSpacing")
    # from this distance between two starts the rest of a marked run is the bridge tone; below it, the body tone
    step_from = refs.get("runStepMinSpacing", refs.get("runStartMinSpacing"))
    if isinstance(ghost_text, str) and ghost_alpha:
        rows = []
        for where, ground, node in (("resting tray", "tray", pane), ("lit tray", "tray", pane.get("lit", {})), ("stage", "stage", pane.get("stage", {}))):
            for kind in ("rollNatural", "rollSharp"):
                row = tl.resolve(tokens, node.get(kind))
                if isinstance(row, str):
                    rows.append(("%s, %s row" % (where, "natural" if kind == "rollNatural" else "sharp"), ground, row))
                    lift = tl.resolve(tokens, pane.get("spot"))
                    if isinstance(lift, str):
                        rows.append(("%s, %s row under the follow spot" % (where, "natural" if kind == "rollNatural" else "sharp"), ground,
                                     tl.hex_of(tl.composite(tl.parse_hex(lift), tl.parse_hex(row)))))
        for name, steps in color.get("track", {}).items():
            source = tl.resolve(tokens, steps.get("ghost", steps.get("fill")))
            if not isinstance(source, str):
                continue
            measured, runs, on_row = [], [], []
            for where, ground, row in rows:
                body = tl.hex_of(tl.composite(tl.parse_hex(source)[:3] + (ghost_alpha,), tl.parse_hex(row)))
                measured.append((tl.contrast(ghost_text, body), where, body, ground))
                # a lyric that runs past a short note stands on the row there
                on_row.append((tl.contrast(ghost_text, row), where, row))
                # a run of ghost notes: the body against what lies between the notes, the bridge tone, or the row
                # itself in a design without bridges; the first harmonic at its worst, a duty of one half
                between = tl.hex_of(tl.composite(tl.parse_hex(source)[:3] + (bridge_alpha,), tl.parse_hex(row))) if bridge_alpha else row
                yb, yg = tl.luminance(tl.rgb_of(body)), tl.luminance(tl.rgb_of(between))
                c1, how = first_harmonic(yg, yb, 0.5), "no marks, a note and a rest of equal length"
                if run_marks:
                    # with the mark at the start of each note: the free pixel of the row and the left edge of the note
                    edge = tl.hex_of(tl.composite(tl.parse_hex(tl.resolve(tokens, steps.get("line")))[:3] + (edge_alpha,), tl.parse_hex(body)))
                    y_row, y_edge, span = tl.luminance(tl.rgb_of(row)), tl.luminance(tl.rgb_of(edge)), refs.get("runMaxSpan", GHOST_RUN[1])
                    step = tl.hex_of(tl.composite(tl.parse_hex(source)[:3] + (marked_alpha,), tl.parse_hex(row)))
                    # starts far enough apart: the rest is the bridge tone of a marked run
                    marked = marked_run_harmonic(y_row, tl.luminance(tl.rgb_of(step)), yb, y_edge, refs["runStartGap"], step_from, span)
                    if marked[0] > c1:
                        c1, how = marked[0], "starts marked, a period of %d px with a note of %d px" % marked[1:]
                    # starts closer than that: the rest takes the body tone
                    if step_from > refs["runStartMinSpacing"]:
                        level = marked_run_harmonic(y_row, yb, yb, y_edge, refs["runStartGap"], refs["runStartMinSpacing"], span, step_from - 1)
                        if level[0] > c1:
                            c1, how = level[0], "starts marked, the rest in the body tone, a period of %d px" % level[1]
                runs.append((c1, michelson(yg, yb), tl.delta_e(body, between), where, body, between, how))
            for ground, key, limits in (("stage", "ghost-lyric-contrast", GHOST_TEXT), ("tray", "ghost-lyric-contrast-tray", GHOST_TEXT_TRAY)):
                here = [m for m in measured if m[3] == ground]
                for ratio, where, body, _ in (min(here), max(here)) if here else ():
                    add(key, round(ratio, 2), limits[0] <= round(ratio, 2) <= limits[1],
                        "%s: %s on the ghost body %s (%s)" % (name, ghost_text, body, where))
            if refs.get("lyricGap") is not None:
                for ratio, where, row in (min(on_row), max(on_row)):
                    add("ghost-lyric-contrast-row", round(ratio, 2), round(ratio, 2) >= GHOST_TEXT_ROW, "%s on the row %s (%s)" % (ghost_text, row, where))
            for index, key, limit in ((0, "ghost-run-c1", GHOST_RUN_C1), (1, "ghost-run-michelson", GHOST_RUN_M), (2, "ghost-run-de", GHOST_RUN_DE)):
                worst = max(runs, key=lambda r: r[index])
                add(key, round(worst[index], 3 if index < 2 else 2), worst[index] <= limit,
                    "%s: body %s against %s %s (%s%s)" % (name, worst[4], "the bridge" if bridge_alpha else "the row", worst[5], worst[3],
                                                         "; " + worst[6] if index == 0 else ""))
    # CT-11 counts a pixel as chromatic from OKLCH C 0.004: a large ground must not sit near that floor
    grounds = tokens.get("palette", {}).get("ground")
    if isinstance(grounds, dict):
        near = ["%s %s (C %.4f)" % (k, v, tl.oklch(tl.rgb_of(v))[1]) for k, v in grounds.items()
                if isinstance(v, str) and v.startswith("#") and FLOOR_CLEAR[0] <= tl.oklch(tl.rgb_of(v))[1] <= FLOOR_CLEAR[1]]
        add("floor-grounds", len(near), not near, ", ".join(near) or "none; the grounds are bezel greys under C 0.002 or tinted from C 0.009")
    # the follow spot: the rows it lights keep the chroma cap of a canvas and stay 4 to 12 from the ruler above
    # and the lanes below, for natural and sharp rows of every roll (resting tray, lit tray, stage)
    spot = tl.resolve(tokens, pane.get("spot"))
    if isinstance(spot, str):
        def at(path):
            node = pane
            for part in path.split("."):
                node = node.get(part) if isinstance(node, dict) else None
            value = tl.resolve(tokens, node)
            return value if isinstance(value, str) else None

        rolls = (("tray", "rollNatural", "rollSharp", "ruler", "lanes"), ("lit tray", "lit.rollNatural", "lit.rollSharp", "ruler", "lanes"),
                 ("stage", "stage.rollNatural", "stage.rollSharp", "stage.ruler", "stage.lanes"))
        for roll, natural, sharp, ruler, lanes in rolls:
            for kind, row in (("natural", at(natural)), ("sharp", at(sharp))):
                if not row:
                    continue
                lit = tl.hex_of(tl.composite(tl.parse_hex(spot), tl.parse_hex(row)))
                chroma = tl.lch_ab(lit)[1]
                add("spot-chroma", round(chroma, 1), chroma <= CANVAS_CHROMA, "%s, %s row %s under the spot is %s" % (roll, kind, row, lit))
                for other, what in ((at(ruler) or at("ruler"), "ruler"), (at(lanes) or at("lanes"), "lanes")):
                    if other:
                        d = tl.delta_e(lit, other)
                        add("spot-pane-de", round(d, 1), SPOT_DE[0] <= d <= SPOT_DE[1], "%s, %s row under the spot %s against the %s %s" % (roll, kind, lit, what, other))
    motion = tokens.get("motion", {})
    follow = motion.get("follow")
    if follow:
        ok = (follow.get("defaultMode") == "page" and follow.get("minOverlap", 0) >= 0.1 and follow.get("minSecondsPerTurn", 0) >= 2
              and follow.get("pageTurnFrames") == 1 and bool(follow.get("continuousOnlyInFocusedPane")))
        add("follow-spec", "yes" if ok else "no", ok, "default %s, overlap %s, at most one turn per %s s, %s frame per turn" % (
            follow.get("defaultMode"), follow.get("minOverlap"), follow.get("minSecondsPerTurn"), follow.get("pageTurnFrames")))
    else:
        add("follow-spec", "no", False, "motion.follow is not in the tokens")
    lamp = motion.get("spot")
    if lamp:
        ok = ("selection" in str(lamp.get("follows", "")) and lamp.get("duration") == 0 and "drop" in str(lamp.get("whileDragging", ""))
              and 0 < lamp.get("maxUpdatesPerSecond", 99) <= SPOT_UPDATES and bool(lamp.get("whileScrolling")))
        add("spot-spec", "yes" if ok else "no", ok, "duration %s ms, at most %s updates a second, while dragging: %s" % (
            lamp.get("duration"), lamp.get("maxUpdatesPerSecond"), "placed on drop" if "drop" in str(lamp.get("whileDragging", "")) else "not stated"))
    meter = motion.get("meter")
    if meter:
        ok = 0 < meter.get("releaseDbPerSecond", 99) <= 11.8 and meter.get("peakHold") == 1500 and not meter.get("overLampBlinks", True)
        add("meter-spec", "yes" if ok else "no", ok, "release %s dB/s, hold %s ms" % (meter.get("releaseDbPerSecond"), meter.get("peakHold")))
    else:
        add("meter-spec", "no", False, "motion.meter is not in the tokens")
    blink = motion.get("blink")
    if blink:
        ok = "caret" in blink and blink.get("others") == "none"
        add("blink-spec", "yes" if ok else "no", ok, "caret: %s; others: %s" % (blink.get("caret"), blink.get("others")))
    else:
        add("blink-spec", "no", False, "motion.blink is not in the tokens")
    # hardware usage: live numbers and bars change calmly (a design without them carries no such tokens and is not asked)
    usage, marks = motion.get("usage"), tokens.get("scale", {}).get("usage")
    if usage or marks:
        usage, marks = usage or {}, marks or {}
        memory, load, band = marks.get("memory", {}), marks.get("load", {}), usage.get("deadBand", {})
        parts = [
            ("one update a second at most", 0 < usage.get("maxUpdatesPerSecond", 99) <= USAGE_UPDATES),
            ("no transition", usage.get("transition") == 0),
            ("no blinking", usage.get("blinks") is False),
            ("a dead band", band.get("percentPoints", 0) >= 1 and band.get("gigabytes", 0) >= 0.1 and band.get("orAfterSeconds", 0) >= 1),
            ("memory high from %s%%, cleared below %s%%" % (memory.get("highFrom"), memory.get("clearBelow")),
             USAGE_HIGH_MIN <= memory.get("highFrom", 0) <= 100 and 0 < memory.get("clearBelow", 0) < memory.get("highFrom", 0)),
            ("load high when other programs take %s%%, cleared below %s%%, never for the application's own load" % (load.get("otherFrom"), load.get("otherClearBelow")),
             USAGE_OTHER_MIN <= load.get("otherFrom", 0) <= 100 and 0 < load.get("otherClearBelow", 0) < load.get("otherFrom", 0)
             and "highFrom" not in load),
            ("a warning stays %s s" % usage.get("highMinSeconds"), usage.get("highMinSeconds", 0) >= USAGE_DWELL
             and usage.get("highAfterSeconds", 0) >= 1 and usage.get("clearAfterSeconds", 0) >= 1),
            ("one update in %s s under reduced motion" % usage.get("reducedMotionSecondsPerUpdate"), usage.get("reducedMotionSecondsPerUpdate", 0) >= USAGE_REDUCED),
            ("can be hidden", bool(usage.get("canBeHidden"))),
        ]
        ok = all(good for _, good in parts)
        add("usage-spec", "yes" if ok else "no", ok, "; ".join(("" if good else "MISSING: ") + text for text, good in parts))
    shoot_py = Path(design) / "tools" / "shoot.py"
    flag = shoot_py.exists() and '"--disable-lcd-text"' in shoot_py.read_text(encoding="utf-8")
    add("grayscale-flag", "yes" if flag else "no", flag, "tools/shoot.py")
    lcd_text = not flag     # glyph pixels then carry colour fringes; CT-09 tests them channel by channel
    key_sharp = color.get("pianoRoll", {}).get("keySharp")
    ctx = {"signal": signal,
           "key_sharp": tuple(tl.rgb_of(tl.resolve(tokens, key_sharp))[:3]) if key_sharp else None,
           "primary": tl.rgb_of(tl.resolve(tokens, color["text"]["primary"])),
           "disabled": tl.rgb_of(tl.resolve(tokens, color["text"]["disabled"])),
           "display": tokens.get("font", {}).get("family", {}).get("display", {}).get("bundled"),
           "lcd_text": lcd_text}
    return findings, ctx


# ---------------------------------------------------------------- report
def summarise(findings):
    """One line per check: the worst value over all screenshots and where it was found."""
    out = {}
    for key, (ct, what, limit, kind) in CHECKS.items():
        items = [f for f in findings if f["key"] == key]
        if not items:
            continue
        bad = [f for f in items if not f["ok"]]
        values = [f["value"] for f in items if isinstance(f["value"], (int, float))]
        pool = bad or items
        if kind == "max":
            worst = max(pool, key=lambda f: f["value"])
        elif kind == "min":
            worst = min(pool, key=lambda f: f["value"])
        elif kind == "range":
            lo, hi = RANGES[key]
            worst = max(pool, key=lambda f: max(lo - f["value"], f["value"] - hi))
        else:
            worst = pool[0]
        entry = {"target": ct, "what": what, "limit": limit, "ok": not bad, "failing": len(bad), "checked": len(items),
                 "worst": worst["value"], "where": worst["shot"], "detail": worst["detail"]}
        if values:
            entry["min"], entry["max"] = min(values), max(values)
        out[key] = entry
    return out


def show(value):
    if isinstance(value, float):
        return ("%.4f" % value).rstrip("0").rstrip(".") if abs(value) < 10 else "%.1f" % value
    return str(value)


def span(entry):
    if "min" in entry and entry["min"] != entry["max"]:
        return "%s to %s" % (show(entry["min"]), show(entry["max"]))
    return show(entry["worst"])


def print_report(label, summary, findings, detail, listed=None):
    print("== comfort lint: %s ==" % label)
    wide = max([66] + [len(e["what"]) for e in summary.values()])
    print("%-6s %-5s %-*s %-11s %-18s %s" % ("target", "", wide, "check", "limit", "measured", "worst case"))
    for key, e in summary.items():
        print("%-6s %-5s %-*s %-11s %-18s %s%s" % (e["target"], "ok" if e["ok"] else "FAIL", wide, e["what"], e["limit"], span(e),
                                                 e["where"], (" | " + e["detail"]) if e["detail"] else ""))
        if (detail and not e["ok"]) or key == listed:
            for f in findings:
                if f["key"] == key and (key == listed or not f["ok"]):
                    print("          %-34s %-8s %s" % (f["shot"], show(f["value"]), f["detail"]))
    targets = sorted(set(e["target"] for e in summary.values()))
    failed = sorted(set(e["target"] for e in summary.values() if not e["ok"]))
    print("targets checked: %d, failed: %d%s" % (len(targets), len(failed), (" (" + ", ".join(failed) + ")") if failed else ""))
    return failed


VERSIONS = (("v1", "Version 1"), ("v2", "Version 2"), ("after", "Version 3"))


def doc_block(data):
    """The table of the three versions for design-direction.md: every run measured with this lint and its version 3 limits."""
    runs = [(title, data.get(label, {}).get("checks", {})) for label, title in VERSIONS]
    lines = ["| Target | Check | Limit (version 3) | %s |" % " | ".join(title for title, _ in runs), "|---|---|---|" + "---|" * len(runs)]
    for key, (ct, what, limit, _) in CHECKS.items():
        cells = [checks.get(key) for _, checks in runs]
        if not any(cells):
            continue

        def cell(e):
            if not e:
                return "not measured"
            return "%s%s" % (span(e), "" if e["ok"] else " (fails)")

        lines.append("| %s | %s | %s | %s |" % (ct, what, limit, " | ".join(cell(e) for e in cells)))
    return "\n".join(lines)


def write_doc(data):
    text = DOC.read_text(encoding="utf-8")
    start, end = "<!-- comfort:start -->", "<!-- comfort:end -->"
    if start not in text or end not in text:
        print("design-direction.md has no comfort block")
        return 1
    head, rest = text.split(start, 1)
    _, tail = rest.split(end, 1)
    DOC.write_text(head + start + "\n" + doc_block(data) + "\n" + end + tail, encoding="utf-8", newline="\n")
    print("wrote the comfort block of design-direction.md")
    return 0


def inputs_of(design, states=False):
    """What a run is measured on: the SHA-256 of the tokens and one digest of the screenshots (names and SHA-256)."""
    design = Path(design)
    h = hashlib.sha256()
    for name, *_ in comfort_probe.shots_of(design, states):
        png = design / "shots" / ("states" if states else "") / (name + ".png")
        h.update(("%s %s\n" % (name, hashlib.sha256(png.read_bytes()).hexdigest())).encode("utf-8"))
    # the tokens are text: hashed with LF line ends, whatever a checkout made of them
    tokens = (design / "tokens.json").read_bytes().replace(b"\r\n", b"\n")
    return {"tokens": hashlib.sha256(tokens).hexdigest(), "screenshots": h.hexdigest()}


def main(argv):
    if "--hot-self-test" in argv:
        return 1 if hot_self_test() else 0
    if "--contact-self-test" in argv:
        return 1 if contact_self_test() else 0
    if "--write-doc" in argv:
        with open(OUT_JSON, "r", encoding="utf-8") as fh:
            return write_doc(json.load(fh))
    # everything below starts the browser or reads what it left: the working folders exist only inside the session
    return shoot.run_in_session(lambda: measure(argv))


def measure(argv):
    def option(name, default=None):
        return argv[argv.index(name) + 1] if name in argv else default

    data = {}
    if OUT_JSON.exists():
        with open(OUT_JSON, "r", encoding="utf-8") as fh:
            data = json.load(fh)
    design = Path(option("--design", str(ROOT))).resolve()
    states = "--states" in argv
    label = option("--label", "states" if states else "after")
    pick = option("--shots")
    only = set(option("--only").split(",")) if option("--only") else None
    aspect = int(option("--hot-aspect", str(HOT_ASPECT)))
    exhaustive = "--hot-exhaustive" in argv
    reported_only = aspect != HOT_ASPECT or exhaustive
    with open(design / "tokens.json", "r", encoding="utf-8") as fh:
        tokens = json.load(fh)
    findings, ctx = token_checks(design, tokens)
    if only:
        findings = [f for f in findings if CHECKS[f["key"]][0] in only]
    problems = comfort_probe.run(design, label, states=states)
    for p in problems:
        print("probe: " + p)
    if problems:
        return 1
    if states:
        ctx["folder"] = "shots/states"
    if aspect != HOT_ASPECT:
        ctx["hot_aspect"] = aspect
        print("hot-spot search for shapes from 1:%d to %d:1 (the lint's own range is 1:%d to %d:1); reported only" % (aspect, aspect, HOT_ASPECT, HOT_ASPECT))
    if exhaustive:
        ctx["hot_exhaustive"] = True
        print("hot-spot search without its bound; reported only")
    shots = [s for s in comfort_probe.shots_of(design, states) if not pick or pick in s[0]]
    jobs = [(str(design), label, s[0], s[1], s[2], s[3], s[4], ctx, only) for s in shots]
    per_shot = {}
    with ProcessPoolExecutor(max_workers=int(option("--workers", "12"))) as pool:
        for res in pool.map(analyse, jobs):
            if res.get("error"):
                print("FAIL %s: %s" % (res["shot"], res["error"]))
                return 1
            findings.extend(res["findings"])
            per_shot[res["shot"]] = res["extra"]
    summary = summarise(findings)
    failed = print_report(label, summary, findings, "--detail" in argv, option("--list"))
    if option("--findings"):
        with open(option("--findings"), "w", encoding="utf-8", newline="\n") as fh:
            json.dump(findings, fh, indent=1, ensure_ascii=False)
    if not pick and not only and not reported_only:
        data[label] = {"shots": len(shots), "inputs": inputs_of(design, states), "checks": summary, "failedTargets": failed,
                       "perShot": {name: {k: v for k, v in extra.items() if k in ("mean_y", "calm_share", "calm_square", "grounds", "styles")}
                                   for name, extra in per_shot.items()}}
        with open(OUT_JSON, "w", encoding="utf-8", newline="\n") as fh:
            json.dump(data, fh, indent=1, ensure_ascii=False)
        print("wrote comfort.json (%s)" % label)
    return 1 if failed and not reported_only else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
