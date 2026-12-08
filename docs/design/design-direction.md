# UtaiEditor visual direction, version 3: Hisui Nuri

Status: version 3, approved by the owner on 2026-12-07, with four additions that the owner asked for after the approval and three small corrections, as revised after two reviews of those additions. This is the third version of the direction. Version 1 ("Hisui") was striking and tiring to look at for long. Version 2 answered a measured diagnosis of version 1 and became comfortable and calm, but lost much of the look that had been liked. Three concept explorations for a third version followed; the owner and the project lead chose a synthesis of them, and this folder builds it: the lacquerware concept as the base, the keyboard and the touch controls of the concept "Hisui, refined", and the follow spot of the concept "Butai". A first build of that synthesis was reviewed twice, by a comfort audit that measured its screenshots independently and by an art critique. The revision that answered both was checked once more, and the revision after that check corrected a pitch curve that still ended on the lit rim of a lyric plate, the lint that had not seen it (CT-09) and two statements of this document. The owner approved that revision on 2026-12-07; the approval covers the look as built, apart from the points the project lead had set aside to be looked at later: the meter zones (question 25) and a control point on a lyric (question 26, since answered). The checks that had not been made by then stay open: with the bundled faces, with more than one sample project and by native speakers (questions 6, 10, 16 and 23). The additions keep all of it and add what was asked for next: ghost notes that carry their lyrics and are light and translucent, with no outline that stands out; a References choice that says whether ghost notes are shown and of which tracks; the word "hardware" where the interface said "GPU lane"; and the usage of the hardware beside every place that shows hardware. They also correct three small points of the last check. A first build of the additions was reviewed twice, by a UX and art review and by a comfort check that measured renders of its own; this revision answers both. Section 17 describes the additions as they stand now, with the decisions taken for each. Section 18 lists every point of the two reviews of the additions, with what was changed and what was declined. Section 16 keeps the history of the earlier reviews, with every point of them, and questions 1 to 26 of those that stay open; sections 17 and 19 end with questions 27 to 49, the last three of them (47 to 49) from the architecture records. The latest revision gives the live readings of the displays a display face of their own, Oxanium, drawn from the font files that would be bundled, and applies the decisions of the project lead on the open points of the additions and on the points of the review of that revision; section 19 describes it as it stands. The owner chose that face from the comparison of the candidates and confirmed it on 2026-12-07 (section 19, question 37).

What is in this folder:

| Path | What it is |
| --- | --- |
| `design-direction.md` | This document |
| `index.html` | A plain index of the live pages and the screenshots |
| `tokens.json` | The theme as data only (no CSS), grouped by meaning |
| `contrast.json` | Measured contrast ratios, APCA values and colour differences, written by `tools/contrast.py` |
| `comfort.json` | Results of the comfort lint: version 1 ("v1"), version 2 ("v2"), this version ("after") and its state screenshots ("states"), written by `tools/comfort_lint.py` |
| `src/kit.components.css` | Hand-written component rules that may only read generated variables |
| `src/icons.json` | The icon set (path data on a 16 unit grid) |
| `mockups/kit.css`, `mockups/kit.data.js` | Generated from `tokens.json`, `src/icons.json` and `src/kit.components.css` by `tools/build_kit.py`: the style sheet, and the scale, size and layout numbers for the page script |
| `mockups/sample-project.js` | The one sample project that every window shows |
| `mockups/*.html`, `mockups/mock.js` | Four static pages and a small plain-script helper (no framework, no network; one face, the display face of the readouts, is loaded from the font files in `fonts/`) |
| `fonts/` | The two font files of the display face, `Oxanium-Medium.ttf` and `Oxanium-SemiBold.ttf`, unchanged from the release 2.000 of the family, with its licence text `Oxanium-OFL.txt` (SIL Open Font License 1.1) and its `Oxanium-FONTLOG.txt` (section 4.2) |
| `fonts/candidates/` | Not in the repository: this record of the candidates is kept outside it, so `tools/font_sheet.py` can not run from the repository alone. It holds the candidate sheet of the display face: `sheet.html` draws the transport readout and the readouts of the master strip with each face that was compared; `sheet.png` and one crop a face (`<id>.png`, with the transport and the mixer part enlarged three times); `candidates.json` lists the releases, licences, files and hashes; the font files and the licence text of each family lie in a folder of their own |
| `shots/` | 24 screenshots: the 4 pages in 3 languages and 2 window sizes. `shots/manifest.json` names, for every screenshot here and in `shots/states/`, the SHA-256 of the file and a digest of the sources of its page at the time it was rendered, so that a stale screenshot is found (section 15) |
| `shots/states/` | Not in the repository: `tools/shoot.py` renders them again. 52 screenshots of 23 other states, at 1600 by 1000 and, where a layout is tight, at 1280 by 800 (section 13 lists them). The main window and the detached piano roll: no note selected; the References choice on, with ghost notes and their lyrics, with a dense reference, with a reference whose notes start close together, with short notes whose lyrics do not fit them, and with its popover open in each of its states; hardware readings that are high; the tooltip of a hardware item. The main window with the keyboard focus in the track view. The detached roll with a lyric moved aside by a pitch control point. The component manager with hardware readings that are high |
| `tools/` | Checks: `build_kit.py`, `contrast.py`, `shoot.py`, `pixel_contrast.py`, `comfort_lint.py` with `comfort_probe.py` and `comfort_probe.js`, `contact_count.py` (a second count for CT-09 that leaves nothing out), `font_check.py` (the font files of the display face and what the pages draw with them), `ghost_edge_test.py` (shows that the checks see an edge across a ghost lyric), `check_sources.py`. Helpers: `tokenlib.py`, `pngtool.py`, `fontinfo.py` (reads a font file), `font_sheet.py` (renders the candidate sheet), `make_palette.py` (computes the identity colour steps), `cv.py` (colour calculator), `salience_view.py` and `styles_view.py` (list what the lint ranks and counts) |

About the sample data. Everything that appears inside the mockups (project, tracks, levels, voicebanks, models, runtimes, plugins, versions, sizes, hashes) is sample data chosen to exercise the layout. It is not product fact and not a decision.

- Real third-party names are used where a neutral name would hide what the row is for: ONNX Runtime, DirectML, UTAU, RVC and SoVITS, and the licence names MIT, Apache-2.0, AGPL-3.0, CC BY 4.0 and CC BY-NC-SA 4.0. The versions, sizes and licences shown next to these names in the mockups are not checked against the real projects.
- A voice backend row stands for this project's adapter for that backend, not for the upstream project. The licence in the row is the licence of the adapter. The RVC row shows the application licence because a first-party adapter is part of the application's code; that says nothing about the licence of the upstream project. The licence in the SoVITS row is sample data.
- Everything else is a placeholder: "Pitch model A", "Content model A", "Vocoder A 44.1 kHz", "Vocoder B 44.1 kHz", the voices "Mint VCV" and "Jade v2", the plugin "Lyric tools", the publisher "Example Voice Lab" and the host `models.example.org` (a name under a domain reserved for examples, not a real source).
- The hardware is sample data as well. The two devices are called "GPU 0" and "CPU", their memory sizes are round numbers (16 GB and 32 GB), and every load and memory reading is made up; no product and no model is named or meant. Two more made-up readings show what high readings look like. The lane names (cuda13, cuda12-legacy, dml, cpu) are this project's own names for the ways a model can run on the hardware. They are four of the lanes ADR-0010 defines; which lanes a lane strip shows is the rule of section 12.
- Five variants of the sample project exist for state screenshots only. In one the notes of the piano recording were extracted, so that an audio track can be seen as a reference, a dense one without lyrics; in a second those notes are sixteenths and thirty-seconds, a reference whose notes start close together; in a third no other track has notes; in the last two one of the voices has a passage of short notes with longer lyrics, so that a reference whose lyrics do not fit their notes can be seen. The project the 24 screenshots show is never changed.
- Two licence facts are not sample data. The application code is licensed GPL-3.0-or-later, and its built-in code parts (the UTAU backend and the built-in effects) carry that licence in the component manager, as do first-party adapters. The plugin SDK is licensed MIT OR Apache-2.0; the component manager says so in the header of its "Script plugins" group. The theme row and the three interface language rows show GPL-3.0-or-later as well, but for them the licence is sample data under the rule above: the licence of themes and translations is an open question of ADR-0017.
- The three interface languages (Japanese, English, Simplified Chinese) are built into the application. The component manager keeps the category "Themes and languages" and shows the three languages as built in, not as things to install.

## 1. Concept

Hisui means jade and nuri means lacquer. The window is drawn as a set of lacquer pieces, flat: no texture, no gradient, no blur. Depth comes from tone steps, 1 px rims and hairlines only. Five rules carry the look.

1. Lacquer. Grounds are flat layers. A jet bezel holds the title, status and tab strips and every well. The work canvases are deep tinted trays: an indigo tray for the arrangement, a jade tray for the voice. The furniture has two materials. The work furniture (tool bars, rulers, track headers, track strips, lists) is the jade-grey of the icon ground. The side furniture and the output side (the inspector, the side bar of the component manager, the stage strip, bus strips and the master) is slate. A bar or header carries a 1 px light rim along its top; a title bar carries a 1 px jade line along its foot.
2. Glaze and porcelain. Content is glazed in its identity colour: notes, vocal clips, the heads of track headers and of mixer strips. The hero of a pane, the thing that is selected, is a pale porcelain plate with ink on it: the whole selected note in the roll, the name of the selected clip in the track view.
3. Ivory. What the hand moves is ivory, lit from above: a light top edge, a shaded lower edge, a dark outline. Keys, fader caps, slider thumbs and switch thumbs are one family. Buttons are flat plates of the furniture they sit on, with a hairline; the one primary action is a lit jade key cap.
4. Displays. What is read as a live number or as a state is a dark window. Live numbers are set in jade ink over a jade sill, in a display face of their own with squared figures and cut corners (section 4.2); the one large number of a window, the position, is set in soft mint.
5. Inlay. Pearl hairlines are the inlay: the Japanese corner brackets around tags and around the wordmark, the edge of the selected clip, the zero mark of a fader. Jade lines are the second inlay: the foot of a title bar, the frame of the master.

One light is added to the stage: the follow spot. The phrase that holds the selected note is a little lighter than the rest of the roll and carries a thin jade lamp bar on the ruler. It follows the selection, never the playhead.

The palette comes from the project's own icon: a dark green-grey ground (the work furniture), a jade ring (structure: switched-on controls, the frame of the master, the primary action), a mint arc (the live signal: the computed pitch curve and the keyboard focus edge, and nothing else) and a pale note glyph (the note in your hand: the porcelain hero).

Where each part comes from:

| Source | What version 3 takes from it |
| --- | --- |
| Version 1 | A keyboard that reads as a keyboard; a selected note that is plainly the hero; clips in identity colours; the LED meter ladder; the jade frame of the master; the mint position readout; bracket tags and cut corners |
| Version 2 | The answers to the measured causes: every pane on its own ground, the full mint rationed to two jobs, no hatch and flat empty areas, few vivid marks, dark edges on saturated lines, the 13 px type scale with at most 14 text styles, the contrast floors, the motion rules, the token-driven kit and its checks |
| Lacquerware concept (the base) | The jet bezel, the tinted trays and the jade-grey furniture; the corner brackets on the wordmark and on tags; the pale porcelain selected note; the larger position readout; mixer strip heads in the identity colours; vocal clips glazed and audio clips unglazed; rows of the roll as two steps of one jade |
| Concept "Hisui, refined" | The keyboard (light ivory natural keys with a shaded front face, near-black sharp keys that cast a shadow) with the pitch labels left of the keys; the look of every touch control; the lit primary plate; the dark displays with jade ink; the two-tone wordmark; the jade line under the title bar |
| Concept "Butai" | The follow spot and its lamp bar |
| Decisions of the project lead on open points | The pitch curve is drawn in ink over the hero plate; audio clips keep a neutral body with the identity colour in band and waveform; whether the hero is obvious is judged by eye, the salience model is a hint, and the plate is not made garish to satisfy it |
| The comfort audit and the art critique of the first build | Slate side furniture, so that no window is one field of green; a neutral follow spot; states with no note selected; glazed heads on track headers; hollow control points; quieter meter readings; the component manager in the materials of the other windows |

Six working rules stay from the earlier versions:

1. Places, not one field. Every pane has a ground of its own; a lightness step and a lean of hue say where you are (section 3.2).
2. One hero per pane, and a rationed signal. The full mint is the pitch curve and the keyboard focus edge only (section 3.4).
3. Angular. Radii are 0 or 1 px. Character comes from 45 degree cut corners, drawn brackets, hard offset shadows, a real keyboard and segmented meters, not from rounding, blur or glow.
4. Information stays visible. Names, backend tags, levels, positions, versions, licences and statuses are on screen at rest, never only on hover, and a smaller window does not drop a section that fits.
5. Three languages as equals. Every string is laid out to fit in English, Japanese and Simplified Chinese; lyrics are drawn in the lyric's own language whatever the interface language is.
6. The theme is data. Colours, type, sizes, shapes, scales, layers and motion live in `tokens.json`; CSS variables are generated from it and components may not contain a colour literal, a spacing value off the scale, or a literal opacity or mix ratio.

## 2. Version 3 in short

| Part | Version 2 | Version 3 |
| --- | --- | --- |
| Frame and grounds | A near-black bezel, neutral grey furniture, three tinted screens about L* 18 to 21 | A jet bezel (L* 5), jade-grey work furniture (L* 20 and 24), slate side furniture (L* 22 and 24), deep trays (indigo L* 17, jade L* 13); the detached piano roll is the lit stage (L* 22) in a slate frame |
| Rows of the roll | Jade natural rows beside near-neutral sharp rows, two colours | Two steps of one jade: sharp rows a little deeper and greyer than natural rows (dE00 1.5 to 1.6) |
| Keyboard | Dim natural keys (L* 40), labels in a gutter | Ivory natural keys (L* 62) with a shaded front face, near-black sharp keys with a cast shadow, labels in a gutter left of the keys, a 2 px dark line before the roll |
| Selected note | Its own colour one step up, a mint head, a white lyric | A pale porcelain plate in the hue of its track with an ink lyric; the pitch curve crosses it in ink |
| Selected clip | A neutral edge, a lifted body, a mint head in the focused pane | A lighter glazed body, a pearl hairline, its name on a porcelain plate; in the focused track view the hairline is the keyboard focus edge |
| Clips | Dark bodies near neutral, identity as a 2 px band | Vocal clips glazed in the identity colour (C*ab about 22); audio clips unglazed (the furniture grey) with the identity in band and waveform; bands 3 px |
| Track headers | One row on the desk with an identity band | A head in the material of the track (glazed for a voice, black lacquer for audio and buses) over a control line on the desk |
| Touch controls | Dark fader caps with a jade mark, light thumbs, a deep jade primary button with a light label | One ivory family (fader caps, slider and switch thumbs, keys); the primary action a lit jade key cap (L* 66) with an ink label; mute and solo as tinted plates with a coloured edge |
| Numbers and states | Primary text in wells | Dark displays with a jade sill: live numbers and read-only states in jade ink, the position at 26 px in soft mint; live numbers in a display face of their own |
| Stage light | A ground one step lighter in the focused pane | The same, and the follow spot, a neutral lift on the phrase of the selected note |
| Mixer | Neutral strips with identity bands | Strip heads glazed in the identity colour (black lacquer under a band for audio tracks and buses), a sunk well for fader and meters, a display foot; track strips on the jade-grey desk, bus strips and the master on slate, a jade inlay frame round the master |
| Component manager | Flat rows with bracket tags, a tinted notice | A black lacquer head on the detail pane, displays in jade ink for what is read as state, the hardware a component runs on as a strip of lane cells, a porcelain tile on the selected row, a quiet notice |
| Brand | Wordmark in one tone | Two-tone wordmark between corner brackets; a jade line under the title bar |
| Comfort targets | The fifteen targets as first written | The same fifteen with the values recalibrated by the project lead (section 10.2); all pass, the green share counted of the chromatic pixels |

Added after the approval (sections 17 and 18). Ghost notes are translucent and carry their lyrics, and a References choice in the tool row of each roll says which tracks are shown (section 8). The interface says "Hardware" where it said "GPU lane" (section 13). The hardware panel of the component manager and the status bars of the main window and of the detached roll show how much of each device is in use and how much is left (section 6; how it changes, section 9). Nothing else of the approved version changed, with one exception that the additions needed: a row of the component list that needs no hardware reads "Not applicable" where it read "No GPU needed". The hint in the status bar of the detached roll, which the first build of the additions had shortened, has its approved wording again.

Changed last (section 19). The live readings of the displays are set in a display face, Oxanium, and the mockups draw it from its font files; the micro numerals of rulers and scales, positions in a field and file hashes stay in the monospace. A unit stands apart from its reading in the interface face, muted, in every display; the infinity sign of a silent level is the icon of the set; and the transport readout keeps the field widths it was approved with, so no tool moved. The decisions of the project lead on the open points are applied. Inside a dense run of ghost notes every note start is marked where the starts are 9 px apart or more; below that the marks are left out, and zooming in shows them. A ghost lyric that does not fit its note runs past it, is shortened only before the next lyric and then carries a small cut mark. Three points of the hardware display are accepted as designed, and four strings are reworded.

## 3. Colour

### 3.1 Palette and roles

Tokens have two tiers. `palette.*` holds named primitives; `color.*` holds roles that point at primitives. Components only read roles. A second theme (light, high contrast) would be another data file with the same roles.

| Primitive group | What it holds |
| --- | --- |
| `palette.ground` | The lacquer layers: bezel, gap, sunk; the indigo tray (`water`); the jade tray (`jade`) and the lit stage, each with a shade step for the sharp rows; slate and its lit step; the jade-grey furniture (`desk`, `chrome`, `control` with hover and pressed steps) and the slate furniture (`deskSlate`, `chromeSlate`, `controlSlate`) |
| `palette.edge` | Hairlines and dividers, the dark edge of light marks, the 1 px rim of a bar |
| `palette.paper` | Text: soft white (lyrics), primary, secondary, muted, disabled; and ink, the dark text on a pale or jade plate |
| `palette.ivory` | The touch family: light #A6B2AE (L* 71.6), base #8E9996 (L* 62.3), shade #6D7875 (L* 49.5) |
| `palette.jade` | Structure: shade #1B3F33, deep #1C4C3C, base #287057 (the ring of the icon), mid #3FA882, plate #46B38C, line #94D1B8, pearl #A2C3B5 |
| `palette.mint` | The signal: base #52FFC0 and soft #7BE2B8 |
| `palette.sakura`, `fuji`, `kohaku`, `shu`, `sora` | Pink (now), violet (ranges), amber (hand-drawn pitch, caution), vermilion (error, over), sky blue (information) |
| `palette.lamp` | The lamp colours of meters and small lamps, each with a gap step and a tip step (the reading, one step lighter than its lamp), a calm jade for insert lamps, lane lamps and the progress bar, and a calm amber with its darker step, the same step down from the lamp amber as the calm jade is from the lamp jade, for a hardware reading that is high |
| `palette.key` | The keyboard: natural, its light edge and its shade (the ivory family), sharp #202523 with its edge #353C3A, and the bed |

Names follow Japanese colour words so that they are easy to talk about. Identity colours: hisui (jade), sora (sky), kaki (persimmon), wakaba (leaf green), akane (madder red), ayame (iris), asagi (pale blue-green), hai (ash).

### 3.2 Pane grounds

Every pane takes its ground from one role in `color.pane.*`, and each role points at one primitive in `palette.ground.*`. Nothing else paints a ground, and no ground carries a texture.

| Family | Roles in `color.pane.*` | Primitive | Hex | L* | C*ab | Lean |
| --- | --- | --- | --- | ---: | ---: | --- |
| Bezel | `titleBar`, `statusBar`, `tabStrip`, `well`; also the displays, the meter wells, lacquer heads and the bed of the keys | `ground.bezel` | #111212 | 5.4 | 0.4 | Jet, neutral |
| Gap | `rest` (the empty area of the mixer) | `ground.gap` | #1D1E1E | 11.2 | 0.5 | Neutral |
| Indigo tray | `trackView`, `componentDetail`, `faderWell`; lit: `lit.trackView` | `ground.water`; `ground.waterLit` | #1F2B31; #212D33 | 16.7; 17.6 | 6.5; 6.4 | Indigo (hue 239) |
| Jade tray | `rollNatural`, `rollSharp`; lit: `lit.rollNatural`, `lit.rollSharp`, `masterWell` | `ground.jade`, `ground.jadeShade`; `ground.jadeLit`, `ground.jadeLitShade` | #1A231F, #19201D; #1B2521, #1A221F | 12.7, 11.5; 13.6, 12.4 | 5.3, 4.1; 5.6, 4.5 | Jade (hue 165) |
| Lit stage (the detached roll) | `stage.rollNatural`, `stage.rollSharp` | `ground.stage`, `ground.stageShade` | #2A3731, #28332E | 21.7, 20.1 | 7.2, 6.1 | Jade |
| Slate | `lanes` (parameter lanes and the phoneme row) | `ground.slate` | #21252C | 14.6 | 5.2 | Blue slate (hue 272) |
| Lit slate | `stage.lanes` (lanes and phoneme row of the stage), `notice` | `ground.slateLit` | #2A2D32 | 18.4 | 3.7 | Slate |
| Desk | `trackHeaders`, `componentList`, `mixerStrip`; the label gutter of the keys | `ground.desk` | #2C3331 | 20.5 | 3.5 | Jade-grey |
| Chrome | `toolBar`, `ruler`, `panelHeader` | `ground.chrome` | #343B38 | 24.1 | 3.8 | Jade-grey |
| Slate desk | `inspector`, `sideBar`, `busStrip`, `stageStrip`, `stage.keyGutter` | `ground.deskSlate` | #303439 | 21.5 | 3.8 | Slate (hue 263) |
| Slate chrome | `panelHeaderSlate`, `masterStrip`, `stage.ruler` | `ground.chromeSlate` | #363A3F | 24.2 | 3.7 | Slate |
| Sunk | `surface.overlay` (menus and popovers) | `ground.sunk` | #1D2321 | 13.1 | 3.3 | Jade-grey |

Two furniture materials. The jade-grey furniture is where the work is arranged: tool bars, rulers, track headers, the track strips of the mixer, the component list. The slate furniture stands beside the work and at its output: the inspector, the side bar of the component manager, the stage strip of the detached roll, bus strips and the master. The two have the same steps (a desk, a chrome for headers, a control plate) at nearly the same lightness and chroma; only the hue differs, by about 90 degrees. A section header and a control plate take the step of the furniture they sit on, so a slate panel is slate all through (kit: `.slate`). This is what keeps a window from being one field of green: in the first build the jade tray, the jade-grey furniture and the ivory were 78 to 83% of the chromatic pixels of the main window at 1280 by 800 and of the detached roll (section 10).

What the neighbours measure (CIEDE2000 between the two grounds, and the lightness step of the first against the second):

| Pair | dE00 | dL* |
| --- | ---: | ---: |
| Title bar or tab strip against the track view | 9.3 | −11.3 |
| Track view against track headers | 5.8 | −3.8 |
| Track view against its ruler | 7.7 | −7.4 |
| Track view against the lit docked roll | 7.0 | +3.1 |
| Track view against the inspector | 5.1 | −4.8 |
| Lit docked roll against the inspector | 9.5 | −7.9 |
| Lit docked roll against the phoneme row and the lanes | 9.2 | −0.9 |
| Lanes against the inspector | 4.9 | −6.9 |
| Lit stage against its ruler (detached roll) | 9.5 | −2.5 |
| Lit stage against its phoneme row and lanes (detached roll) | 10.1 | +3.4 |
| Side bar against the component list; bus strip against a track strip | 5.5 | +1.0 |
| Detail pane against the component list | 5.8 | −3.8 |
| Track strip, bus strip, master strip against the empty area | 7.4; 7.6; 9.4 | +9.4; +10.3; +13.1 |
| Empty mixer area against the status bar | 3.6 | +5.8 |
| A jade-grey panel against its own section headers and tool bar | 2.6 | −3.6 |
| A slate panel against its own section headers | 1.9 | −2.7 |
| A lit ground against the unlit ground of its family | 0.6 to 0.7 | +0.9 |

Rules, all checked by the comfort lint (CT-01, CT-10, CT-11):

- Adjacent work areas differ by dE00 4 to 12 and never share a ground; the smallest pair measured on the screenshots is 5.1 (the track view against the inspector) and the largest 10.1 (the lit stage against its lanes). Every work area differs from the frame bars by dE00 3 or more (3.6 measured, the empty mixer area against the status bar).
- Chroma caps: frame, desk and chrome grounds C*ab 4 or less (3.8 used, by the chrome and by the slate desk); canvases 7.5 or less (7.2 used, by the lit stage).
- No single colour covers more than 45% of a page (32.5% measured, the desk in the component manager).
- Of the chromatic pixels of a window, at most 70% lie in the green-cyan hue band, and at most 40% are dark pixels of one 35 degree hue band. Measured: 50 to 66% and 12 to 35% (section 10.3). Every window is held to these limits.
- No ground of the palette lies near the chroma floor from which a pixel counts as chromatic: the two bezel greys are far under it (C*ab 0.4 and 0.5), every other ground is clearly tinted (C*ab 3.3 or more). A ground near the floor would let a share turn on a rounding step.
- A section header is a quiet step on its own panel (dE00 2.6 on jade-grey, 1.9 on slate): it is the same place. The strong steps are kept for the borders between places.
- Text is near neutral, so it does not take on the pane tint.

The rows of the roll. Natural and sharp rows are two steps of one jade: the sharp rows are 1.3 to 1.6 L* deeper and about 1 C*ab greyer than the natural rows, in the tray and on the stage. The two differ by dE00 1.5 (tray) and 1.6 (stage), so the rows read as light and shade of one ground. The first build had near-neutral ash rows beside the jade rows; they differed from the natural rows by dE00 6.1 to 8.1, which is a stripe of two colours across the whole roll, and a luminance measure does not see it. The lint now measures it: the two colours of a large pattern may differ by dE00 3.0 at most (CT-01). As a luminance pattern the rows measure a first-harmonic contrast of 0.077 or less against a limit of 0.12.

The tray and the stage. The docked roll is a deep tray (L* 13.6 when lit). In its own window the roll is the lit stage (`.pr--stage`, L* 21.7), and everything round it is slate: the tool bar, the stage strip, the ruler, the lane heads, the key gutter, and the lanes on the lit slate. So the stage is the one jade place of that window. The reasons are measured. A trial of the first build with the deep tray in the detached window, where the roll fills most of the window, failed three checks: the brightest rectangle (the keys) was 5.15 to 5.82 times the window mean against a limit of 5.0, the median lightness of the page was L* 14.6 against a range of 15 to 22, and 40 to 43% of the window were dark pixels of one hue band against a limit of 40%. And with jade rows and jade-grey furniture all round, the first build measured 80 to 83% of the chromatic pixels of that window in the green-cyan band, against 70%. With the slate frame (tool bar, stage strip, ruler, lane heads, key gutter) and three lanes it measures 62%, and the brightest rectangle 4.1 to 4.5, or 4.7 with no note selected (section 7). The other way to pass the hot-spot limit, natural keys darker than L* 62, was ruled out by the project lead.

Grid lines are light, not colours. A bar line is the primary text colour at 8% over whatever row it crosses, a beat line and the tint of a C row the same colour at 3%, a subdivision line at 2%. Lines finer than a beat are drawn only when they are 48 px or more apart (`layout.subdivisionMinSpacing`); at the zoom of the mockups they are hidden. The track view draws every bar at 2% and every fourth bar at 5%. The lane of the selected track is the tray one small step lighter (the primary text colour at 3.5%, `trackView.laneSelected`); it keeps the hue and the chroma of the tray (C*ab 6.1).

The focus mark. The pane that has the keyboard focus shows a 2 px soft-mint line on its active tab or header (`color.selection.focusMark`, `size.focusMark`); a pane without focus shows the same line in a neutral grey (`color.selection.idleMark`). Two smaller cues go with it: the playhead flag is filled in the focused pane and hollow in the others, and the ground of the focused pane is one step lighter (`color.pane.lit.*`, about 0.9 L*). In the 24 screenshots the roll has the focus; `shots/states/` (rendered by `tools/shoot.py`, not kept in the repository) shows the main window with the focus in the track view.

Resting areas. An empty area (the empty part of the mixer, the area below the last track, an empty bus lane, a free place below the last insert of a strip) is a flat ground with no outline. The empty mixer area has a ground of its own, a dark step between the bezel and the strips, with one action ("Add bus").

### 3.3 Controls, borders and text

| Role | Hex | Used for |
| --- | --- | --- |
| `surface.control` | #373E3C | On jade-grey furniture: buttons, selects, neutral chips, insert and send slots, lit lane cells; the hovered row of a menu |
| `surface.controlSlate` | #393D42 | The same plates on slate furniture: the controls of the inspector, of bus strips and of the master, the stage slots |
| `surface.hover` | #3C4441 | Hovered buttons and rows |
| `surface.pressed` | #414846 | Pressed buttons, tooltips |
| `surface.overlay` | #1D2321 | Menus and popovers: a sunk ground, darker than the desk |
| `surface.selected` | #1B3F33 | Selected rows, the control line of the selected track header |
| `surface.scrim` | #111212 at 70% | Behind dialogs (specified, not drawn in the mockups) |

| Role | Hex | Used for |
| --- | --- | --- |
| `control.onPlate`, `onEdge`, `onGlyph` | #1B3F33, #3FA882, #DCE1DF | A switched-on button, check box or switch: a dark jade plate, a jade edge, a glyph in the primary text colour |
| `control.primaryPlate`, `primaryEdge`, `primaryShade`, `primaryLabel` | #46B38C, #94D1B8, #287057, #15201B | The primary button: a lit jade plate (L* 66), a pale top edge, a deeper jade outline and foot, an ink label; pressed: #3FA882 |
| `control.thumb`, `thumbShade`, `thumbEdge` | #A6B2AE, #6D7875, #111212 | Slider thumbs: ivory, a shaded lower edge, a dark outline |
| `control.switchThumb`, `switchThumbOn` | #6D7875, #A6B2AE | The thumb of a switch: shaded ivory when off, light ivory when on |
| `control.faderCap`, `faderCapEdge`, `faderCapShade`, `faderCapMark` | #8E9996, #A6B2AE, #6D7875, #0F1211 | The fader cap: ivory, a light top edge, shaded ribs and lower edge, a dark groove where the value is read |
| `control.lampOn`, `progress`, `progressGap` | #5C9D83, #5C9D83, #497F69 | The lamp of an insert slot that is on and of a lane that is ready, the sill of a lit lane cell; the lit part of the progress ladder and its gap |
| `display.ground`, `edge`, `ink`, `value` | #111212, #1C4C3C, #94D1B8, #7BE2B8 | The displays: dark window, jade sill, jade ink for live numbers and read-only states, soft mint for the position |
| `selection.plate`, `plateInk` | #AFDFCB, #15201B | The porcelain tile on the selected row of a list (the plate of the default identity) |
| `usage.well`, `own`, `other` | #111212, #BDC2C0, #808B87 | A usage bar: the dark well, the light fill for what UtaiEditor itself uses, the darker fill for every other program (section 6) |
| `usage.ownHigh`, `otherHigh`, `highInk` | #AE8B54, #8C7046, #AE8B54 | The two fills of a usage bar while its reading is high, the calm amber and its darker step; and, in a display, the number of that reading (section 6) |

| Role | Hex | Used for |
| --- | --- | --- |
| `border.subtle` | #363E3B | Row dividers on the desk, the border of a disabled control and of a slot that offers to add, the sill of an unlit lane cell (decorative) |
| `border.canvas` | The primary text colour at 4% | Row lines on the canvases (decorative) |
| `border.default` | #48524F | Control borders at rest, panel dividers (decorative) |
| `border.strong` | #808B87 | Outlines that must be seen: check boxes, hovered controls, popovers, the open stage slot, the default bracket of a tag |
| `border.focus` | #52FFC0 | Keyboard focus: a crisp 2 px edge on a control, no glow |
| `border.dark` | #111212 | The dark edge of light marks, dividers between mixer strips, the outline of ivory parts |
| `border.rim` | The primary text colour at 8% | The 1 px light rim along the top of a tool bar, a panel header and a section header |
| `inlay.line`, `inlay.frame` | #A2C3B5, #287057 | Pearl hairlines (brackets of the wordmark, the edge of the selected clip, the zero mark of a fader, the C tick of the keys); jade lines (the frame of the master, the line along the foot of a title bar) |

| Role | Hex | Used for |
| --- | --- | --- |
| `text.primary` | #DCE1DF | Names and titles, values in fields, the title of a notice, the label of a control that is hovered, pressed or switched on |
| `text.secondary` | #BDC2C0 | The label of a button, select, check box or form row at rest, the running text of notices, insert names, phoneme hints, tag and chip text, key names |
| `text.muted` | #A5AAA8 | Captions, units, hints, the second line of a row or a menu item; in a component row everything but the name; the lyric of a ghost note (`pianoRoll.ghostText`). On hover and pressed surfaces the kit raises it to secondary |
| `text.disabled` | #6A706E | Disabled controls only (exempt from the contrast target) |
| `text.ink` | #15201B | Dark text and marks on a jade or porcelain plate: the label of the primary button, the icon on the tile of a selected row; each identity colour has its own ink for its plate (`plateInk`, the same value for hisui) |

Three tiers of light text, each with a job, as in version 2: the primary colour says what a row is called and what a field holds, labels of controls and running text are one tier lower, captions and second lines one more. Primary text stays inside the APCA window of the comfort targets: a magnitude of 75 or more on every surface it is used on and 90 or less everywhere (75.9 to 87.2 measured from the tokens). Lyrics on notes are a soft white, #E9EDEB (`pianoRoll.noteText`). The lyric of a ghost note is the muted colour: it is reference content, and the one text that is held to 3:1 and not to 4.5:1 (section 8).

### 3.4 Accents and the signal budget

| Role | Hex | Job |
| --- | --- | --- |
| `accent.signal` (mint) | #52FFC0 | The full signal. Two things use it: the computed pitch curve and the keyboard focus edge (`border.focus` on a control; `selection.focusEdge`, the hairline of the selected clip in the focused track view) |
| `accent.signalSoft` (soft mint) | #7BE2B8 | "Live, here, fine": the position readout, the focus mark of the focused pane, the bar of a selected row, the arc of the brand mark, the "ok" status, the solo button when solo is on |
| `accent.structure` (jade) | #287057 | The frame of the master strip, the line along the foot of a title bar, the outline and foot of the primary button |
| `accent.structureHigh` | #3FA882 | Slider fill, the lamp bar of the follow spot, the ring of the brand mark, the band of the lacquer head of a detail pane; the same jade is the edge of a switched-on control, the pressed primary plate and the identity band of the default track |
| `accent.now` (pink) | #FF7EA8 | Now: the playhead, its flag, and the marker of a pane that stopped following. Nothing else is pink, and no track or lane colour is |
| `accent.range` (violet) | #A794FF, dim #8070D5, fill at 6% | Ranges: the loop range (full violet bar and edges, a faint fill under the clips) and the part boundary in the roll (dim violet) |
| `accent.manual` (light amber) | #FFD27A | Pitch drawn by hand: the segments a person drew, and the 1 px outline of their hollow control points |
| `accent.lineEdge` | #0F1211 | The 1 px dark edge on both sides of a saturated thin line, all round the playhead flag and round every note, the dark ground under a control point or a curve joint, the dark line outside the focus edge of a clip |

The signal budget. The full mint covers at most 0.15% of a window and appears in at most two panes (CT-07). In the 24 screenshots it is in the roll only, as the pitch curve, and covers 0.05% or less. In the state screenshot with the focus in the track view it is in two panes, the pitch curve of the roll and the focus edge of the selected clip, 0.07% together. A script audits the tokens: no role other than the pitch curve and the focus edge may resolve to a colour near the full signal. Nothing glows: there is no blurred shadow on any element.

Saturated marks never meet another saturated hue edge to edge. The playhead, the loop edges and the part boundary carry a 1 px dark edge on both sides; the playhead flag carries the same edge all round; a pitch curve carries a dark halo, 1.5 px on each side, that ends in round caps and so reaches past the ends of the curve; where a computed and a hand-drawn segment join, and under each control point, a small dark ground separates the two hues; a control point is hollow, a 1 px outline round a dark centre; the lamp bar of the follow spot begins 4 px after the phrase start, so it never touches a part boundary that stands there. The lint checks this for shapes of any size over the eight neighbours of every saturated pixel. Notes, lyric plates, rims and curves are inside the count; only the pixels of text glyphs and of icons, and the meters, are left out (CT-09, section 10.4).

The pitch curve at a lyric and at a handle. A lyric stands on a plate that lies above the curve, so a curve never crosses a glyph; the plate carries the lit rim of its note. A handle, the control point of a hand-drawn part on its dark ground, lies above the curve as well. Five rules follow from that. They are written in `layout.curveRules` of the tokens and drawn by the page script.

- The coloured stroke stops 2 px before every lyric plate (`layout.curvePlateGap`), on whole pixels, and its halo runs on under the plate. Where a curve goes under a lyric it ends in a dark cap, and its colour touches neither the rim nor the body of the plate. Until this revision the stroke ran up to the plate, and where a curve entered a note at its upper left corner, mint or amber stood directly on the rim (section 10.4).
- A curve is drawn in pieces. A piece is a run of the curve between two things that hide it or end it: a lyric plate, the ground of a handle, the end of the curve. A piece shorter than 6 px (`layout.curveMinPiece`) that ends at a plate or at a handle is not drawn, and neither is its halo: it would be a loose dot. This leaves out the first pixels of a phrase, which rise from below into the lyric of the first note, and any sliver between a lyric and a handle.
- The dark break at the joint of a computed and a hand-drawn part is drawn only between two pieces that are drawn. A hand-drawn part ends at its last handle, and begins at its first, when less than 6 px of it would show beyond the handle; the computed curve then runs from the handle on.
- Handles lie in a layer above the lyric plates, so a handle is never cut by a plate, and the 2 px of dark ground round its outline keep the outline apart from a rim.
- A control point never covers a lyric (`layout.curveRules.lyricClear`). The point stands where it was set, because its place is its value; the lyric moves. When the ground of a handle would reach a lyric plate, or the 2 px gap round it, the plate slides to the right along its note, on whole pixels, until it is clear. When the note has no room right of the handle, the plate stands in the row above the note, flush with its left edge, or in the row below when a handle takes the row above. The plate is placed in one frame. While a point is dragged the plate moves aside once, when the handle first reaches it, and returns to its place only on drop, so it does not flip back and forth under the pointer. The version before allowed a handle to cover part of a glyph and asked whether that was acceptable (former question 26 of section 16); it is not. In the 24 screenshots the sample control points stand clear of the lyrics; the state `piano-roll-window.moved-plate` sets a point where a lyric stood and shows the plate that slid aside.

The curve over the hero plate is drawn in ink, without a halo, and none of this applies to it (section 8).

### 3.5 Status and state colours

| Role | Mark | Plate | Meaning |
| --- | --- | --- | --- |
| `status.ok` | #7BE2B8 | #173A30 | Installed, ready, verified, in use; solo is on |
| `status.info` | #6CC4FF | #19384D | Update available, information |
| `status.warning` | #FFB347 | #40311A | Not bundled, caution; mute is on |
| `status.error` | #FF6B57 | #47231F | Failed, over |
| `status.neutral` | #BDC2C0 | #373E3C | Not installed, built in, inactive |

A status is never carried by colour alone, and a status colour is used sparingly:

- A chip is neutral text and a neutral icon on a quiet plate; the status shows as the tint of the plate and a 2 px edge in the status colour. In a component row the word of a chip is muted; the edge, the tint and the icon still carry the status.
- A notice is a quiet slate plate (`pane.notice`) with a hairline. Its kind shows as a 3 px band along its left edge and as its icon, both in the status colour, and is said in words by its title, semibold in primary text. The body is secondary text. No tinted fill and no coloured text: in the first build the caution notice, a brown plate under an amber title, was the heaviest block of the component manager.
- Status marks are 6 px squares, hollow and neutral at rest. A lane or a source that is ready shows a small lamp in the calm lamp jade, the lamp of an insert slot that is on (`.dot--on`). A filled status colour is kept for states that need attention.
- A level over full scale is shown three ways: the over lamp above the meter is lit (steady, never blinking), the Peak hold value itself turns vermilion and gains a warning icon, and the status bar counts the tracks that are over.
- Hardware usage is neutral. A usage bar is two greys and its number keeps the ink of its place: a load of 40% is neither good nor bad, so it has no status colour. A reading turns to the calm amber only when it leaves the user short (section 6): memory at 90% of its total or more, or other programs taking half of a device or more. The load UtaiEditor itself causes never does: a device that is busy rendering is doing its job, and a warning that showed on every render would teach users to ignore it. While a reading is high three things say so, as for a level over full scale: the two fills of its bar are amber, a warning icon stands before the name of its device, and in the hardware panel the number itself takes the amber; the tooltip names the cause in words. The amber is the calm step of the lamp amber (#AE8B54 over #8C7046), not the caution colour of a chip, and the icon is neutral, as every icon at rest: drawn with the caution colour, a window in which every reading was high counted six elements near the peak of the salience map, against a limit of five (section 10.4).
- Mute on is an amber-tinted plate with an amber edge and glyph; solo on is the same in soft mint. A muted track also fades: its identity band and its clip keep half of their colour (`mix.mutedClip`). Its name keeps the primary colour (section 16, decision 10).

At rest a window shows at most four vivid point marks of 10 px or less (CT-08); the mockups show none to two.

### 3.6 Identity colours for tracks and lanes

Each identity colour has fourteen steps. `line` and `mid` are the two light steps of the earlier versions; the others are computed by `tools/make_palette.py`, each at one lightness and chroma for all eight hues, so no track is louder than another.

| Step | L*, C*ab | Used for | hisui | sora | kaki |
| --- | --- | --- | --- | --- | --- |
| `line` | as given | Tag brackets, lane curves; at 12%, the faint edge of a ghost note | #94D1B8 | #7CCBFF | #EB8F4D |
| `mid` | as given | Identity bands (3 px) on vocal clips, track headers and mixer strips, and on the rows of the References popover | #3FA882 | #4E9ECF | #CD8654 |
| `rim` | 55, 30 | The lit top edge of a note | #499176 | #468AB5 | #AA7958 |
| `sel` | 44.5, 25 | A further selected note beside the hero | #3B745E | #386F91 | #886146 |
| `fill` | 41, 25 | Note bodies | #326B56 | #2E6687 | #7F583E |
| `bodySel` | 34.5, 23 | The body of the selected vocal clip | #275A48 | #235674 | #6C4A32 |
| `body` | 29.5, 22 | The body of a vocal clip, the head of its track header and of its mixer strip | #1D4E3D | #174A66 | #5E3E29 |
| `wave` | computed | Note thumbnails on `body`, 3.15:1 | #68A089 | #6A9ABC | #B58C70 |
| `waveSel` | computed | Note thumbnails on `bodySel`, 3.15:1 | #77AF98 | #79A9CD | #C69B7F |
| `bodyAudio` | one grey | The body of an audio clip: the furniture grey for every identity | #343B38 | #343B38 | #343B38 |
| `waveAudio` | computed | Waveform and band of an audio clip on `bodyAudio`, 3.15:1 | #4C9479 | #488DB7 | #AD7C5A |
| `plate` | 85, 20 | The hero plate: the selected note, the name of the selected clip | #AFDFCB | #B2D9F8 | #F4CDB4 |
| `plateInk` | 11, 6 | Text and the pitch curve on the plate | #15201B | #161F25 | #241C17 |
| `ghost` | 62, 12 | The source of a ghost note, a pale, greyed step of the identity colour: at 20% over the row its body, at 16.5% the bridge of a dense run, and at 17.5% the bridge of a run whose note starts are marked and far apart (section 8) | #819C90 | #8499AA | #A89284 |

The other five identities (wakaba, akane, ayame, asagi, hai) follow the same recipe; their values are in `tokens.json`.

- The eight hues and the rule from the earlier versions are kept: an identity line colour must be at least 12 CIEDE2000 units away from each of the four accent lines (mint, pink, violet, light amber) and from every other identity line colour. `tools/contrast.py` measures it and fails when a colour is closer (Appendix B).
- Two materials. A vocal clip is the subject and is glazed: its body is the `body` step under a band in the `mid` step, with its note thumbnail in the `wave` step. An audio clip is backing material and is unglazed: its body is the jade-grey of the furniture for every track, and its identity is inlaid as the band and the waveform. So the voices stand in front of the backing, and no warm hue turns into a brown plate. The lint checks both statements from the tokens: bodies stay at C*ab 25.5 or less (25.4 at most), and the body of a vocal clip stands further from the track view than the body of an audio clip (by dE00 3.3 for the grey identity and 5.6 to 20.2 for the seven hues).
- Waveforms and note thumbnails sit on their body at 3.15 to 3.18:1 for all eight colours and all three pairs (CT-06). While a roll is open, at most a quarter of the track lanes may be covered by pixels of C*ab 25 or more (CT-08); the mockups measure under 6%.
- The four parameter lanes use identity line colours: loudness the asagi line, formant the ayame line, tension the kaki line and breath the wakaba line. A lane curve is a 1.5 px line with a fill under it at 10% (`mix.laneFill`).
- The head of a track header and the head of a mixer strip repeat the material of the track: glazed in the `body` step for a voice track, black lacquer (the bezel) beside or under an identity band for an audio track or a bus. So a track looks the same in the main window and in the mixer, and the arrangement has its colours at its left edge.
- The word "ink" is kept for dark text on a pale plate (`text.ink`, `plateInk`). The two steps of an audio clip were called `ink` and `inkWave` in the first build; they are `bodyAudio` and `waveAudio` now, so that no one takes a body grey for a text colour.
- A warm identity on a vocal track would give a brown clip body and a brown head (the kaki `body` in the table). The sample project has warm hues on audio tracks only, so no screenshot shows it (section 16, question 9).

### 3.7 Colours that sit close together

Some colours with different jobs are near each other on purpose. They are told apart by form and place, not by shade; the measured differences are in section 3.8 and Appendix B.

| Pair | How they are told apart |
| --- | --- |
| Full mint and soft mint | The full mint is only ever a thin curve on the roll or a rectangular focus edge; the soft mint is text, bars and the focus mark |
| Jade ink and soft mint | Both are numbers in a display; the soft mint is the one large number of a window, the jade ink every other live number |
| The jade of the primary plate, of a slider fill and of a lit meter | A plate with a label; a 2 px line that ends in an ivory thumb; a segmented column inside a meter window |
| The hisui band of a clip, the pearl hairline and the porcelain plate | The band is one jade line along the top of every hisui clip; the hairline runs all the way round the selected clip only; the plate is a filled tile behind a name or a note |
| Caution amber and hand-drawn amber | Caution is a chip edge, an icon or the mute button; hand-drawn pitch is a curve with hollow square control points, in the roll only |
| Caution amber and the calm amber of a high hardware reading | The calm amber is only ever the fill of a usage bar or a number in the hardware display; it is the lamp amber of a meter one step calmer, and it stands beside a warning icon and a number |
| Error vermilion and the akane line; info blue and the sora line | A status colour is never drawn as a line on a canvas and never marks a track |
| The loudness bar and the sora line | A meter colour appears only inside a meter, as a lamp colour |
| Dim violet and full violet | Both mean a range; the part boundary is the quiet, permanent one, the loop range the one the user sets |

### 3.8 Measured contrast and distinguishability

Ratios are WCAG 2.x contrast ratios computed by `tools/contrast.py` from `tokens.json` (428 pairs; the full table with the APCA value of each pair is Appendix A and `contrast.json`). The target is 4.5:1 for text and readouts and 3:1 for non-text marks. One text has a range of its own: the lyric of a ghost note, reference content, is held to 3.0 to 4.2:1 against the body of its ghost note on the lit stage of a detached roll and to 3.0 to 5.2:1 on the docked tray (section 8). No pair is outside its limits.

<!-- summary:begin -->
- Primary text: 14.19 in wells, in displays and on the bezel, 12.64 on the empty mixer area, 10.96 on the indigo tray (track view, detail pane, fader wells), 11.63 on the lanes, 10.45 on the lit slate (the lanes of the stage, notices), 9.77 on the desk, 9.47 on the slate desk, 8.68 on chrome, 8.66 on slate chrome, 12.08 on menus, 8.28 on controls, 8.27 on slate controls, 7.58 on hover, 7.09 on pressed, 8.80 on selected rows.
- Secondary text: 10.40 in wells, 8.04 on the indigo tray, 8.52 on the lanes, 7.66 on the lit slate, 7.16 on the desk, 6.95 on the slate desk, 6.37 on chrome, 6.35 on slate chrome, 6.07 on controls, 6.06 on slate controls, 5.56 on hover, 5.20 on pressed, 6.45 on selected rows.
- Muted text: 7.97 in wells, 6.16 on the indigo tray, 6.53 on the lanes, 5.87 on the lit slate, 5.49 on the desk, 5.32 on the slate desk, 4.88 on chrome, 4.86 on slate chrome, 4.65 on controls, 4.64 on slate controls, 4.94 on selected rows.
- The lowest passing text pairs are the soft-white lyric on a further selected note (4.61 to 4.65 over the eight identity colours; specified, not drawn), muted text on a slate control (4.64) and on a control (4.65), and muted text on slate chrome (4.86) and on chrome (4.88). Lyrics on notes are 5.26 to 5.29, ink on the hero plate 11.28 to 11.38, names on vocal clips and on glazed heads 7.16 to 7.23, the ink label on the primary button 6.45 (5.69 when pressed), jade ink in a display 10.79, the position readout 11.99, the over readout 6.70.
- The lowest passing marks are the waveforms and note thumbnails (3.15 to 3.18, held inside their window), the jade line under a title bar (3.17), the line on the active tab of a pane without focus and a control outline on chrome (3.26 each), the lamp of an insert slot and the sill of a lit lane cell (3.44 on slate, 3.45 on jade-grey), a control outline on the slate desk (3.56) and on the desk (3.67), a slider fill on a send row (3.72), the lamp bar of the follow spot on the ruler of the stage (3.89) and of the tray (3.90), the part boundary on the tray and the edge of a switched-on button on chrome (3.90 each), the band of an audio clip on the track view (3.98 to 4.02), the pearl hairline against the body of the selected clip (4.13 to 4.17), the hero plate against the note bodies of its track (4.20 to 4.23) and the primary button against a tool bar (4.42).
- Pairs reported without a target, each held low on purpose or decorative: natural against sharp keys 5.29 (the comfort lint holds their displayed Michelson contrast instead); a natural key against its shaded front face 1.56; the follow spot against the rows beside it 1.16 and 1.17; natural against sharp rows 1.03 and 1.05; the lane of the selected track against the tray 1.09; the body of an audio clip against the track view 1.26; the light top edge of the primary button on its plate 1.49; the jade frame of the master beside the empty area 2.82; the reading of a meter against the lit column below it 1.24 and a lit segment against its gap 1.71; the edge of a neutral chip 3.11; grid lines 1.08 to 1.23; dividers 1.17 and 1.60; disabled text 2.17 and 2.56.
- The lyric of a ghost note, the one text held to 3:1 and not to 4.5:1, over the eight identity colours. On the lit stage of a detached roll: 3.43 to 3.46 on its body on the lightest row (under the follow spot) and 4.08 to 4.11 on the darkest (a sharp row). On the docked tray: 4.21 to 4.25 on the lightest row (the lit tray under the follow spot) and 5.09 to 5.15 on the darkest (a sharp row of the resting tray). Everywhere it stays under the lyric of an edited note (5.26 to 5.29). Reported without a target, each held low on purpose: the edge of a ghost note against its body 1.17 to 1.30; its body against the row it lies on 1.34 to 1.36 on the stage and 1.37 to 1.38 on the tray; its body against the bridge of a run without start marks 1.05 to 1.07, and against the bridge of a run with start marks 1.04 to 1.05; the left edge that marks the start of a note in a run against the free pixel of the row before it 1.58 to 1.76 on the stage and 1.67 to 1.84 on the tray. A ghost lyric that runs past a short note stands on the row there, which is darker than the body: as ordinary muted text it measures 4.54 on the lightest row of the stage, 5.56 on its darkest, 5.78 on the lightest row of the tray and 7.04 on its darkest.
- Added marks and texts: the identity band of a row in the References popover 5.39 to 5.43; the two fills of a usage bar in its well 10.40 and 5.33, and while its reading is high 5.92 and 4.04. The two fills against each other measure 1.95; a dark line stands between them, and the numbers say the same. The amber number of a high reading in the hardware display 5.92; the text of a tooltip 7.09 and 5.20.
<!-- summary:end -->

Colour differences are CIEDE2000 values computed by the same script (Appendix B). The code is tested against published reference pairs on every run.

<!-- difference:begin -->
- Every identity line colour is at least 12.0 away from every accent line and from every other identity line colour. The closest case for each accent: hisui to the full mint 14.1, ayame to the violet range colour 14.2, ayame to the pink playhead 16.0, kaki to light amber 20.4. The closest identity colours to each other: sora and asagi 13.5, kaki and akane 14.2, hisui and asagi 14.7.
- The four accent lines against each other: from 27.0 (pink to violet) to 76.6 (mint to pink).
- Neighbouring colours with different jobs, told apart by form (see "Colours that sit close together" above): soft mint to full mint 7.7, the jade ink of the displays to the soft mint 6.9, the jade plate of the primary button to the jade of a slider fill 3.2, a lit meter column to a slider fill 0.8, the hisui band to the pearl hairline 16.4, the hisui hero plate to the pearl hairline 7.3, caution amber to hand-drawn amber 9.6, the error colour to the akane line 8.8, the info blue to the sora line 2.2, caution amber to the kaki line 13.1, the dim violet of the part boundary to the full violet 12.4. These pairs are reported and carry no threshold.
<!-- difference:end -->

What the checks cover, and what they do not:

- The token tables are computed from token values. They say nothing about a page that uses the wrong token.
- The check built into the pages (section 15) reads the page structure: for each text it composites the background colours of the element's ancestors. It can not see what another layer paints behind a text; it reports how many texts it could not measure, which is none in the 24 screenshots and the 52 state screenshots.
- `tools/pixel_contrast.py` closes that gap on the screenshots themselves: for every text box the page reports, it samples the pixels really behind the text and measures the text colour against them, with WCAG and with APCA. In the 24 screenshots and the 52 state screenshots it measured 13,609 text boxes. Of the texts held to 4.5:1 none is under it and none is over its APCA limit; the lowest ratio is 4.64 (muted text on a slate control) and the largest APCA magnitude is 87.2 (primary text on the bezel). The 460 ghost lyrics of the screenshots that show them, held to 3:1, measure 3.51 to 4.13 on the stage and 4.30 to 4.87 in the docked tray. The page check gives the lower floor to one element only (a `.ghost-lyric` in the grid of a roll that names its ghost note) and writes that into the text box it reports; `pixel_contrast.py` applies it to those boxes and refuses it for a text anywhere else. The box of a ghost lyric is as high as its note, so it holds the top and the bottom edge of the note, which no glyph touches: a colour that is found only in the two top and the two bottom rows of the box is not taken as a ground. Nothing else is left out. An edge that runs through the rows of the glyphs is measured against the floor like any other ground; the design draws none there, because a ghost note gives up the side edge a lyric runs over (section 8), and `tools/ghost_edge_test.py` shows that the page check and this pass both report such an edge when it is left in place. A text that an open popover covers, or cuts with its edge, is not on screen and is left out; the page check tries the centre and the four corners of its first line.
- Nothing here measures the proposed bundled interface faces and monospace: for these all screenshots use stand-in system fonts. The display face of the readouts is the exception: the screenshots draw it from the font files that would be bundled.

## 4. Typography

### 4.1 Scale

Six sizes, two weights, three faces: the interface face for everything that is a word, the display face for the live readings of a dark display, and the monospace for the figures that are printed on the furniture or typed into a field (section 4.2).

| Token | Size | Used for |
| --- | --- | --- |
| `font.size.micro` | 11 px | Latin digits and note names only, in monospace: ruler numbers, tempo and meter marks, key names (C4, C5), the ends of a lane scale |
| `font.size.tag` | 12 px | Latin only: bracket tags, the dB and LUFS scale labels beside a fader, the unit of a lane (dB, st) |
| `font.size.body` | 13 px | Default interface text, the wordmark, and the smallest size allowed for Japanese and Chinese text |
| `font.size.name` | 15 px | Names of tracks in track headers and on mixer strips; readout values (time, tempo, meter), in the display face; the lyric of the selected note in the inspector |
| `font.size.title` | 18 px | The title of a detail pane |
| `font.size.readout` | 26 px | The position readout, the one large display number of a window, in the display face |

Weights are 400 and 600 only, and semibold has a short list of jobs (`font.rules.strongOnlyFor`): the name of the window or document, panel and section titles, the active tab and the selected row of a side bar; bracket tags and the wordmark; the readouts of the transport; the label of the primary action; the title of a notice; the name of a component in its row, a few key values of the detail pane and the values of a state display (lane names, device names and usage readings, version, size); the selected thing (the name of the selected clip, the lyric of the selected note); and track names in track headers and on mixer strips. Version 2 had set track names regular to meet its hot-spot limit; with the recalibrated limit they are semibold again, as in version 1. The title of a notice is semibold in primary text. Line height is 1.35 for interface text and 1.7 for wrapped paragraphs. Bracket tags and lane units are tracked by 0.04 em (`font.tracking.tag`), the wordmark by 0.18 em (`font.tracking.brand`). Numbers use tabular figures in every face, and a negative number is written with the minus sign U+2212, which is as wide as the plus sign and the figures.

Nothing is smaller than 11 px (`font.rules.minimumLatinSize`), and Japanese and Chinese text is 13 px or more (`font.rules.minimumCjkSize`); the page check fails on anything below.

UI scale (`layout.uiScale`). These sizes are the 100% values. The application has a UI scale in four steps, 100, 112.5, 125 and 150%, which multiplies type sizes, fixed sizes, spacing and cut corners together and rounds every length to whole device pixels (a hairline stays one device pixel). It defaults to the scale of the operating system and is offered one step larger on dense displays that are viewed from far; the application can not measure viewing distance, so this is a setting. The mockups are drawn at 100% only; scaled layouts are specified and not drawn.

The style budget, checked by the comfort lint as CT-12: at most 14 text styles a window, counting face, size, weight, colour and tracking, and at most two style switches along a row (track header, component row, form row), both stated in `font.rules`; and, as limits of the lint, at most half of the characters of a window at 12 px or less and at most 20% of the characters in the monospace or the display face in every language. A style is counted by the face it is set in, so the display face brings a style wherever it stands beside interface text of the same size, weight and colour. The counts, as measured (the counts block of section 15 gives them from `comfort.json`): the main window uses all 14 styles, as before, because its two readout styles changed their face and no style was added; the mixer and the detached roll use 9, as before. The component manager uses 11 where it used 9 before the display face: the load and memory readings of its hardware panel (display face, semibold, jade ink) and the parts under them (display face, regular, muted ink) are two styles beside the names and words in the interface face. In the state where one reading is high and another is not it uses 12, the amber number being one more (10 before the display face); where every reading is high it uses 11. The brief of that revision asked for a style elsewhere to be removed for each style the new face adds. None was removed: the project lead accepted the two styles of the component manager, because every window stays within the limit of 14 (section 19). Everything else uses styles its window had: a ghost lyric is the muted body style, the popover of the References choice and the tooltip of a hardware item use the primary, secondary and muted body styles, and the usage numbers of a status bar are the secondary style. That is why a usage number stays neutral in a status bar while its reading is high, where a warning icon and the bar carry the state (section 6), and why the lyric of a ghost note has no dimmer ink of its own (section 8).

### 4.2 Families

| Script | Proposed bundled family | Licence | Stand-in used in the mockups |
| --- | --- | --- | --- |
| Latin | IBM Plex Sans | SIL Open Font License 1.1 (with a reserved font name) | Segoe UI |
| Japanese | IBM Plex Sans JP | SIL Open Font License 1.1 (with a reserved font name) | Yu Gothic UI, then Meiryo |
| Simplified Chinese | IBM Plex Sans SC | SIL Open Font License 1.1 (with a reserved font name) | Microsoft YaHei UI |
| Monospace | IBM Plex Mono | SIL Open Font License 1.1 (with a reserved font name) | Cascadia Mono, then Consolas |
| Readouts (the display face) | Oxanium, in two cuts: Medium and SemiBold | SIL Open Font License 1.1 (no reserved font name) | None. The mockups load the font files that would be bundled |

The first four rows are a proposal carried over from the earlier versions and are unchanged. The last row is decided and built in this revision; the rest of this section after the next paragraph is about it.

Why this family: one design across Latin, Japanese, Simplified Chinese and monospace, slightly squared and technical, which suits the angular shapes. The alternative with the same licence is Noto Sans JP and Noto Sans SC with a Latin companion. This proposal is carried over from the earlier versions. Not verified here: the licence text of the release that would be shipped, whether that licence reserves a font name (the table above gives one, as the earlier versions did), and the file sizes of these families against the bundle target of about 10 to 20 MB; all three have to be checked on the actual release files before the family is fixed. If the licence reserves a font name, the check also says whether the files must be subset or converted to meet the size target: under a reserved font name, a modified file needs a primary font name of its own or the permission of the holder of the name. The stand-in fonts are system fonts used only to draw the mockups; they are not proposed for bundling. In the stand-in faces semibold Japanese and Chinese is drawn heavier than the Latin semibold, most of all in Chinese, where the stand-in has no semibold and draws a full bold; the 15 px track names should be looked at again with the bundled faces.

The display face. Until this revision the live readings were set in the monospace, drawn with the stand-in Cascadia Mono: a programmers' face with a slashed zero, in a window of lacquer, ivory and cut corners. The row of large numbers at the top of the main window, the transport readout, was the part of that window least in its style. The proposed IBM Plex Mono is a programmers' monospace as well, with a dotted zero and a slab on the 1, so bundling it would not have changed that. The readings now have a face of their own.

What it sets (`font.rules.displayOnlyFor`): the four cells of the transport readout (position, time, tempo, meter); the position readout of a detached panel; the readings of a mixer strip and of the master (fader, peak hold, true peak, loudness) and the integrated loudness; and every usage number of the hardware panel: the load and the memory of a device and, under them, the part of UtaiEditor, the part of the other programs and what is free. That is every live number on a dark display, and nothing else. The main readings stand in jade ink (the position in soft mint); the secondary ones, the parts under a reading of the hardware panel, in muted ink. The face never sets a word, a caption, a number the user types, or Japanese or Chinese text, and it never sets a unit: BPM, dB, dBFS, dBTP, LUFS and GB stand apart from their reading in the interface face, muted, in every display, the hardware panel included (`font.rules.displayNeverFor`). The percent sign alone stays attached to its number, in the face of the number.

What stays in the monospace, and why. The micro numerals of rulers, scales and key names (11 px) stay: they are printed on the furniture, not shown by a display, and at 11 px on the chrome the squared figures of the display face grey out (its 3, 5, 6, 8 and 9 differ by openings of one pixel there), while the monospace stays crisp; both were rendered side by side before the choice. The pinned hash stays: it is 64 hexadecimal characters that are compared one by one, the job a monospace is drawn for, and a squared face brings 6 and b, 8 and B, 0 and D close together. Positions and times in a field of the inspector stay: they are what the user typed, not a reading (section 6), and the other faces are not changed in this revision. The usage numbers of a status bar stay in the interface face: a status bar is not a display, and a third readout style there would be a fifteenth text style in the main window. The numbers of a tooltip stay in the interface face for the same reason: a tooltip is not a display.

The candidates. Six families were taken from their releases and inspected; five were drawn on a candidate sheet with the kit of the design, beside the stand-in and the earlier proposal. The sheet, its crops, the list of the candidates and their font files are kept outside the repository. All carry the SIL Open Font License 1.1. It allows the font files to be bundled and redistributed with an application under any licence, GPL-3.0-or-later included, on any system, as files of their own: the fonts stay under their licence, its text travels with them, and they are not sold by themselves. That is this designer's reading of the licence text, not legal advice. The licence file of each release was read, and the licence statement in the name table of each font file.

| Family, release | Character | Figures of equal width | What the sheet showed |
| --- | --- | --- | --- |
| Oxanium 2.000 | A squared technical sans with chamfered corners | By default; plus and minus as wide as a figure | Chosen (below) |
| Barlow Semi Condensed 1.422 | A DIN-like condensed grotesque | With the `tnum` feature | Clear and quiet, but it reads as narrow interface text, not as a display; round where the design is angular; 164 to 169 KB a cut |
| Martian Mono 1.1.0, condensed | A monospace with display character, tall figures | By default (monospace) | Sturdy, but still a programmers' monospace with a slashed zero, the look that was to be left; no infinity sign, with which a silent level was then written (it now takes the icon of the set, below); no semibold cut |
| B612 Mono 1.008 | A monospace drawn for cockpit screens | By default (monospace) | Colon and point take a full cell, so a position reads "11: 2: 240"; wide (135 px for the position, which takes 104 px in Oxanium); two cuts only, a bold for the semibold |
| DSEG7 Classic 0.46 | Seven-segment digits | By default | A novelty that tires: the 1 stands apart in its cell, 0 and 8 differ by one segment; no plus, minus, slash, percent or infinity sign, which fall back to another face, and letters only as seven-segment shapes, in which BPM can not be written |
| Rajdhani 2.000 | A squared, condensed display sans | No, and no `tnum` feature (advances from 0.327 to 0.533 em) | Set aside before the sheet: a readout must not shift when a figure changes. Its release also carries no licence file |

Looked up and not compared. Two more faces with squared forms were looked up as rivals of Oxanium, Saira and Chakra Petch, and with them Azeret Mono and Sometype Mono. For all four the listing of releases and the listing of tags came back empty in that round, so there was no release to take files from and to cite; nothing of them was downloaded, and none was drawn on the sheet. They were not compared, which is not the same as rejected: should the face ever be reconsidered, Saira and Chakra Petch are the first to draw beside it. The owner chose Oxanium on 2026-12-07 (section 19, question 37).

Why Oxanium.

- It is drawn in the language of this design. Its figures are squared and their corners are cut at 45 degrees, the same chamfer that marks the primary button, the active tab and every icon of the set (sections 5 and 11). Beside the corner brackets and the cut plates the readout now looks made for its window; a round or a typewriter face does not.
- It is a display without being a costume. The figures recall the segment displays of the hardware the look borrows its manners from (section 14) and stay ordinary, continuous figures: 0 is an open box and 8 has a waist, 1 has a flag and no foot and 7 no bar, 6 and 9 have open tails. Nothing blinks, glows or imitates a segment.
- It is comfortable on a dark ground. The readings use the Medium and the SemiBold of the family; the lighter cuts, whose strokes fall under one pixel at 13 px and grey out, are not used at all. In jade ink on the display it measures 10.79:1, in soft mint 11.99:1, as before (section 3.8); the face changed, the colours did not.
- It does what a readout needs. The ten figures have one advance width (0.578 em) with no feature switched on, plus and minus are as wide as a figure, and colon and point are narrow, so "11:2:240" and "00:19.453" read as one number each. It holds every character a reading is set in: the figures, colon, point, slash, plus, the minus sign U+2212 and the percent sign. `tools/font_check.py` checks each of these on the font files, and checks that every text the pages set in the face consists of these characters and of nothing else: no unit, no word and no infinity glyph is set in it.
- It is small and free of conditions. Two files of 29 KB each; the licence has no reserved font name, so the files may be subset or converted for the product without a change of name.

The decimal point at 13 px. The point of the face is narrow (0.265 em, 3.4 px at 13 px). In the 13 px readings it stood one pixel from the figures beside it, so that "0.0" and "−13.1" nearly closed up. The point of a 13 px reading now has 1 px of air on each side (`font.family.display.pointSpace`; kit: `.live .pt`, written by `UTAI.reading`). Only the point is spaced, so the figures keep their one width; and because every reading of a column has exactly one point, the figures of a right-aligned column still stand under each other. At 15 and 26 px the point and the colon stand free and are not spaced.

The infinity sign. A silent level reads −∞. The infinity glyph of the face is, at 13 px, a flat box of about 7 by 4 px with two holes, and reads like a zero. It is not used anywhere: a silent level is written with the minus sign of the face and the infinity sign of the icon set (icon `infinity`, 12 px, in the ink of the reading; `font.family.display.infinity`). It is a sign and not a figure, and like mute and solo it is the same shape at every scale. `tools/font_check.py` fails when a page sets the infinity glyph, or any other character that is not a figure or a sign of a reading, in the display face.

What is bundled. The files are unchanged from the release (compared byte by byte with the archive).

| File | Cut | Used as | Bytes | SHA-256 |
| --- | --- | --- | ---: | --- |
| `fonts/Oxanium-Medium.ttf` | Medium (weight class 500) | The regular weight of the design: the 13 px readings of a mixer strip and of the master, the integrated loudness, and the parts under a reading of the hardware panel (UtaiEditor, the other programs, what is free) | 28,896 | `d0676de4894cd22591b4bb538dae5b8e06c44e0fb943300a7cff3945fe643689` |
| `fonts/Oxanium-SemiBold.ttf` | SemiBold (weight class 600) | The strong weight: the position at 26 px, time, tempo and meter at 15 px, the position of a detached panel at 15 px, the load and the memory reading of a device in the hardware panel at 13 px | 28,892 | `e2d77ec4ee67b0152166adf5d6393360550a012c2066e0d4589053e14a733cdc` |
| `fonts/Oxanium-OFL.txt` | The licence text of the release | Travels with the files | 4,384 | `fe17c0f2581d71b4e1ea7e636e7f4877c29223e11bb1dd1a871e8c3f2a86336b` |
| `fonts/Oxanium-FONTLOG.txt` | The font log of the release (version, features, changes) | Travels with the files | 1,384 | `33285379283a4d5434f894449482abab7fa836198d678dd9eed686f201790651` |

Release: Oxanium 2.000, copyright 2019 The Oxanium Project Authors, taken from the release archive of the project, `https://github.com/sevmeyer/oxanium/releases/download/2.000/oxanium-2.000.zip` (361,631 bytes, SHA-256 `0f9b8b2b6cd2f64aaf08752b9d038449034775e636f4b138877d288c0bc3a850`). Licence: SIL Open Font License, version 1.1. The two font files take 57,788 bytes together, against a bundle target of about 10 to 20 MB for all faces. Why the regular weight is the Medium: at 13 px on the dark ground the Regular of the family has strokes under one pixel; the candidate sheet, kept outside the repository, shows both.

How it is loaded and placed. `tools/build_kit.py` writes one `@font-face` rule a file at the top of `mockups/kit.css`, with a path inside this folder (`../fonts/...`), and stops when a file is missing or is not the file `tokens.json` describes (size and SHA-256). Nothing is fetched from a network. The variable `--f-family-display` (token `font.family.display`) names the face, with the monospace stack behind it. A page builds itself once the files are loaded (`UTAI.start` in `mock.js`), so every text is measured and drawn in its face, and the page check fails when a file did not load. The figures stand centred on the height of their line, as the figures of a readout did before (`font.family.display.lineMetrics`), so the transport readout kept its place; where a reading shares a row with a caption or a unit, in a mixer strip and in the hardware panel, it is set on their baseline. In the product the same two rules hold, whatever the toolkit offers for them.

### 4.3 Rules

- The stack is Latin first, then the CJK family of the interface language, chosen with `:lang()`. Latin letters and digits therefore look the same in all three languages.
- The document language follows the interface language (`en`, `ja`, `zh-Hans`). The default interface language follows the operating system and falls back to English.
- Lyric text carries the language of the lyric, not of the interface. In the mockups the Japanese lyrics in the main window keep `lang="ja"` in all three interface languages, and the Mandarin lyrics in the detached piano roll keep `lang="zh-Hans"`. The status bar of the detached piano roll shows the lyric language of the clip as a state.
- The display face is only for what `font.rules.displayOnlyFor` lists: the live numbers of a dark display (the transport, the position of a detached panel, the readings of a mixer strip and of the master, every usage number of the hardware panel). A unit is never set in it.
- Monospace is only for what `font.rules.monoOnlyFor` lists: positions and times in a field, file hashes, and the micro numerals of scales, rulers and key names, with the tempo and meter marks of a ruler. Other editable numbers in fields, the gain printed beside a track-header slider, the usage numbers of a status bar and of a tooltip, versions, sizes, tags, units and all labels use the interface face; its figures are tabular.
- Mute and solo are glyphs of the icon set, not letters of a font (section 11), so they are the same shape in every language and at every scale. The infinity sign of a silent level is a glyph of the set as well (section 4.2).
- Nothing is truncated with an ellipsis as a layout device. Single-line labels are sized to fit the longest of the three languages; paragraphs (notices, notes) wrap.
- A row of tags or chips that wraps must not leave a single one alone on its last line. The page check fails on it.
- No-break space rule. In Japanese and Chinese strings, a space between a Latin word or a number and kana or kanji is a no-break space (U+00A0), never an ordinary space. `tools/check_sources.py` and the page check both fail on an ordinary space there, and the page check reports a wrapped Japanese line that starts with a particle or with closing punctuation (a heuristic: a short list of ordinary words that begin with the same kana is let through).
- A note of two sentences is set as two lines, one sentence each. A name inside a wrapped line (a publisher in an attribution) is kept on one line.
- Wrapped paragraphs use balanced line lengths. Japanese paragraphs break between phrases and Chinese paragraphs break at punctuation first, where the renderer supports it; outside headless Edge the behaviour is not verified.

## 5. Shape, elevation, layers

| Token | Value | Used for |
| --- | --- | --- |
| `shape.radius.none` | 0 | Everything by default: windows, panels, buttons, fields, chips, menus |
| `shape.radius.soft` | 1 px | Notes and scrollbar thumbs only, so that adjoining notes read as separate |
| `shape.cut.sm` | 5 px | Bottom-right cut of the primary button |
| `shape.cut.md` | 8 px | Top-right cut of the active tab, bottom-right cut of notices, top-left and bottom-right cuts of stage slots |
| `shape.cut.lg` | 14 px | Dialogs and floating panels (specified, not drawn in the mockups) |
| `shape.border.hair` | 1 px | Borders, dividers, rims, hairlines, the light top edge of ivory parts |
| `shape.border.bold` | 2 px | The bar of a selected row, the chip edge, the focus edge, the sill of a display and of a lane cell, the shaded lower edge of ivory parts, the lamp bar of the follow spot, the frame of the master |
| `shape.border.band` | 3 px | The identity band of a clip, a track header and a mixer strip; the band of a notice and of the lacquer head of a detail pane |

There are no radii above 1 px, no pills and no circles on controls. Round things in other applications are square here: status marks are 6 px squares, the unsaved mark is a 7 px diamond, slider and fader thumbs are rectangles. The one round shape is the ring of the brand mark in the title bar.

A cut corner is a 45 degree chamfer. It is clipped out of the element and its diagonal edge is drawn in the element's border colour, so the outline stays closed. The cut corner is a mark of rank and stays rare: the one primary action, the active tab, notices, stage slots, and later dialogs.

A corner bracket is two 1 px strokes at the upper left and two at the lower right of a label, the form of the Japanese quotation marks. It replaces the box: a tag is a short Latin label between brackets, and the brackets carry the colour (neutral, the line colour of a track, soft mint, amber). The wordmark stands between the same brackets in pearl.

No borders are dashed. An insert or send slot that offers to add, and a disabled control, have a solid border in `border.subtle`. A place that holds nothing has no border at all.

Spacing uses a 2 px base: 2, 4, 6, 8, 10, 12, 16 (`space.x1` to `space.x8`). Padding, margin and gap may only use these tokens, 0 or a 1 px hairline; the generator and `tools/check_sources.py` reject anything else in component rules and page rules.

Fixed sizes (`size.*`): title bar 32 (slim 28), tool bar 52 (slim 40), tool row of a docked panel 34, status bar 24, panel header 28, control height 24 (large 30), form row 28, icons 16, 14, 12 and 10, scrollbar 12, track header column 280, track row 54 (compact 46) with a head of 26 (compact 22), inspector 320, the key column 100 (a 26 px label gutter, 72 px of keys, a 2 px gap; a sharp key 56 long and its shadow 5; the front face of a natural key 10), note row 18, parameter lane 60 (compact 36), meter column 8 with a gap of 2 between the two columns of a window, the fixed slider of a track header 100, the rows of the component list (group header 24, row 44, tall row 76), the focus mark 2, the follow marker 3, a usage bar 6 high (in the twin bar 3 high and 24 wide). Layout numbers (`layout.*`): dock share 50% (compact 54%), compact layout below a window height of 860, at least 12 note rows in the docked piano roll, subdivision lines only at 48 px or more, a rest of 0.2 beat or more ends a phrase (`phraseBreakBeats`), the follow spot ends with the last note of its phrase when a rest of 1 beat or more follows (`spotTailBeats`), a run of ghost notes from 5 notes that are at most 64 px long and 64 px apart (`references.runMinNotes`, `runMaxSpan`), a popover 8 px clear of the playhead flag (`references.flagClear`), the UI scale steps.

Elevation: a menu, popover or tooltip has a hard shadow 3 px right and 3 px down, no blur, #000000 at 45% (`elevation.popover`); dialogs and floating panels 6 px at 50% (`elevation.window`, not drawn). Panels inside a window have no shadow at all, and there is no glow token.

Layers, one scale and no values outside it: base 0, sticky 10 (playhead, pinned headers), panel 100, floating 200, popover 300, modal 400, toast 500, tooltip 600, drag 700.

## 6. The touch-control family and the displays

What the hand moves is ivory. What the hand presses is a flat plate. What is read is a dark window.

Ivory parts, lit from above. Three tones: light, base and shade (section 3.1). Each part has a light top edge or a light body, a shaded lower edge and a dark outline, as if one light stood above the window.

| Part | Drawing |
| --- | --- |
| Natural key | Base ivory; a 10 px shaded front face toward the roll; a light top edge where two natural keys meet; a 5 px shadow under each sharp key (section 7) |
| Fader cap | 28 by 20 px, base ivory; a light top edge, a 2 px shaded lower edge and a 2 px dark foot; a dark groove where the value is read, one shaded rib above and below it |
| Slider thumb | 7 by 14 px, light ivory, a 2 px shaded lower edge, a dark outline; the track is a 4 px well with a 2 px jade fill |
| Switch thumb | 12 by 10 px; shaded ivory while the switch is off, light ivory with a shaded lower edge when it is on; the track turns to the dark jade plate with a jade edge |

Plates.

| Part | Rest | States |
| --- | --- | --- |
| Button, tool button, select | The control plate of the furniture it sits on (#373E3C on jade-grey, #393D42 on slate) with a hairline (#48524F), label in secondary text; 24 px high, 30 px in the main tool bar | Hover: lighter surface, strong border, primary text. Pressed: one step lighter still. Switched on: a dark jade plate (#1B3F33) with a jade edge (#3FA882), glyph in primary text. Focus: a 2 px mint outline. Disabled: no fill, subtle border, disabled text. Ghost: no fill until hover |
| Mute, solo | A 22 by 20 px plate with a glyph (28 by 22 in the mixer) | Mute on: an amber-tinted plate with an amber edge and glyph. Solo on: the same in soft mint. No bright fill in either state |
| Primary button | A lit jade key cap: a jade plate (#46B38C, L* 66), a pale top edge, a deeper jade outline and 2 px foot, a semibold ink label, a 5 px cut corner | Pressed: the plate one step deeper (#3FA882). One a window at most; the Play button takes the same plate while playing |
| Check box | A 14 px well with a strong outline | On: dark jade plate, jade edge, check mark in primary text |

The primary plate is the lit plate of "Hisui, refined" (L* 66). The first build had deepened it to L* 58 for a measured reason: the primary button of the component manager was wide ("Download from source"), and at L* 66 a button of that size was itself the brightest rectangle of its window at 5.0 to 6.0 times the window mean, over the hot-spot limit. The answer now is in the label, not in the plate: the label of a primary action is one or two words ("Render", "Download"), and what it acts on is said beside it (in the component manager, by the title of the notice above the button). With the short label the component manager measures 3.4 to 4.2 at L* 66, and the Render button of the main window is the lit plate that was liked. The ink label stands at 6.45:1.

Displays. A display is a dark window on the bezel colour with a 1 px frame and a 2 px sill in deep jade along its lower edge (kit: `.readout`, `.display`). What a display shows as a live reading is set in the display face (kit: `.readout-value`, `.live`; section 4.2); what it shows as a state, a name or a version, stays in the interface face. A unit stands apart from its reading in the interface face, muted (kit: `.readout-unit`, `.usage-unit`, the unit column of a mixer strip); the percent sign alone stays attached to its number.

| Display | Content |
| --- | --- |
| Transport readout (main tool bar) | Four cells: position in bars:beats:ticks at 26 px in the SemiBold of the display face, in soft mint; time, tempo and meter at 15 px in the same cut, in jade ink; captions and units in the interface face, in muted text. Each cell is a field of fixed width (`layout.transport`): the fields are as wide as the cells of the approved readout were, so the display is as wide as it was approved (392 px in English; 385 px in Japanese and Chinese, where the caption over the meter is narrower) and stands where it stood, and no tool after it moved. A value stands flush left in its field, under its caption, and nothing after the display moves when a number changes |
| Position readout of a detached panel | A caption, and the position at 15 px in the SemiBold of the display face, in jade ink, in a field of the same fixed width in cells; the display and the transport buttons before it stand where they were approved |
| Readout display of a mixer strip | Fader, Peak hold, on the master True peak, Loudness: a caption column, a right-aligned value column in the Medium of the display face in jade ink, and a unit column in the interface face, muted. A value stands on the baseline of its caption and its unit, and its decimal point has 1 px of air on each side (section 4.2). A silent level is the minus sign of the face and the infinity sign of the icon set. A held peak over full scale is vermilion with a warning icon |
| Integrated loudness (master) | A one-line display under the target field, its value in the display face and its unit in the interface face, muted |
| Hardware of this computer (component manager) | One display, one block a device: the device name in jade ink; a row for load and a row for memory (caption, bar, value), under each a line with the part of UtaiEditor and what the other programs use or what is free; then the lanes that run on the device, each in jade ink with a lamp (calm jade when ready, hollow when not) and its state in words. Every number is in the display face: load and memory in its SemiBold and jade ink, the parts under them in its Medium and muted ink. The unit GB stands apart in the interface face, muted. In the compact layout one line a device (below) |
| Facts of a component (detail pane) | Version and size: a caption in muted text over a value in jade ink |
| Pinned hash (detail pane) | Two lines of monospace in jade ink |
| Text field, number field | The same dark window without a sill; what it holds is set in primary text, because it is what the user typed, not a reading. Positions and times in a field add monospace |

Number fields stay in primary text. The brief of this version lists number fields among the displays with jade ink; "Hisui, refined", the concept the displays come from, draws its number fields in primary text, and so does this build. Jade ink in the fields would also be two more text styles in the main window, which already uses all 14 of its budget.

Hardware and its usage. Beside every place that shows hardware, the interface shows how much of that hardware is in use, so that one can see how much is left before a render is started or another model is loaded. There are three such places: the hardware panel of the component manager, and the status bars of the main window and of the detached piano roll. The lane strip of a component row and the "Runs on" line of the detail pane say what a component can run on, not what this computer is doing, and carry no usage.

| Part | Drawing |
| --- | --- |
| What is read | For each device two readings: load in percent, and memory used of total in gigabytes (video memory for a GPU, main memory for the CPU). For each reading also the part that UtaiEditor itself uses, the part of every other program, and what is free |
| Usage bar | A flat bar in a dark well with a hairline, 6 px high. The used part is two neutral fills: the light one (#BDC2C0) is what UtaiEditor uses, the darker one (#808B87) what every other program uses, with a 1 px dark line between them. The dark rest of the well is what is free. No ladder, no gradient, no lighter tip: a usage bar is not a meter |
| The panel, by device (full form) | One display. For each device: its name in jade ink; a row for load and a row for memory, each a caption, a bar and the value in jade ink; under the load row a muted line with the part of UtaiEditor and the part of the other programs, each beside the key of its fill; under the memory row a muted line with the part of UtaiEditor and what is free, the number that says whether another model fits; then the lanes that run on the device, each with a lamp and its state, "Ready" or "No runtime". One grid holds every device, so all bars start and end at the same place, and a hairline parts the devices |
| Compact form (status bars; the panel in the compact layout) | The twin bar: the two bars of a device, load above memory, each 24 by 3 px, in one small well with a hairline, as the two columns of a meter window are. Then the two numbers in the same order. In a status bar each device is an item of its own between the hairlines of the bar: its name, the lane in use as a bracket tag when that lane runs on it, the twin bar, load, memory ("6.2/16 GB"). Inside a device the parts stand close, 4 px from bar to load and 6 px from load to memory, and each number has a field as wide as its own widest value, so the two devices keep one rhythm. In the panel: the same line, its numbers in the display face and jade ink with the unit apart, the part of UtaiEditor in the same two columns under it in muted ink, then the lanes; the captions, the part of the others and what is free are tooltips there |
| Tooltip of a hardware item | A small table (kit: the table tooltip): the device and its lane; for load and for memory what is in use, the part of UtaiEditor, the part of other programs and what is free; when a reading is high, a line that names the cause ("Video memory is almost full. Another model may not fit.", "Other programs are using most of GPU 0. Renders will be slower."); and a line that says what "UtaiEditor" includes. A click on the item opens the hardware panel |
| High | A reading is high when it leaves the user short. Memory: from 90% of its total (`scale.usage.memory.highFrom`) until it has fallen below 85% (`clearBelow`); a full memory is what makes a model fail to load, whoever fills it. Load: when other programs take 50% of the device or more (`scale.usage.load.otherFrom`), until they take less than 40% (`otherClearBelow`). The load UtaiEditor itself causes never makes a reading high. While a reading is high the two fills of its bar take the calm amber and its darker step (#AE8B54, #8C7046), a warning icon stands before the name of its device, and in the panel its number takes the amber; in a status bar the number keeps its ink. Six state screenshots show a render with the video memory nearly full, where the load bar stays grey at 96%; four show every reading of both devices high |
| Numbers | Whole percent; gigabytes with one decimal. In the panel every usage number is a reading in the display face, on the baseline of the caption or the name of its row: the load and the memory of a device in its SemiBold, in jade ink (in the calm amber while the reading is high), and the parts under them (UtaiEditor, the other programs, what is free) in its Medium, in muted ink. The unit GB stands apart from its number in the interface face, muted, as dB and LUFS do in a mixer strip; the percent sign stays attached. The numbers of a status bar and of a tooltip are in the interface face. Figures of equal width in both faces, each number in a field as wide as its widest value ("100%", "16.0 / 16"), so nothing beside a number moves when it changes |

Why the bars are grey, and when they are not. A usage reading is not a status: a load of 40% is neither good nor bad. A green bar would add a hue that means "fine" to three windows that ration their colour, and jade is already the colour of structure. So the bars have no colour until a reading leaves the user short. The first build of the additions warned from 90% for load and for memory alike. A render then turned the GPU bar amber every time, which is the device doing its job; a warning that shows on every render is soon ignored, and it no longer answers the question the display is there for, how much is left for me. Now the warning answers it: memory nearly full, or other programs in the way. The amber is the calm step of the lamp amber, as the calm jade of a lane lamp is of the lamp jade. In a status bar the number stays neutral, because an amber number would be a fifteenth text style in the main window (section 10.4); the icon and the bar carry the state there. In the panel, where the window has room, the number takes the amber, as the over readout of a mixer strip takes its vermilion.

Where each form fits. With the usage in it the status bar of the main window keeps 261 to 299 px free at 1280 by 800. That of the detached roll keeps 46 to 202 px with a note selected and, at the least, 13 px with none, in Japanese (the page check reports the figure as `statusSpare`). The first build spent 518 px of the bar on the hardware and had shortened the hint of the detached roll to make room. Now the item takes about 440 px: the word "Hardware" is gone from the bars, the twin bar is 24 px wide and the memory is written "6.2/16 GB". The hint has its approved wording again. The device names and the lane tag say what the item is; the word is the title of the panel the item opens. When a bar is still too narrow, its items give way in a fixed order, each as a whole and never cut: first the hint of a detached panel, then the devices other than the one the lane in use runs on (`layout.hardware.yield`). The page script does this; no state that was rendered needs it, and the first that would is the Japanese detached roll at 1280 by 800 with no note selected and a reading high. A status bar shows the device the lane in use runs on and the CPU; a computer with more devices shows the others in the panel only. The hardware panel uses the full form in a window 860 px high or more and the compact form below that, in the compact layout of section 13. With one display where the first build had two, the blank part of the side bar, which the window needs as its calm area, is 6 tiles at 1280 by 800; the first build left 4 (CT-03, section 10.4).

On a real computer (`layout.hardware`). These rules are specified and not drawn, because the sample devices have neither a model name nor shared memory.

- Names. The panel adds the model name the system reports on a muted line of its own under the short name, wrapped and never cut. A status bar keeps the short name (GPU 0, GPU 1, CPU) and gives the model name in the tooltip.
- Memory. A GPU that shares the main memory shows the caption "Shared memory" (共有メモリ, 共享内存) and the share of main memory it may use.
- Load. The load of a GPU is that of its busiest engine (compute, 3D, video decode and so on), and the tooltip names the engine; for the CPU it is the mean over all cores.
- "UtaiEditor" means the application together with all its worker processes: render workers, backend servers and the plugin sandbox. The tooltip says so. Where the system gives no share of GPU load for a process, the bar shows one fill and the breakdown shows memory alone.

How the readings change is in section 9 (`motion.usage`).

## 7. The keyboard

From left to right the key column is: a 26 px label gutter in the colour of the furniture beside it (the desk under the docked roll, the slate desk on the stage) with the C names (monospace, 11 px, secondary text) and a pearl tick at each C; 72 px of keys on a dark bed; a 2 px gap of the bed before the roll. There is no dark strip between the keys and the roll.

- Natural keys are ivory, #8E9996 (L* 62.3). The 10 px next to the roll are the front face of the key, in the ivory shade. Where two natural keys meet (between E and F, and between B and C) a dark line closes the upper key and a light edge opens the lower one; in the strip beside the sharp keys the same pair of lines marks every boundary.
- Sharp keys are near-black, #202523 (L* 14.1), 56 px long, with a lighter top edge and a 2 px front lip. Each casts a 5 px shadow in the ivory shade on the natural key below it (`size.keyShadow`): the light comes from above.
- The docked and the detached roll draw the same keyboard.

The numbers that hold it inside the comfort targets (CT-04, CT-05; section 10):

| Check | Limit | Measured |
| --- | --- | --- |
| Natural keys L* | 62 to 75 | 62.3 |
| Sharp keys L* | 25 or less | 14.1 |
| Natural against sharp, displayed Michelson | 0.90 or less | 0.881 |
| Key labels | 4.5:1 or more | 7.16 docked, 6.95 on the stage |
| Key column with its gutter, share of the window | 5% or less | 1.7% and 2.1% docked (1600 by 1000, 1280 by 800); 3.6% and 4.4% detached |
| Mean luminance of the keys alone against the window mean | 5.0 or less | 3.5 to 4.0 in the 24 screenshots; 4.3 in the main window with no note selected. With the gutter the column measures 2.7 to 3.3 |
| Brightest rectangle of 0.5% of the window, main window | 5.0 or less | 4.18 to 4.52 (on the keys in four of the six screenshots); 4.78 with no note selected |
| Brightest rectangle of 0.5% of the window, detached roll | 5.0 or less | 4.11 to 4.46, on the keys; 4.72 with no note selected |

The keyboard is as light as the targets allow, and it is the part of the window nearest to its limits: the natural keys sit at the low end of their range, and the alternating part of the keyboard alone measures about 0.21 of white against a window mean of 0.043 to 0.054. Four things keep it inside:

- The detached roll is the lit stage (L* 21.7 and 20.1, where the first build had 20.8 and 19.2), and its lanes are the lit slate. A lighter window carries a light keyboard better.
- The shadow of a sharp key is 5 px (3 px in the first build).
- The column is 100 px wide. At 108 px it took 5.1% of the smaller detached window.
- The state with no note selected is rendered and checked. The follow spot lights a tenth to a sixth of the window, so without it the window mean is lower by 5 to 6% and the same keys weigh more. The first build passed the detached roll at 4.76 only with the spot on; the audit computed 4.97 to 5.02 for it with the spot off.

What stays as it is. As a grating the keyboard is nearly as strong as in version 1 (displayed Michelson 0.881 against 0.95), and the audit of the first build found 40 to 46% of the pixels lighter than L* 60 of the detached roll in the keys; apart from the longer shadow the keys have not changed since. That is the keyboard the owner chose, inside the limits the project lead recalibrated for it; how it feels over a long session is for use to tell (section 10.4).

## 8. The hero and the follow spot

The hero. Each canvas has one hero, the thing that is selected there.

- In the roll the selected note is a pale porcelain plate: the `plate` step of its track colour (for the default track #AFDFCB, L* 85, C*ab 20), inside the dark outline every note has, with its lyric in ink and semibold. It is the one pale fill of the pane. The plate keeps the hue of the track, so the hero of a sky-blue track is a pale blue plate.
- The pitch curve crosses the plate in ink: over the hero the curve is drawn in the ink of the plate, 1.5 px, with no halo, so it reads as a line drawn on porcelain. Its points are moved to pixel centres, so a level stretch is one full row of ink with a faint edge above and below; in the first build it fell between two rows and showed as a grey band two pixels high. Outside the plate the curve is the full mint on its dark halo, as everywhere else.
- In the track view the selected clip keeps its glazed body, one step lighter (`bodySel`, with the thumbnail one step lighter too), gains a pearl hairline all round, and its name stands on a small porcelain plate in ink. The plate is as wide as the name, never as wide as the clip: a whole clip in porcelain would be a hot spot.
- In a list the selected row carries a porcelain tile of fixed size with the icon of the row in ink, beside the soft-mint bar and the selected surface (section 12).
- The hero does not depend on the keyboard focus: both heroes keep their plates whichever pane has the focus. The focus adds the focus mark on the pane header, the lit ground and, on the selected clip, the keyboard focus edge: its hairline turns to the full mint with a dark line outside it.
- With no note selected the roll has no hero and no follow spot; the inspector says so (`?sel=none`, two state screenshots).
- Several selected notes: the note acted on last is the hero; the others take the `sel` step of their colour with a top edge in the `line` step. This is specified and not drawn.
- Whether the hero is obvious at a glance is judged by eye. The salience model of the lint is reported as a hint (section 10.4): it ranks the selection second or third in the detached roll and tenth to nineteenth in the main window, behind the playhead flag, the lit mute button, the digits of the position readout, the identity bands beside the lacquer heads and the Render button. The plate was not made more saturated to change that; at C*ab 28, the value of the lacquerware concept, it reads as mint, at 20 as porcelain.
- No fill in the mockups is brighter than a relative luminance of 0.85; the plates are 0.66. The recalibrated target would allow such a fill inside a hero, within 0.15% of the window.

The follow spot. The phrase that holds the selected note is lit.

- What is lit: the columns of the roll from the start of the first note of the phrase to the start of the next phrase, or to the end of its last note when a rest of `layout.spotTailBeats` (1 beat) or more follows. A phrase is a run of notes with no rest of `layout.phraseBreakBeats` (0.2 beat) or more between them. The page script and `motion.spot` read the same two tokens. In the mockups the lit phrase is the first two bars of the chorus.
- How: a flat, neutral lift, the pale grey #E2E5E4 at 5.5% over the rows (`color.pane.spot`). The first build used a jade-tinted light; over the stage that pushed the natural rows past the chroma cap of a canvas. A neutral light leaves the hue of the rows alone. The edges are sharp and lie on whole pixels. There is no blur and no gradient.
- How much. Computed from the tokens, the rows rise by 5.2 to 5.3 L* in the tray (natural rows 13.6 to 18.8, sharp rows 12.4 to 17.6 when the roll has the focus) and by 4.5 L* on the stage (21.7 to 26.2 and 20.1 to 24.6). Measured on the screenshots, where the browser rounds each channel down, they rise by 4.8 and 5.1 L* in the tray (to 18.4 and 17.5) and by 4.1 and 4.5 L* on the stage (to 25.8 and 24.6).
- The lamp bar: a 2 px jade line along the foot of the ruler over the same span (`pianoRoll.spotLamp`, #3FA882), so the lit phrase can be found from the ruler as well.
- What it meets. The rows under the spot keep C*ab 7.0 or less and stay dE00 4.2 to 11.1 from the ruler above and the lanes below, for natural and sharp rows, in the resting tray, the lit tray and the stage. The lint computes this from the tokens for all six rows, twelve pairs (CT-10), because a screenshot shows one scroll position only. The closest case is the natural row of the lit tray against its ruler (4.2); the farthest the natural row of the stage against its lanes (11.1).
- What it follows: the selection, never the playhead (`motion.spot`). It changes in one frame when the selection moves to another phrase; nothing fades and nothing changes during playback. With no selection there is no spot. It does not depend on the keyboard focus. Section 9 has the rules for dragging, key auto-repeat and scrolling.
- Notes outside the phrase keep their colour; only the ground changes.

Ghost notes. A roll can show the notes of other tracks behind the notes it edits, as a reference for harmony and timing. They are called ghost notes here, and the control that chooses them is called References.

- Drawing. The whole ghost note is light and translucent. Its body is the `ghost` step of the identity colour of its own track, a pale, greyed step (L* 62, C*ab 12), at 20% over the rows (`mix.ghostBody`). For all eight identity colours on every row that gives a lift of 7.5 to 11.4 L* at a chroma of C*ab 8.3 or less, dE00 5.9 to 7.9 from the row on the stage and 6.9 to 8.7 on the docked tray. A 1 px edge in the `line` step at 12% (`mix.ghostEdge`) keeps the shape of a note; at 1.17 to 1.30:1 against the body it is a change of tone, not a frame. There is no dark outline, no lit rim and no rounded corner: those belong to the notes of the edited track.
- What it was before. The approved version drew a ghost note as a hollow outline in the `line` step at 40%: a clear frame round nothing, with no lyric. The first build of the additions drew the body in the `fill` step at 38%. On the stage that was quiet, but on the docked tray a blue ghost stood dE00 10.7 to 11.8 from its row at a chroma of C*ab 12, close to a note body. The greyed step holds every ground to the same quietness.
- Lyric. A ghost note carries its lyric, in the language of its own clip, at the body size, in the muted text colour (`pianoRoll.ghostText`), straight on the body and with no plate. A lyric that does not fit its note is not hidden: it runs past the end of the note onto the row, as the lyric of an edited note runs past a short note (a decision of the project lead, section 19; until then such a lyric was not drawn). The lyrics of a row are set from left to right, as running text (`layout.references.lyricFlow`). A lyric starts where the text of its note starts, or directly after the lyric before it when that one reaches further; it may start late by at most half the length of its own note (`lyricMaxDrift`), so it always starts in the first half of its note, and the delay is taken up by the next longer note or rest. Two lyrics in full-width characters that touch stand side by side, as the characters of one line do; otherwise they stand 2 px apart (`lyricGap`). A lyric is shortened only before the next lyric on its row, to whole characters and never below one (`lyricCut`): before the lyric of the next ghost note, when that one could otherwise not start in the first half of its note, and before a note of the edited track with its lyric plate, which lie above the ghost lyric and would cut it. A shortened lyric carries the cut mark, a small triangle of 3 by 5 px in the ink of the lyric, one pixel after its last character: a sign and not a character, so it is no ellipsis, and a lyric cut to its first character is not read as another syllable. No character is ever cut in two. When not even one character of a lyric fits, which happens where the notes of a reference start closer together than one character is wide for longer than the drift takes up, the lyric is not drawn at that zoom, and zooming in shows it (`lyricLimit`; the same decision). The lyrics lie in a layer of their own above all ghost bodies, and nothing light crosses one: a ghost note gives up the side edge a lyric runs over (`lyricEdges`). A ghost note without a lyric, such as a note extracted from audio, is its body alone. Four state screenshots show a reference with sixteenths that carry one character each and eighths that carry two, in both rolls at both window sizes (section 13). At 1600 by 1000 every lyric stands at its note. At 1280 by 800, where four sixteenths are narrower than their four characters, the four are set as one run of text; and in the docked roll a lyric of two characters that ends before a note of the edited track is cut to one, with its mark.
- The one exception to 4.5:1. A ghost lyric is reference content. It is not a control, not a label and not what is being edited; the lyric that has to be read at a glance on the same roll is that of the edited track. A ghost lyric is therefore held to 3:1 against its body, and it stays under the contrast of an edited lyric (5.26:1): inside 3.0 to 4.2:1 on the lit stage of a detached roll, and inside 3.0 to 5.2:1 on the docked tray. Computed from the tokens for the eight identity colours on every row a ghost note can lie on, it measures 3.43 to 4.11 on the stage and 4.21 to 5.15 on the tray; measured on the screenshots, 3.51 to 4.13 and 4.30 to 4.87. No other text uses the lower floor: the checks tie it to this one element (section 15). The ranges hold where the lyric stands on the body of its note. Where it runs past a short note it stands on the row, which is darker than the body. There it is ordinary muted text and measures, from the tokens, 4.54 to 5.56:1 on the rows of the stage and 5.78 to 7.04:1 on those of the tray, over the 4.5:1 of every other text. On the darker rows that is more than the 5.26:1 of an edited lyric on its note. By the APCA measure the edited lyric stays the stronger of the two, at a magnitude of 74 against 46 to 54, and it stands on a plate with a lit rim. This follows from the decision that a ghost lyric runs past a short note as the lyrics of the edited track do (section 19).
- Why the tray is not held to 4.2 as well. The rows of the tray are darker (L* 11.5 to 13.6 against 20.1 to 21.7 on the stage), and against a darker body the same grey ink measures a higher ratio. A ratio of 4.2 there needs either a body lifted by 15 L* or more, which is the loud ghost the request spoke against, or a dimmer ink, which would be a fifteenth text style in the main window (section 4.1). The muted colour is the dimmest text tier that window has. By the APCA measure, which follows the eye on dark grounds more closely, a ghost lyric stands at a magnitude of 40 to 49 on every row of both rolls, and the lyric of an edited note at 74. Section 17, question 28, puts the choice to the project lead.
- Order. Ghost notes lie above the rows, the follow spot and the grid lines, and below everything of the edited track: its notes, its lyric plates, its pitch curve and its handles. Where an edited note lies over a ghost note it covers it, lyric included. The lyrics of the ghost notes lie above every ghost body, and a ghost lyric that runs past its note ends before an edited note or a lyric plate on its row, so none is cut by them. The pitch curve of the edited track crosses a ghost note on its halo and is not cut for a ghost lyric.
- Overlap. A ghost note is one flat colour and nothing adds up. Where ghost notes of two reference tracks overlap, the note of the track higher in the track list covers the other. A ghost note that is covered where it starts is covered with its lyric, so where two start at the same place the lyric of the upper one is drawn.
- Runs. A dense, regular reference, such as the notes extracted from an accompaniment, would be a stripe of blocks across the roll under the notes being edited. Measured with the rule below switched off, a row of staccato eighths has a first-harmonic contrast of 0.36 to 0.51 and a colour difference of dE00 7.2 to 8.1 against its row; the limits of a large pattern are 0.12 and 3.0, and one such row of a narrow window is already over 1% of it. So five or more ghost notes of one track on one row, each at most 64 px long and at most 64 px from the next at the current zoom, are a run (`layout.references.run`). The rests inside a run are filled with a bridge tone between the top and the bottom edge of the notes, so a run is one quiet band and not a stripe of blocks. Inside the band the start of a note is marked (`layout.references.runStart`): the bridge ends one pixel before the note, so that the row shows there as one dark pixel, and the note keeps its left edge, the faint 1 px line every ghost note has. The dark pixel and the light edge side by side stand at about 1.5 to 1.9:1 against each other (1.58 to 1.84 on the natural rows of both grounds, Appendix A), a tick at each onset; and because one is darker and the other lighter than the band, they nearly cancel in the first harmonic of the run. A note gives up only the edge at its end. Where the marks are drawn is a decision of the project lead (section 19): where the note starts of a run are 9 px apart or more, every start is marked; below 9 px, very dense notes at a low zoom, the marks are left out, because marks that close would form a stripe pattern of their own, and zooming in shows them. A run is therefore drawn in one of three ways, by the distance between the starts of two neighbouring notes at the current zoom. From 16 px (`runStepMinSpacing`): every start is marked, and the rest before it is filled with the ghost step at 17.5% (`mix.ghostBridgeMarked`), a little under the 20% of the body, so that the end of a note shows as a small step down as well. From 9 px to less than 16 px (`runStartMinSpacing`): every start is marked, and the rest takes the body tone, because the step and the marks together would be a stripe over the limit there; the run is a level band with a tick at each start. Below 9 px: no marks; the bridge runs through in the approved tone, the ghost step at 16.5% (`mix.ghostBridge`), and the notes give up their left edge as well, so the run is a band with small steps, as it was approved. From the tokens, for the eight identity colours on every row, at every spacing and every length of note and rest a run allows, the first-harmonic contrast is at the most 0.105 in the first case (at 16 px), 0.110 in the second (at 9 px) and 0.103 in the third, against a limit of 0.12. A tick every 8 px would measure 0.136, which is why the marks stop at 9 px; and with the approved bridge tone the first case would measure 0.137, which is why its bridge stands a little closer to the body. Between body and bridge the Michelson contrast is 0.054 and the colour difference dE00 1.65 at the most in the first case, and 0.081 and 1.98 in the third (limits 0.15 and 3.0). On the screenshots the dense reference, eighths that start 24 to 37 px apart, measures a first-harmonic contrast of 0.044 to 0.077, a Michelson contrast of 0.030 to 0.036 and dE00 0.91 to 0.93 between body and bridge; the reference whose notes start close together measures a first-harmonic contrast of 0.023 to 0.064. Its sixteenths start 12 to 18 px apart and are marked in all four screenshots, with the step only in the docked roll at 1600 by 1000, where they are 18 px apart. Its thirty-seconds start 9 px apart in that screenshot and are marked there; in the three others they start 6 to 8 px apart and are a band without marks. Zoomed in further, where notes and rests are longer than 64 px, every note is drawn on its own again. Like the subdivision lines of the grid, all of this is decided by what is on screen, in pixels.
- What a ghost note never takes. It is never the hero; the follow spot does not light its phrase; it has no pitch curve and no handles; and it can not be selected or edited from this roll. It takes no pointer input: a click, a drag or a double-click on it goes to the edited track and to the roll, as if the ghost note were not there, so a note can be drawn or selected over a reference. It adds no vivid mark: its body has a chroma of C*ab 8.3 or less, against the 25 of a note body.
- Colour. A ghost note keeps the hue of its track in its edge and, faintly, in its body, so two reference tracks can be told apart, and a ghost from the edited track. The row of each track in the References popover shows its identity band.
- `layout.references` holds these rules as data.

The References choice. The tool row of the docked and of the detached roll has a control "References"; in the detached roll it stands in the place of the check box "Show other tracks", and the docked roll had no such control before.

- The control is a label and a select, as "Lyric language" beside it is. Its value says the state at rest: "Off", how many tracks are shown ("1 shown"), or "None shown" when the switch is on and no track is checked.
- It opens a popover with one switch for all references ("Show references"), then one row for each track that can be a reference, then a note line and a command. A row repeats the head of a track header: a check box, the 3 px identity band, the name, the bracket tag and the voice. With the switch off the rows keep their checks and stay in use, so a choice can be prepared; only their bands fade, and no text loses contrast.
- One key press. The switch for all references has a keyboard shortcut, shown at the end of its row (Shift+R in the mockups; the shortcut map is not designed yet), and it is also the command "Show references" of the View menu. Comparing against the references is then as quick as the check box of the approved version was.
- Only other tracks with note content are listed, under the caption "Other tracks with notes": every vocal track but the edited one, and an audio track once its notes have been extracted. Such an audio row shows its file and the mark "notes extracted" (ノート抽出済み, 已提取音符) where a vocal row shows its voice. A track without note content is not listed. When no other track has notes, the list says so in one line.
- The note line says why a track may be missing: "Audio tracks appear here once their notes are extracted." The row under it, "Extract notes from audio…", opens that command, so the note is no dead end. The same command is in the Track menu of the main window and in the context menu of an audio clip. It needs a note-extraction model, a component like the other stage models.
- A track that becomes eligible, a new vocal track or an audio track whose notes were just extracted, starts unchecked: nothing appears in a roll without the user asking for it.
- The choice is kept for each editor, the docked roll and each detached roll, in the project.
- The sample project has two vocal tracks and two audio tracks whose notes were not extracted, so each roll lists one track. No audio track with extracted notes was added to it: it would have been a change to every window for the sake of one row of a popover. A variant of the sample for state screenshots (`?sample=extracted`) has the notes of the piano recording extracted; it shows the audio row, an unchecked row and a dense reference. A second variant (`?sample=solo`) shows the list when no other track has notes.
- The popover is a layer of its own. It hangs under its control from the right edge of the control, as the candidate list of a stage slot does. It never covers the playhead flag when it opens: when the flag would lie under it, it slides sideways along its control, by the shorter way, until it is 8 px clear of the flag (`layout.references.popover`). In the detached roll at 1280 by 800 the flag stands under the place the popover would take, and the popover opens further to the left. It is placed once; a flag that moves under an open popover during playback stays covered until the popover closes. One popover is open at a time, so the states that show this one have the vocoder list closed.

## 9. Motion

The screenshots do not move. In the product, motion is the largest risk for the symptoms version 1 caused. Everything below is a token in `motion.*`, unchanged from version 2 except for the follow spot and, added after the approval, the hardware usage. The static pages carry no animation; the comfort lint checks that, and that the tokens hold these values (CT-14, CT-15). What it can not do is capture frames of a running application.

Follow playback (`motion.follow`), for the time-axis panes: the track view, the docked and the detached piano roll.

- Modes for each pane: Off, Page, Continuous. Page is the default. A Follow toggle sits in the tool row of each pane.
- Page: when the playhead reaches 90% of the pane width, the view jumps in one frame (no animated scroll, no fade) so that the playhead lands 10 to 12% from the left edge. At least 10% of the previous page stays visible.
- Rate limit: at most one page turn every 2 s in a pane. If a page would last less than 2 s, the pane stops following and shows the stopped marker: a steady 3 px bar in the playhead colour with a dark edge, at the height of the ruler, on the pane edge the playhead left through.
- Continuous is opt-in, and only the pane with the keyboard focus may scroll continuously; any other time-axis pane in the same window pages. One pane moves per frame. In Continuous the content moves by whole device pixels a frame, and lines finer than one beat are hidden while it scrolls.
- Editing, dragging, manual scrolling or a click on the ruler suspends following until the next play or until the toggle is pressed.

The follow spot (`motion.spot`). It follows the selection, never the playhead, and changes in one frame (duration 0). Four rules keep it from becoming a moving light:

- While a note or a selection is dragged the spot stays where it was; it is placed again on drop (`whileDragging`). A drag that opens or closes a rest of 0.2 beat changes the phrase only once, when the pointer is released.
- Under key auto-repeat (Tab, arrow keys) the selection moves at the key rate and the spot at most 4 times a second, and once more when the key is released (`maxUpdatesPerSecond`).
- The spot is part of the content. In Continuous follow and in manual scrolling it moves with the rows and the notes, never as a layer of its own (`whileScrolling`).
- Nothing about it changes during playback.

A change of the spot lights or darkens about a tenth of the main window, or a sixth of the detached roll, by 4 to 5 L*. The comfort audit computed that step as about 0.01 of white, far under the general flash threshold of WCAG 2.3.1 (0.1), so it is no flash hazard; the rules above are for calm, not for safety.

Whole device pixels (`motion.pixelSnap`). Every edge is placed on a whole device pixel at every UI scale: hairlines, bands, grid lines, meter segments and their gaps, the playhead, the focus mark, the edges of the follow spot and its lamp bar, the fills of a usage bar. The dock takes its share of the window in whole pixels as well. In the compact layout at 1280 by 800 a share of 54% of 692 px had put the dock, and the lamp bar with it, a third of a pixel off the grid, and the 2 px bar showed as one full row under one dim row; the dock is 374 px now and the bar two full rows.

Meters (`motion.meter`). Attack is instant; release is 11.8 dB/s, which is 20 dB in 1.7 s (the figure the diagnosis took from a secondary source; the standard itself was not read). Peak hold lasts 1.5 s, then falls at the same rate. The top segment of a lit column, the reading, is one lamp step lighter than the column (L* 64 to 71); it is the moving edge of every meter, so it is not a near-white point. When the transport stops, meters fall at the release rate. Loudness bars update without animation at 10 Hz or more. The over lamp is steady: hollow at rest, solid when latched.

Background jobs (`motion.backgroundUpdates`). A render progress bar, the job text in the status bar and the status of a stage change at most once a second. The render line of a clip moves once for each finished phrase. The hardware usage keeps the same limit and adds rules of its own.

Hardware usage (`motion.usage`, `scale.usage`). The usage numbers and bars are live, and they are the only live readings outside the transport and the meters. They are held calm:

- A reading changes at most once a second, and what is shown is the mean over the last second, so a short peak does not make a number jump.
- A dead band keeps a hovering reading still: a shown number and its bar change only when the reading has moved by 2 points or by 0.2 GB or more from what is shown, or when it has differed from what is shown for 3 s.
- A change is one step. A number is replaced and a bar changes its length; nothing fades, slides or counts up, and no highlight moves along a bar.
- Nothing blinks, at any level.
- Bars are flat fills on whole device pixels, and numbers stand in fields of fixed width (section 6), so nothing beside them moves.
- The warning shows only while a reading is high (section 6), and it does not flicker. It appears once its condition has held for 3 s, stays for 5 s at the least, and clears once the reading has stayed under its clear mark for 3 s; a bar changes colour once in 5 s at the most. The first build let it change once a second. During a render whose load swings between phrases that would have been a slow amber flash at the edge of the eye; the load of a render no longer warns at all.
- With reduced motion requested by the system, the readings update once in 5 s.
- The readings can be hidden: "Show hardware usage" in the View menu and in the context menu of the hardware items of a status bar, on by default. Off, no reading is shown or sampled in any window; the status bars keep the device names and the lane tag, and the hardware panel keeps devices and lanes. This is the way to pause, stop or hide that the accessibility guideline for content that updates by itself asks for (WCAG 2.2.2).
- A panel or a bar that is not on screen is not updated.

The comfort lint checks that these tokens are present and hold these values (CT-15). The static pages show one sample reading.

Caret and blinking (`motion.blink`). Only the text caret blinks, at the operating system's caret rate, and it honours the system's no-blink setting.

Hover, press and transitions. Chrome and panel controls change colour in 80 ms; the thumb of a switch moves in the same 80 ms. Canvas items (notes, clips, lane points) get hover feedback instantly. The focus mark and the lit ground switch instantly. Dock and panel transitions take 220 ms; a toast appears with a 140 ms fade. During playback nothing changes without input except the playhead, the meters, the live readouts and the text caret. With reduced motion requested by the system, every duration becomes instant, Continuous follow is replaced by Page and the hardware usage updates once in 5 s.

## 10. Visual comfort

### 10.1 The measured causes, and what answers each now

The diagnosis of version 1 found no single cause. The drowsy side came from a dark field that was one flat plane of one hue; the dizzy side came from many small, very bright or striped elements scattered over that field. It set fifteen measurable targets, CT-01 to CT-15. The answers of version 2 that address the causes stay; version 3 changes how much light and colour the look may carry.

| Cause found in version 1 | What answers it in version 3 |
| --- | --- |
| One flat field of one hue: panes were not places | Pane grounds as tokens (section 3.2): a jet bezel, jade-grey work furniture and slate side furniture, an indigo tray, a jade tray, slate lanes; in the detached roll a jade stage in a slate frame; the focus mark; flat empty areas. CT-03, CT-10, CT-11 |
| Too many equally loud accents; the mint at the gamut limit used for five jobs | Full mint only for the pitch curve and the keyboard focus edge; switched-on controls as dark jade plates; neutral status marks, icons, chip text and notice titles; calm lamps; hollow control points. CT-07, CT-08 |
| Luminance hot spots: a keyboard at L* 88, near-white text, white plates | Ivory keys at L* 62 with dark sharp keys, a shaded front face and shadows; three tiers of text; a porcelain hero at a relative luminance of 0.66, as wide as one note or one name, and a tile of fixed size in lists; a lit primary plate with a short label; lamp colours in the meters, the reading one step lighter. CT-04, CT-05, CT-06 |
| Texture where the eye should rest: the hatch, the meter ladder | No hatch and no dashed borders; meters and the progress bar as ladders whose gap is a darker step of the segment colour, with a flat unlit well; rows of the roll as two steps of one jade, 1.3 to 1.6 L* and dE00 1.5 to 1.6 apart; fine grid lines hidden at the default zoom. CT-01, CT-02, CT-03 |
| Small, flat, fragmented type | Body text 13 px, names 15 px, titles 18 px, one 26 px display number; nothing below 11 px; Japanese and Chinese at 13 px or more; a UI scale. CT-12 |
| Review images with colour fringes | Screenshots rendered with grayscale antialiasing. CT-13 |
| Saturated thin lines touching other hues | Dark edges on the violet lines and all round the playhead flag, a dark halo under the pitch curve, whose coloured stroke stops 2 px before a lyric plate and ends there in a dark cap, a dark ground under control points and curve joints, a dark line outside the focus edge of a clip. CT-09 |
| Motion in real use was not specified | Section 9, with the rules of the follow spot. CT-14, CT-15 |

### 10.2 The recalibrated targets, and why

Version 2 met the fifteen targets as the diagnosis first wrote them. It was comfortable, and the price was most of the light and colour the look had been liked for. For version 3 the project lead kept the fifteen targets and recalibrated the values below; they replace the version 2 values. The reasons in the last column are this document's account of what each old value had cost; the values themselves are the project lead's decision.

| Target | Version 2 value | Version 3 value | What the old value had cost |
| --- | --- | --- | --- |
| CT-04 natural keys | L* 40 to 55 | L* 62 to 75 | At L* 40 the natural keys were a dim band that no longer read as a keyboard, the strongest genre cue of the window |
| CT-04 sharp keys | not stated | L* 25 or less | New: sharp keys are clearly dark |
| CT-04 natural against sharp, displayed Michelson | 0.70 or less | 0.90 or less | 0.70 can not hold between a natural key of L* 62 and a clearly dark sharp key; 0.90 is below the 0.95 of version 1 |
| CT-04 key column, share of the window | not stated | 5% or less | New: bounds the lighter keyboard by area |
| CT-04 mean of the keys against the window mean | 3.0 or less | 5.0 or less | Follows the hot-spot limit |
| CT-05 brightest rectangle of 0.5% of the window | 3.0 times the window mean or less | 5.0 or less | At 3.0 nothing on a dark window could be light: it had taken the weight from track names, the bright plate from the primary button and the lightness from the selected note. Version 1 measured 9 to 15 |
| CT-05 fills with a relative luminance above 0.85 | none | Only inside the single hero of a pane (the selected note or the plate of the selected clip), 0.15% of the window at most | A pale hero is what makes the edited thing plain; one per pane, and small |
| CT-11 chromatic pixels in OKLCH hue 140 to 200 | 60% or less | 70% or less of the chromatic pixels | Jade is the identity of the look; 60% had required neutral furniture |
| CT-08 clip and note bodies | clip bodies held near C*ab 7 | C*ab 25.5 or less; vocal clips more distinct from the canvas than backing audio clips | Near-neutral clip bodies had made the arrangement grey; the cap keeps the colour as glaze, not as paint |
| CT-08 salience rank of the selection | among the top 3 | reported as a hint, no limit | The project lead's decision: the art critique judges whether the hero is obvious, and the plate must not turn garish to satisfy the model |

Of which pixels the green-cyan share is taken. The target reads "of the chromatic pixels", and a pixel is chromatic from an OKLCH chroma of 0.004. The lint of version 2 and of the first build of version 3 divided the green-cyan pixels by all pixels of the window instead, as one of the two check scripts of the diagnosis had done; that reads lower, because the jet bezel and every neutral ground count in the denominator and not in the numerator. The comfort audit of the first build measured the difference: 41 to 66% of all pixels, 58 to 83% of the chromatic pixels, over the limit in 11 of 26 screenshots. This revision takes the stricter reading, the one the target states, for both shares of CT-11 (the green-cyan band and the dark hue band), and reports the shares of all pixels beside them. The design was changed to meet it, not the count: section 3.2.

Checks added in this revision. They refine targets that existed; none replaces a value of the project lead.

| Check | Limit | Why it was added |
| --- | --- | --- |
| CT-01: colour difference of the two colours of a large pattern whose parts are both wide | dE00 3.0 or less | A stripe of two hues at nearly equal luminance passed the luminance measures; the row stripes of the first build measured 6.1 to 8.1 |
| CT-04: the mean against the window mean is taken on the keys alone | 5.0 or less, as before | The 26 px label gutter had diluted the figure of the whole column |
| CT-09: contact is counted over eight neighbours; notes, lyric plates, rims and curves are inside the count; only the pixels of glyphs and icons and the meters are left out; the count is repeated with glyphs and icons included | 0, as before, for both counts | With four neighbours the lint had missed curve ends that touched the rim of a note. With eight it still missed them: it left out every text box and every small element as a whole rectangle, and the box of a lyric covers both pixels of such a contact (section 10.4) |
| CT-10: the rows under the follow spot, from the tokens | C*ab 7.5 or less; dE00 4 to 12 against the ruler and the lanes | The screenshots show the spot at one scroll position only |
| CT-11: no palette ground near the chroma floor | none with an OKLCH C of 0.0025 to 0.006 | A ground at the floor flips the share on a rounding step; the ash rows of the first build sat there |
| CT-14: the follow spot is specified | follows the selection, one frame, placed on drop, at most 4 updates a second | The spot is a light that changes |
| States: no note selected, main window and detached roll | every target | Without a spot the window is darker and the keys weigh more |

Checks added with the additions after the approval. They cover what was added; no limit of an existing check was changed.

| Check | Limit | Why it was added |
| --- | --- | --- |
| CT-01: every run of ghost notes (five or more on one row, each at most 64 px long and 64 px apart), with the marks at the starts of its notes, on the screenshots and from the tokens for the eight identity colours on every row | c1 0.12 or less, Michelson 0.15 or less, dE00 3.0 or less: the limits of a large pattern, whatever the size of the run | Ghost notes are not content of the edited track. The lint had left them out together with the edited notes, so a dense, regular reference was a stripe it could not see; one row of a narrow window is over 1% of it, and several runs add up |
| CT-06: the lyric of a ghost note against its body, on the screenshots and from the tokens for the eight identity colours on every row | 3.0 to 4.2:1 on the lit stage, 3.0 to 5.2:1 on the docked tray, where the lyric stands on the body of its note; 3.0:1 or more where it runs past a short note onto the row, and against any line that crosses it; nothing across a ghost lyric, neither another ghost lyric nor a note or a lyric plate of the edited track | The one text that is not held to 4.5:1 has a range of its own and is measured apart, so that the floor of every other text stays where it was |
| CT-15: the hardware usage is specified | at most one update a second, no transition, no blinking, a dead band; a high mark for memory of 80% or more and for the load of other programs of 40% or more (the marks themselves are in section 6 and `scale.usage`), each with a lower mark to clear it, and none for the load of the application itself; a warning that stays 5 s or more; one update in 5 s or more under reduced motion; a setting that hides the readings | Live numbers and bars are a new source of change in three windows |
| States: the 23 states of section 13, among them the References choice with a dense reference, with a reference whose notes start close together and with a reference whose lyrics do not fit their notes, in both rolls at both window sizes, its popover at 1280 by 800, and every hardware reading high in the main window and in the component manager | every target | Ghost notes, runs of them, a popover, a tooltip and warning-coloured bars are in none of the 24 screenshots |

Everything else is as in version 2: CT-01 to CT-03 (patterns and calm areas), CT-06 (text at 4.5:1 or more, primary text not near white, waveforms at 3.0 to 3.3:1), CT-07 (the signal budget), the rest of CT-08 (few vivid marks, at most five near-peak elements, calm track lanes), CT-09, CT-10 (pane grounds), the rest of CT-11 (median lightness 15 to 22), CT-12 (type), CT-13, CT-14 and CT-15. Every threshold is listed in the docstring of `tools/comfort_lint.py`; one list holds for every window, the detached piano roll included.

### 10.3 Measured: version 1, version 2 and version 3

`tools/comfort_lint.py` checks the fifteen targets on screenshots and tokens. The table is written by `comfort_lint.py --write-doc` from `comfort.json`. All three versions were measured with the lint as it is now, against the limits of version 3: version 1 on its 36 screenshots (which included 12 of a second variant), version 2 and version 3 on their 24. A cell gives the range over all screenshots of that run, and "(fails)" when any screenshot is outside the limit.

Read the version 2 column with that in mind: it passed all fifteen targets as they stood for it and as its own lint counted them. Against the lint and the limits of this revision it is marked on eight checks, each because the target moved, is new, or is counted more strictly: its natural keys are below the new range; its key column took 5.1% of the smaller detached window, against the new limit of 5%; its mint selection head counts as a third use of the full signal; its note bodies are more saturated than the new cap (while its clip bodies were near neutral); its jade and near-neutral rows differ by dE00 4.25, over the new limit of 3.0; counted of chromatic pixels, its detached roll is 70 to 72% green-cyan and its component manager has 45% in one dark hue band; and five of its grounds sit at the chroma floor.

Version 1 fails all fifteen targets. Version 3 fails none, and neither do its 52 state screenshots (`comfort_lint.py --states`, the fourth entry of `comfort.json`). Seven rows are new since the approval: the three of a run of ghost notes, the two of the lyric of a ghost note on its body, the one of a ghost lyric on the row past a short note, and the specification of the hardware usage; the two earlier versions have none of these and read "not measured" there. One more check, that nothing lies across a ghost lyric, has findings only in the states and so has no row in the table. The row of the monospace characters counts those in the display face of the readouts with them; the two earlier versions have no such face, so their figures are what they were. The last row of CT-09 repeats the contact count with text glyphs and icons included. Version 1 measures 1503 to 9032 px there because its screenshots were rendered with sub-pixel text, whose colour fringes are saturated pixels of several hues side by side; CT-13 counts them as fringes.

<!-- comfort:start -->
| Target | Check | Limit (version 3) | Version 1 | Version 2 | Version 3 |
|---|---|---|---|---|---|
| CT-01 | c1 of patterns over 1% of the window | <= 0.12 | 0 to 0.51 (fails) | 0 to 0.036 | 0 to 0.077 |
| CT-01 | Michelson of such patterns, bright duty 0.25 or more | <= 0.15 | 0 to 0.13 | 0 to 0.028 | 0 to 0.063 |
| CT-01 | dE00 between the two colours of such patterns, both parts with a duty of 0.25 or more | <= 3.0 | 0 to 3.9 (fails) | 0 to 4.25 (fails) | 0 to 1.57 |
| CT-01 | c1 of a run of ghost notes (reference notes), whatever its size | <= 0.12 | not measured | not measured | 0 to 0.11 |
| CT-01 | Michelson of such a run, body against what lies between the notes | <= 0.15 | not measured | not measured | 0 to 0.081 |
| CT-01 | dE00 between the two colours of such a run | <= 3.0 | not measured | not measured | 0 to 1.98 |
| CT-02 | c1 of patterns on 0.1 to 1% of the window, meters, progress | <= 0.30 | 0 to 0.801 (fails) | 0 to 0.212 | 0 to 0.28 |
| CT-02 | Michelson of such patterns, bright duty 0.25 or more | <= 0.35 | 0 to 0.971 (fails) | 0 to 0.252 | 0 to 0.32 |
| CT-02 | structure in the unlit part of a meter, Michelson | <= 0.10 | 0.433 (fails) | 0 | 0 |
| CT-03 | visible-edge share of resting empty areas | <= 0.02 | 0.2143 to 0.2366 (fails) | 0.002 to 0.0177 | 0.002 to 0.0177 |
| CT-03 | largest all-calm square, tiles | >= 4 | 1 to 9 (fails) | 4 to 7 | 4 to 7 |
| CT-03 | calm tiles, main window 1600 x 1000 | >= 0.20 | 0.13 to 0.141 (fails) | 0.379 to 0.389 | 0.328 to 0.334 |
| CT-04 | natural keys L* | 62 to 75 | 87.6 (fails) | 40.4 (fails) | 62.3 |
| CT-04 | sharp keys L* | <= 25 | 13.5 | 15.7 | 14.1 |
| CT-04 | natural against sharp key, Michelson | <= 0.90 | 0.95 (fails) | 0.679 | 0.881 |
| CT-04 | key labels, WCAG ratio | >= 4.5 | 13.4 | 6.35 | 6.95 to 7.16 |
| CT-04 | key column, share of the window | <= 0.05 | 0.0136 to 0.0372 | 0.018 to 0.0509 (fails) | 0.0166 to 0.0437 |
| CT-04 | mean Y of the keys (without the label gutter) against the window mean | <= 5.0 | 8.32 to 11.9 (fails) | 1.71 to 2.04 | 3.47 to 4.03 |
| CT-05 | fills with Y over 0.85 wider than 2 px on a dark surface, outside the hero of a pane | = 0 | 3 to 28 (fails) | 0 | 0 |
| CT-05 | selected notes or clips with such a fill, most in one pane | <= 1 | 0 to 1 | 0 | 0 |
| CT-05 | pixels with Y over 0.85 inside the heroes, share of the window | <= 0.0015 | 0 to 0.0049 (fails) | 0 | 0 |
| CT-05 | brightest rectangle of 0.5% of the window or more against the window mean, text included | <= 5.0 | 9.11 to 15.4 (fails) | 2.43 to 2.95 | 3.45 to 4.55 |
| CT-05 | the same with text replaced by its ground (fills alone) | <= 5.0 | 9.11 to 15.5 (fails) | 1.5 to 2.61 | 2.68 to 4.56 |
| CT-06 | lowest text contrast, WCAG ratio (disabled exempt) | >= 4.5 | 4.7 to 5.4 | 4.63 to 4.87 | 4.64 to 4.86 |
| CT-06 | strongest text under 24 px, APCA Lc magnitude | <= 90 | 96.9 to 105.1 (fails) | 86.9 | 87.2 |
| CT-06 | strongest text of 24 px or bold 16 px and up, APCA Lc magnitude | <= 85 | 89.3 (fails) | 76.5 | 76.8 |
| CT-06 | weakest primary text, APCA Lc magnitude | >= 75 | 88.0 to 91.5 | 76.6 to 79.0 | 75.9 to 80.0 |
| CT-06 | waveform or thumbnail on its clip body, WCAG ratio, eight identities, every pair drawn | 3.0 to 3.3 | 3.4 to 5.24 (fails) | 3.13 to 3.17 | 3.15 to 3.18 |
| CT-06 | lyric of a ghost note on its body, lit stage, WCAG ratio (reference content, the one exception to 4.5) | 3.0 to 4.2 | not measured | not measured | 3.43 to 4.11 |
| CT-06 | the same on the docked tray, whose rows are darker | 3.0 to 5.2 | not measured | not measured | 4.21 to 5.15 |
| CT-06 | a ghost lyric where it runs past a short note, on the row (darker than the body, so the ratio is higher) and on any line across it | >= 3.0 | not measured | not measured | 4.54 to 7.04 |
| CT-07 | token roles on the full signal besides pitch curve and focus edge | = 0 | 6 (fails) | 2 (fails) | 0 |
| CT-07 | pixels within OKLab 0.06 of the signal, share of the window | <= 0.0015 | 0.0015 to 0.0079 (fails) | 0 to 0.0006 | 0 to 0.0005 |
| CT-07 | panes that hold such pixels | <= 2 | 4 to 7 (fails) | 0 to 1 | 0 to 1 |
| CT-07 | elements with a blurred light shadow | = 0 | 0 to 3 (fails) | 0 | 0 |
| CT-08 | vivid point marks per window | <= 4 | 5 to 29 (fails) | 0 to 2 | 0 to 2 |
| CT-08 | elements at 70% of peak salience or more | <= 5 | 8 to 30 (fails) | 1 to 3 | 1 to 3 |
| CT-08 | salience rank of the selected note or clip (a hint: reported, no limit) | reported | 10 to 31 | 2 | 2 to 15 |
| CT-08 | track-lane pixels with C*ab 25 or more, roll open | <= 0.25 | 0.368 to 0.382 (fails) | 0.02 to 0.024 | 0.055 to 0.059 |
| CT-08 | chroma C*ab of clip and note bodies (body, bodySel, fill, sel) | <= 25.5 | 6.2 to 37.5 (fails) | 2.4 to 35.4 (fails) | 3.5 to 25.4 |
| CT-08 | dE00 to the track-view ground, vocal clip body minus audio clip body | > 0 | not measured | not measured | 3.3 to 20.2 |
| CT-09 | violet pixels touching green, mint or orange, px | = 0 | 7 to 181 (fails) | 0 | 0 |
| CT-09 | saturated thin-line pixels touching another saturated hue, px | = 0 | 0 to 373 (fails) | 0 | 0 |
| CT-09 | saturated pixels of any shape touching another saturated hue, px | = 0 | 0 to 430 (fails) | 0 | 0 |
| CT-09 | the same count with text glyphs and icons included (only meters left out), px | = 0 | 1503 to 9032 (fails) | 0 | 0 |
| CT-10 | dE00 between adjacent work areas | 4 to 12 | 0 to 6.3 (fails) | 4.3 to 9 | 5.1 to 10.1 |
| CT-10 | adjacent work areas that share a ground | = 0 | 0 to 2 (fails) | 0 | 0 |
| CT-10 | smallest dE00 between a work area and a frame bar | >= 3 | 0 to 3.1 (fails) | 5.9 to 8.8 | 3.6 to 9.3 |
| CT-10 | distinct pane grounds in the main window | >= 4 | 3 (fails) | 4 | 5 |
| CT-10 | largest share of one colour on a page | <= 0.45 | 0.298 to 0.65 (fails) | 0.171 to 0.385 | 0.131 to 0.325 |
| CT-10 | ground chroma C*ab of canvases (track view, roll, lanes, detail) | <= 7.5 | 3.7 to 6.5 | 4.8 to 5 | 6.5 to 7.2 |
| CT-10 | ground chroma C*ab of frame grounds (bars, empty mixer area) | <= 4.0 | 3.4 | 0.5 to 2.4 | 0.4 to 0.5 |
| CT-10 | ground chroma C*ab of desk and chrome grounds | <= 4.0 | 4.7 (fails) | 1.1 to 3.7 | 3.8 |
| CT-10 | chroma C*ab of the rows under the follow spot (tokens) | <= 7.5 | not measured | not measured | 3.9 to 7 |
| CT-10 | dE00 between a row under the follow spot and the ruler or the lanes (tokens) | 4 to 12 | not measured | not measured | 4.2 to 11.1 |
| CT-11 | chromatic pixels in OKLCH hue 140 to 200, share of the chromatic pixels | <= 0.70 | 0.883 to 0.974 (fails) | 0.161 to 0.721 (fails) | 0.502 to 0.68 |
| CT-11 | the same pixels as a share of all pixels (reported, no limit) | reported | 0.879 to 0.974 | 0.068 to 0.359 | 0.356 to 0.591 |
| CT-11 | chromatic pixels below L* 20 in one 35 degree hue band, share of the chromatic pixels | <= 0.40 | 0.72 to 0.86 (fails) | 0.162 to 0.452 (fails) | 0.119 to 0.349 |
| CT-11 | the same pixels as a share of all pixels (reported, no limit) | reported | 0.717 to 0.86 | 0.073 to 0.19 | 0.11 to 0.247 |
| CT-11 | palette grounds with an OKLCH C near the chroma floor (0.0025 to 0.006) | = 0 | not measured | 5 (fails) | 0 |
| CT-11 | median L* of the page | 15 to 22 | 11.3 to 13.5 (fails) | 21.2 to 21.3 | 16.7 to 21.7 |
| CT-12 | characters at 12 px or less | <= 0.50 | 0.876 to 0.99 (fails) | 0.01 to 0.198 | 0.001 to 0.199 |
| CT-12 | smallest Japanese or Chinese text, px | >= 13 | 11 to 13 (fails) | 13 | 13 |
| CT-12 | text styles per window | <= 14 | 18 to 33 (fails) | 8 to 14 | 9 to 14 |
| CT-12 | monospace characters (with those in the display face of the readouts, where a design has one) | <= 0.20 | 0.088 to 0.538 (fails) | 0.024 to 0.174 | 0.037 to 0.165 |
| CT-12 | style switches per row (mean of a row kind) | <= 2 | 5 to 6.08 (fails) | 1.19 to 2 | 1.19 to 2 |
| CT-13 | chromatic fringe pixels among text pixels | < 0.05 | 0.6012 to 0.7084 (fails) | 0 to 0.0099 | 0.0002 to 0.0186 |
| CT-13 | shoot.py renders with grayscale antialiasing | yes | no (fails) | yes | yes |
| CT-14 | follow playback specified, default Page | yes | no (fails) | yes | yes |
| CT-14 | follow spot specified: the selection, one frame, placed on drop, at most 4 updates a second | yes | not measured | not measured | yes |
| CT-15 | meter release 11.8 dB/s or slower, hold 1.5 s | yes | no (fails) | yes | yes |
| CT-15 | only the caret blinks; no animation on the pages | yes | no (fails) | yes | yes |
| CT-15 | hardware usage specified: one update a second at most, no transition, no blinking, a dead band, warnings for memory and for the load of other programs only, a dwell, a way to hide it | yes | not measured | not measured | yes |
<!-- comfort:end -->

In short, for the numbers that carry most of the difference between the versions:

| | Version 1 | Version 2 | Version 3 |
| --- | --- | --- | --- |
| Natural keys | L* 87.6 | L* 40.4 | L* 62.3 |
| Brightest rectangle of 0.5% of the window against the window mean | 9.1 to 15.4 | 2.4 to 3.0 | 3.5 to 4.6 (4.8 with no note selected) |
| Chromatic pixels in the green-cyan hue band, of the chromatic pixels | 88 to 97% | 16 to 72% | 50 to 68% |
| The same pixels, of all pixels | 88 to 97% | 7 to 36% | 36 to 59% |
| Largest colour difference inside a large striped pattern (in versions 2 and 3 the rows of the roll), dE00 | 3.9 | 4.25 | 1.57 |
| Median L* of a page | 11.3 to 13.5 | 21.2 to 21.3 | 16.7 to 21.7 |
| Mean luminance of the main window, share of white | 0.053 to 0.062 | 0.046 to 0.051 | 0.046 to 0.052 |
| Full-signal pixels, share of the window | 0.15 to 0.79% | 0 to 0.06% | 0 to 0.05% |

By window, version 3: the green-cyan share of the chromatic pixels is 52 to 56% in the main window, 62% in the detached roll (63 to 65% with the References popover open), 50 to 59% in the mixer and 66 to 68% in the component manager. The component manager rose by two points with the hardware display, to 67.9 to 68.0% at 1600 by 1000: a dark, neutral window stands where slate desk stood, and the share is taken of the chromatic pixels. The first build measured 70 to 78%, 81 to 83%, 58 to 70% and 61 to 62% by the same count.

### 10.4 How the numbers are made, their margins and their limits

The lint is pure standard-library code. It reads each screenshot together with the geometry and text styles of its page, which `tools/comfort_probe.py` collects by loading a copy of the page in headless Edge. Displayed contrast adds a flare of 0.002 to both luminances (a dark room), as the targets ask.

- CT-01, CT-02. Rows and columns are run-length encoded; a pattern is five or more regular bar and ground pairs. Text, badges, the notes of the edited track, clips with their waveforms, icons, sliders and faders are left out as content; meters, progress bars and the key column have their own rules. Ghost notes are not left out. Because a ghost note has three colours along a scan line (edge, body, edge), which the search for two-colour chains does not follow, every run of ghost notes is also measured on its own from the page geometry: the luminance profile along a scan line through the run gives the first-harmonic contrast at the period of the run, with every edge in it, and the two most common colours of that line give the Michelson contrast and the colour difference. The profile holds the marks at the starts of the notes, the free pixel of the row and the left edge of the note; a line that crosses a run once, such as the playhead, is taken out of it. The dense reference of the state screenshots measures 0.044 to 0.077, 0.030 to 0.036 and dE00 0.91 to 0.93 (before the start marks, with the one bridge tone the runs then had: 0.053 to 0.087, 0.055 to 0.068 and 1.41 to 1.53); with the bridges of section 8 switched off the same pages measure 0.36 to 0.51, 0.28 to 0.39 and 7.2 to 8.1, which is the stripe the comfort check of the additions had found by hand, and was measured again on this revision. The reference whose notes start close together measures a first harmonic of 0.023 to 0.064; where its rests take the body tone the scan line has one wide colour, so there is no second colour to compare. From the tokens the first harmonic is taken for each of the three cases of a run (section 8), for every spacing of the notes and every length of note and rest that case allows, and the worst counts: 0.110, with the starts marked 9 px apart. The Michelson contrast and the colour difference are taken from the tokens between the body and the approved bridge tone, the larger of the two steps: 0.081 and dE00 1.98 at the most. The strongest large pattern is the row shading of the roll: a first-harmonic contrast of 0.077 on the stage and 0.072 in the tray against a limit of 0.12, a Michelson contrast of 0.063 against 0.15, and a colour difference of dE00 1.57 against 3.0. The colour difference is taken only where both parts of a pattern are wide (a duty of 0.25 to 0.75); a hairline on a ground is left to the first-harmonic measure. Meter and progress ladders measure a Michelson contrast of 0.32 between segment and gap against a limit of 0.35.
- CT-04. The key column is the label gutter, the keys and the gap. The natural key is the lightest colour that covers a tenth of the column. The sharp key is the colour the tokens name when it fills 4% of the column, otherwise the darkest colour with a tenth of it. The mean against the window mean is taken on the 72 px of keys, without the gutter.
- CT-05, hot spots. The brightest rectangle is searched completely inside a range of shapes: every whole-pixel rectangle of 0.5% of the window or more with sides from 1:8 to 8:1, at every pixel position, on the screenshot as it is, text included. `comfort_lint.py --hot-self-test` checks the search against plain code. The range of shapes is the lint's choice, the target names none. The audit of the first build repeated the search with code of its own and came within 0.01 on every screenshot.
- CT-05, where the light is. In the main window the brightest rectangle lies on the keys (4.18 to 4.52), except in the English window at 1280 by 800, where it is the corner of the selected clip with its name plate (4.38), and in the Japanese one, where it is the Render button with its longer label (4.32). In the detached roll it is the keys (4.11 to 4.46). In the mixer it is the lit meters of the master (3.59 to 4.55). In the component manager it is the primary button or the title of the notice above it (3.45 to 4.17). The 52 state screenshots measure 3.90 to 4.78; the two with no note selected are the highest, 4.72 in the detached roll and 4.78 in the main window, and the detached roll with the References popover open reaches 4.58, because a dark popover lowers the mean of its window. Every figure is within a few hundredths of the approved version.
- CT-05, bright fills. A fill counts when pixels with a relative luminance above 0.85 form a 3 by 3 block outside text. Version 3 has none. The lint still holds the rule of the target: none outside a selected note or clip, at most one such hero in a pane, 0.15% of the window in all.
- CT-06. Text colours come from the page and grounds from the pixels behind the first line of each text. The weakest primary text measures an APCA magnitude of 75.9 (a name on the sora glaze, and primary text on a pressed button from the tokens) against a floor of 75. The lowest contrast ratio is 4.64, muted text on a slate control. The lyrics of ghost notes are measured apart: on the lit stage, in a range of 3.0 to 4.2, they measure 3.51 to 4.13 on the screenshots and 3.43 to 4.11 from the tokens; on the docked tray, in a range of 3.0 to 5.2, 4.30 to 4.87 and 4.21 to 5.15, for every identity colour on every row. These are measured where a lyric stands on the body of its note. Where one runs past a short note onto the row it is measured apart, against the floor of 3.0 alone: 4.60 to 5.28 on the stage and 5.86 to 6.69 on the tray in the four screenshots that show it, 4.54 to 7.04 from the tokens for every row. Nothing lies across a ghost lyric in any state.
- CT-08. Vivid point marks are painted elements of at most 10 by 10 px with OKLCH chroma 0.10 or more; marks inside a meter are not counted, because the target is stated for a window at rest. The control points of a hand-drawn pitch segment are hollow, a 1 px outline round a dark centre, and belong to the curve; they are not counted. The lamps of insert slots, of ready lanes and of lit lane cells are a calm jade under that chroma on purpose. The windows show none to two such marks. The salience map is a simplified centre-surround model at half resolution that adds a lightness part and a colour part with equal weight; its 6 px centre favours small saturated points over a pale plate. At most three elements reach 70% of its peak in the 24 screenshots and at most four in the 52 state screenshots (limit five). The main window counts two in every state, where it counted four before the readout changed its face: the figures of the position no longer break into fragments that come near the peak, and the tool bar now stands at 0.64 to 0.66 of it. The states in which every hardware reading is high: in the main window the amber twin bars do not reach 0.70 of the peak, and in the hardware panel at 1600 by 1000 two bars reach 0.72 and 0.73, four elements in all. The comfort check of the additions had counted six in the main window with the caution colour #FFB347 for the fills. With the lamp amber #C29341 and warning icons in the same amber both windows still counted six; with neutral icons the panel counted five, its bars at 0.92 of the peak. Hence the calm amber and the neutral icon (section 3.5). The rank of the selection is reported: 2 or 3 in the detached roll (at 0.60 to 0.63 of the peak), 7 or 8 in the main window at 1600 by 1000 (0.57 to 0.58) and 15 to 21 at 1280 by 800 (0.55 to 0.56), 4 in the state with the focus in the track view (0.67). The elements between it and the peak are small, saturated or very light: the playhead flag, the lit mute plate, the position readout, the identity bands, the Render button and, since the additions, the light fills of the usage bars. No screenshot fails on it, by the project lead's decision.
- CT-09, what is counted. A contact is a pixel of C*ab 40 or more that touches, over its eight neighbours, a pixel of C*ab 30 or more whose hue is more than 40 degrees away. Three things are left out, pixel by pixel: the pixels of text glyphs, the pixels of icons, and the meters. A pixel counts as a glyph or icon pixel when its colour lies on the blend between the ground of its box and the colour the page draws the text or icon in (within 8 RGB units of that line, with a tenth of ink or more); a row or column of the box in one colour from edge to edge is a rule or a rim, not a glyph. A note, a lyric plate, a rim or a curve that lies inside a text box is counted. The count is repeated with glyphs and icons included, and held to 0 too.
- CT-09, measured. Version 3 measures no contact in the 24 screenshots and the 52 state screenshots, in either count. `tools/contact_count.py` is a second count with the same rule that reads no page geometry and leaves nothing out; it shares only the colour maths and the PNG reader with the lint. It finds 0 px in 70 of the 76 images and 30 or 32 px in each of the six mixer screenshots, all of them inside lit meters (last point below).
- CT-09, a correction. This section said before that the audit had found 16 such pixels in the detached roll of the first build and 2 in its main window, and that the round caps of the halo had removed them. That was wrong, and so was the "no contact" the lint reported. The final check counted the contacts again in the revision that claimed this: 16 px in every detached roll at 1600 by 1000 and 15 at 1280 by 800, 16 in both state screenshots of the roll, 2 px in the main window at 1600 by 1000 and 1 at 1280 by 800, 2 in both of its states. They were the mint and the amber stroke of a curve standing on the lit rim of a lyric plate at the start of a note, with no dark edge between; one of the 15 was a control point half hidden under a lyric plate. The round caps had changed none of this. The lint reported 0 because it left out every text line box, grown by 1 px, and every element of 20 by 20 px or less as a whole rectangle; a lyric plate is such an element, and the box of its lyric, so grown, covers both pixels of every one of these contacts. With the lint as it is now, the screenshots of that revision measure 16, 15, 2 and 1 px, the numbers of the final check, and this revision measures 0 because the drawing changed (section 3.4). The chroma of the rims was left as it was. `comfort_lint.py --contact-self-test` runs the count on small made-up images: a curve end on a rim inside a lyric box must be found by every count, and a coloured glyph on a coloured ground only by the count that includes glyphs.
- CT-09, what is still left out. Meters, as in the lint of version 2. With nothing left out at all, the six mixer screenshots show 30 px (1280 by 800) and 32 px (1600 by 1000) of contact inside lit meters, where the amber zone of a meter stands directly on its green zone. The lint reports that number beside the count and holds no limit on it: the target is worded for thin lines and for a window at rest. The meters of version 2 measure 0 px by the same count: its green lamp had a C*ab of 29.7, just under the 30 of the rule, and its amber one 44.3. The lamps of version 3 are those of "Hisui, refined" (section 16, decision 8), a green of C*ab 40.0 and an amber of 49.8. Section 16, question 25, puts this to the project lead.
- CT-10. A pane's ground is the background its page declares when that colour covers a fifth of the pane, otherwise the most common colour there. The chroma caps are applied by ground family; jade-grey and slate furniture share the caps of desk and chrome. The rows under the follow spot are computed from the tokens (section 8).
- CT-11. A pixel is chromatic from an OKLCH chroma of 0.004; both shares are taken of the chromatic pixels of the window. The green-cyan band measures 50% (a mixer screenshot) to 68% (the component manager at 1600 by 1000), against 70%. The dark hue band measures 12 to 35%, against 40%; the highest is the indigo of the fader wells in the mixer at 1600 by 1000. Counted with a visible floor instead (C*ab of 2 or more), the green-cyan shares differ by less than 0.01, because no large ground is near either floor.
- CT-13 to CT-15. `shoot.py` passes the flag that turns sub-pixel text rendering off. The lint checks that the motion tokens hold the specified values, the rules of the follow spot included, and that no element of the pages is animated. The frame captures the two motion targets describe need the running application and were not made.

Margins, said plainly. Version 3 uses the room the recalibration gave, and several values sit close to their limit:

- the brightest rectangle at 4.78 of 5.0 (the keys of the main window with no note selected) and 4.72 (the detached roll with no note selected); with a note selected 4.55 at the most in the 24 screenshots and 4.58 in a state, the detached roll with the References popover open;
- natural keys at L* 62.3 in a range that starts at 62, and their Michelson contrast against the sharp keys at 0.881 of 0.90;
- the key column at 4.4% of the smaller detached window, of 5%;
- the median lightness of the detached roll at L* 21.7 of 22: it is the natural row of the stage;
- the green-cyan share at 68.0% of 70% in the component manager at 1600 by 1000, two points nearer than before the hardware display, and 62% in the detached roll;
- the calm square of the main window and of the mixer at 1280 by 800 at 4 tiles of 4, as in the approved version (the component manager, which the first build of the additions had brought to 4, measures 6);
- four elements near the peak of the salience map, of five, in the component manager at 1600 by 1000 while every hardware reading is high (the main window, which counted four, counts two since the readout changed its face);
- the lyric of a ghost note at 5.15 of 5.2 on the darkest row of the tray and at 4.11 of 4.2 on the darkest row of the stage, and at 3.43, over a floor of 3.0, on the lightest row (all from the tokens);
- a run of ghost notes at a first-harmonic contrast of 0.110 of 0.12, from the tokens, with the starts marked at their closest spacing of 9 px (0.077 at the most in the screenshots);
- a ghost lyric that runs past a short note at 4.54:1 on the lightest row of the stage, just over the 4.5 of ordinary text (its own floor is 3.0);
- the natural row of the lit tray under the follow spot at dE00 4.2 from its ruler, of 4;
- primary text at an APCA magnitude of 75.9 on glazed heads and clip bodies and on pressed buttons, of 75;
- body chroma at 25.4 of 25.5 (the akane note body, at the edge of the display gamut for its lightness);
- 14 text styles of 14 in the main window;
- muted text on a control at 4.64:1 of 4.5.

What the screenshots do not cover. All of this was measured with the stand-in fonts for the interface and the monospace, with the font files of the display face, and with the sample project.

- The hot-spot figures are relative to the window mean, so an emptier project scores higher. With no note selected the margin is 0.22 in the main window and 0.28 in the detached roll; the audit estimated another 0.1 to 0.15 for a clip with no notes at all (an estimate, not a render). A heavier bundled interface font, a denser or emptier project, several selected notes side by side or a taller window were not measured; the lint has to be run again when the interface fonts are chosen.
- The green-cyan share of the detached roll depends on what the user shows. With the three lanes of the mockup it is 62%. By area, two lanes give about 66 to 68%, one lane about 71 to 74% and no lane about 77 to 81% (estimated from the areas of the screenshots, not rendered). A roll that fills its window is a field of jade unless something else is on screen; section 16, question 7, puts this to the project lead.
- The component manager at 1280 by 800 was measured with one row selected. The list is most of that window and is jade-grey.
- Ghost notes were rendered for one and for two reference tracks (the lead or the harmony, and the piano with extracted notes), at one zoom for each window size, with the sample melody, with one dense accompaniment in eighths, with one in sixteenths and thirty-seconds, and with one passage of short notes whose lyrics do not fit them. Three or more reference tracks at once, two ghost notes that start at the same place, a ghost lyric of which not one character fits, and a run whose notes differ in length were not rendered. The contrast of a ghost lyric and of a run is computed for every identity colour and every row; whether 13 px text at 3.4 to 4.1:1 is easy to read for long is for use to tell.
- The References popover keeps clear of the playhead flag when it opens. The state that shows it at 1280 by 800, where the flag stands under its usual place, counts one near-peak element, the flag itself, as the same roll does with the popover closed. A flag that moves under an open popover during playback is covered until the popover closes; the count is relative to its peak and says little about a window whose strongest mark is covered for that time.
- The hardware usage was drawn for three sample readings and two devices. The status bars were checked for width in every state, at both sizes, in three languages. A longer lane name (cuda12-legacy is about 45 px wider than cuda13), a third device, a model name line and a GPU with shared memory were not rendered; section 6 says what gives way and what is shown.

Not verified by any of this: how the screens feel after a long session, which only use can tell; the effect of room light, display and viewing distance; rendering with the proposed bundled interface faces and monospace; the display face at a UI scale other than 100% or in a toolkit other than a browser; any UI scale other than 100%; any of the motion rules in a running application.

<!-- earlier:begin -->
The main values that moved between the versions, for the record. Version 1: one panel ground #1D2422 on every panel, canvas and frame both #141A18, tool bars #252E2B, primary text #EAF2EF, natural keys #D3DEDA on sharp keys #1D2422, the full mint #52FFC0 for five jobs, hatch lines #2A3532, type from 10 px. Version 2: bezel #151616, neutral desk #323333 and chrome #383A39, a blue-green track view #252F32, jade natural rows #2B332F beside near-neutral sharp rows #2E302F, slate #282B32, natural keys #56625D on sharp keys #242827, the selected hisui note #27745A with a white lyric, hisui clip body #2F3B35, the primary button a deep jade plate #1C4C3C with a light label. The lacquerware concept, the base of this version: the grounds of section 3.2 (with jade-tinted sharp rows #181F1C and #19211E), two-tone celadon keys #8C9C94 and #72817A on sharp keys #0D100F with a dark gutter between keys and roll, a hero plate #9BE0C4 with ink #1B2621, a lit jade primary plate #53B18E, celadon fader caps #9EB6AA. The concept "Hisui, refined": the ivory family and the keyboard taken over unchanged, a primary plate #46B38C, a white name plate #E6F2ED on a mid-tone selected note with a mint edge. The concept "Butai": a stage wash #27342E with a spot of #D2F0E2 at 6% and a lamp bar #3FA882. The first build of version 3, before the two reviews: near-neutral ash sharp rows #1C1E1F, #1E2021 and #2D2F30 beside the jade natural rows, a stage #28352F, jade-grey furniture throughout with a darker slate chrome #2A2C2F for the bus strip and the side bar only, a jade-tinted spot #D2F0E2 at 5.5%, a primary plate #349C78 (pressed #2D9773), meter readings #7BE2B8, #F0C46A, #FF8A78 and #7CCBFF, a selected lane #1D3231, the caution notice on its brown plate #40311A under an amber title.
<!-- earlier:end -->

## 11. Iconography

- One set, drawn for this product, in `src/icons.json` on a 16 unit grid (the count is in section 15): the set of version 2 with one icon more, the infinity sign of a silent level (section 4.2).
- Filled, angular shapes. Limbs are about 2 units thick. Curves are replaced by 45 degree chamfers. No outlines of varying weight, no gradients, no colour.
- Single colour. Icons are alpha masks tinted with the current text colour. At rest they are neutral; a status colour on an icon is kept for notices and for states that need attention.
- Four sizes, all tokens: 16 px in large tool bar buttons, 14 px in ordinary buttons, 12 px in tabs, menus, fields and chips, 10 px in steppers, check boxes, lane names and small marks. Nothing is drawn below 10 px.
- An icon never stands alone for an uncommon action: tool bar icons have tooltips, and status icons sit next to a word.
- No colour emoji and no pictographs or arrows from system fonts anywhere. Window controls, carets, check marks and arrows come from the set; `tools/check_sources.py` fails on an arrow character in a page.
- Render has its own icon, so that it can not be read as a second Play button. Follow playback has its own icon. Mute and solo are glyphs of the set, and so is the infinity sign of a silent level.

The brand mark in the title bar is a small vector drawing of the icon's motif: the ring in jade, the arc in soft mint, the note in the primary text colour. Beside it stands the wordmark: UTAI in the primary text colour and EDITOR in the jade line colour, 13 px semibold capitals tracked by 0.18 em, between two pearl corner brackets.

## 12. Component kit

The kit is built before any screen and no native form control is allowed outside it. The mockups contain no `select`, `input`, `textarea`, `button`, `progress` or `meter` element at all; `tools/check_sources.py` and the in-page check both fail if one appears. States are written as classes so that every state can be drawn statically. Visible in the pages: rest, on, selected, hero, no selection (two state screenshots), focus (the focus mark; in a state screenshot the focus edge of the selected clip), hover (a menu item in the vocoder popover), open (the vocoder slot; the References select in the screenshots of its popover), off (the switch of that popover, with its rows), high (hardware readings, ten state screenshots), a tooltip (the hardware item of a status bar, three state screenshots), muted (the drums track) and disabled (redo). Pressed and the focus edge of a field are defined and measured for contrast but not drawn.

The touch controls and the displays are described in section 6, the keyboard in section 7, the hero and the follow spot in section 8. The other components:

| Component | Rest | States and variants |
| --- | --- | --- |
| Furniture | Jade-grey by default; `.slate` turns a panel to slate: its ground, its section headers, the ground of its active tab and its control plates | Slate: the inspector, the side bar of the component manager, the stage strip, bus strips, the master |
| Text field, number field | A dark window, 1 px border, optional leading icon and placeholder; a number field has a right-aligned value, a unit and a stepper | Hover (strong border), focus (2 px mint edge, no glow), disabled |
| Level scale | 12 px muted labels placed by a scale token | dB scale beside a fader; LUFS scale beside the loudness bar of the master; a unit caption above |
| Meter | An 8 px column in a flat well; a meter window frames the two channel columns of a strip, 2 px apart | Lit part: 3 px segments in a lamp colour with a 1 px gap in a darker step of the same colour; zones start at dB thresholds from tokens; the top segment, the reading, one lamp step lighter; peak hold line; over lamp above each channel; loudness variant with a target line |
| Progress | An 80 by 6 px ladder in the calm lamp jade on a flat well | Render progress in the status bar; it changes at most once a second |
| Usage bar | A flat bar in a dark well with a hairline: a light fill for what UtaiEditor uses, a darker one for other programs, a dark line between them (section 6) | Full form, 6 px high, in a row with caption and value; twin bar, two bars of 24 by 3 px in one well, in a status bar and in the compact panel; high (the fills in the calm amber and its darker step, a warning icon before the device, in a display the number in the amber too) |
| Scrollbar | 12 px track in the bezel colour, square thumb | Horizontal and vertical |
| Bracket tag | 12 px semibold Latin label between two corner brackets; neutral text, the brackets carry the colour | Neutral, track coloured, signal, warning. Used for single tags: backends, kinds, languages, the hardware lane in a status bar |
| Lane strip | The hardware a component runs on: one cell for each lane the product offers on the operating system it runs on (ADR-0010), at fixed places in a fixed order, so that the rows of a list line up into columns; text in the style of the row | Lit cell (a control plate with a calm jade sill): the lane is supported. Unlit cell: its place is kept, the name is hidden, a dark sill shows. In one line where the column holds every cell; in a narrow column the strip wraps after the same number of cells in every row, so that the cells still line up. The mockups draw the four lanes of the sample: four in a line, or two by two in a narrow column. How the strip holds more lanes is a proposal, not drawn or checked yet (question 49) |
| Status chip | 20 px high, neutral icon and word on a tinted plate with a 2 px status edge | Neutral, ok, info, warning, error; "Built in" is a neutral chip with a lock |
| Tabs | Tab strip in the bezel colour | Active tab (the ground of its panel header, a 2 px top line, 8 px top-right cut, semibold label); the line is soft mint in the pane that has the focus and neutral elsewhere; context breadcrumb and panel actions on the same row |
| Panel and section headers | A bar in the chrome of its furniture with a 1 px rim and a semibold title | Optional tools on the right (count, tag, switch) |
| Menu and popover | A sunk ground darker than the desk, strong border, hard shadow | Item hover, selected item (2 px soft-mint bar on the left), item with a second line and a trailing chip, separator, title. For a choice (the References popover): a switch row with its keyboard shortcut at the end, check rows that repeat the head of a track header (identity band, name, tag, voice or source) or one line when the list is empty, a note line with an icon, and the command the note speaks of |
| Tooltip | Pressed surface, strong border, hard shadow | Plain: defined, not drawn. Table (the hardware item of a status bar): a head line, rows of a caption and right-aligned numbers, lines of running text; primary and secondary text only, because muted text is too weak on this surface |
| Notice | A quiet slate plate with a hairline; a 3 px band and an icon in the status colour, a semibold title in primary text, a wrapped body in secondary text, an 8 px bottom-right cut | Information, warning, error |
| Status mark | 6 px square, hollow and neutral at rest | A calm jade lamp for ready and on; a filled status colour only for states that need attention |
| Tile | A 20 px porcelain square with the icon of the row in ink | The mark of the selected row of a list, beside the soft-mint bar of the row |
| Resting area | A flat ground, no outline | The empty mixer area adds one action |
| Track header | A head in the material of the track (glazed, or black lacquer) with kind, name, backend tag and voice; a control line with volume, level, mute and solo; a 3 px identity band down the left edge | Selected (the control line on the selected surface); muted (the band at half strength, the mute plate lit) |
| Clip | Vocal: glazed body, a 3 px band, a name, a note thumbnail. Audio: the furniture grey, band and waveform in the identity colour | Selected (section 8); muted (body and band at half strength); render line along the lower edge (nothing when rendered, the thumbnail colour for the part that waits, the band colour for the part that is done) |
| Piano roll parts | Key column, ruler with the lamp bar, grid rows and lines, the follow spot, notes, lyric plates, pitch curve with halo, drawn in pieces that stop 2 px before a lyric plate (section 3.4), hollow control points as handles in a layer above the lyric plates, the ink overlay of the hero, phoneme row, parameter lanes, playhead with flag, part boundary, follow marker | Hero note; no selection (no hero, no spot); ghost note of another track (a translucent body with a faint edge and its lyric in muted text, section 8); a ghost lyric that runs past a short note, the lyrics of a fast passage set as running text, and one shortened before the next lyric, with its cut mark; a run of ghost notes with its bridges, with the marks at the starts of its notes where they are 9 px apart or more and without them below that; a lyric plate moved aside by a control point; hand-drawn pitch segment (light amber); lit rows when the roll has the focus; the lit stage with its slate frame in a detached window; a playhead flag that is filled in the focused pane and hollow elsewhere |

Why the selected row carries a tile and not a name plate. The critique of the first build asked for the name of the selected component on a porcelain plate, like the name of the selected clip. Built that way, a plate as long as an 18-character name was the brightest rectangle of the component manager at 1280 by 800, at 5.05 times the window mean (5.69 with the text taken out), over the limit of 5.0; a longer name would be worse. A row is not a canvas item, so its mark has one fixed size: a porcelain tile with the icon of the row. The window then measures 3.4 to 4.2.

One position function. A level is turned into a position by one function over the scale tokens: `scale.level` (dB to percent, a taper given as stops), `scale.loudness` (LUFS to percent) and the two meter thresholds in `scale.meter`. Scale labels, fader caps, track-header sliders, meter fills, zone stops, hold lines and target lines all use it, so a mark is always at the height of its number. The generator writes the two zone stops into the style sheet with the same function, and the page check compares the two.

Specified by tokens but not yet drawn: dialog (14 px cuts, window shadow, scrim), floating panel, toast, context menu, drag ghost and drop zones, several selected notes, the scaled layouts of the UI scale, the follow marker, a lyric plate moved to the row above or below its note, ghost notes of two tracks that start at the same place, a ghost lyric of which not one character fits (it is not drawn at that zoom), the model name line and the shared-memory caption of the hardware panel, a status bar whose items give way, and the context menu with "Show hardware usage".

## 13. The four windows

Each page takes `?lang=en`, `?lang=ja` or `?lang=zh`, sets the document language and fills every label from one strings table inside the page. `index.html` links the pages and shows the screenshots. Three pages take further parameters for other states.

| Parameter | Pages | What it shows |
| --- | --- | --- |
| `focus=tracks` | main window | The keyboard focus in the track view |
| `sel=none` | main window, detached roll | No note selected: no hero, no follow spot |
| `refs=1`, `refs=open`, `refs=open-off` | main window, detached roll | The References choice of the roll on; on with its popover open; off with its popover open |
| `uncheck=<track>` | main window, detached roll | That track unchecked in the References choice |
| `sample=extracted`, `sample=fast`, `sample=solo` | main window, detached roll | A variant of the sample project: the notes of the piano recording extracted, so that the piano is a reference too; the same with sixteenths and thirty-seconds, a reference whose notes start close together; no other track with notes |
| `sample=short-lead`, `sample=short-harmony` | main window, detached roll | A variant of the sample project: the chorus of the lead, or of the harmony, has a passage of sixteenths and eighths with lyrics of one and two characters. The roll of the other voice shows it as a reference whose lyrics do not fit their notes |
| `load=high`, `load=both` | all three | Hardware readings that are high: a render with the video memory nearly full; every reading of both devices |
| `tip=hw` | main window, detached roll | The tooltip of the first hardware item of the status bar |
| `handle=lyric` | detached roll | A pitch control point set where a lyric stands: the lyric moves aside |
| `bridge=off` | main window, detached roll | Ghost notes without the bridges of a run, to measure what the rule prevents; no screenshot is kept |
| `edges=keep` | main window, detached roll | Ghost notes that keep their side edges under a lyric that runs over them, to show that the checks see such an edge (`tools/ghost_edge_test.py`); no screenshot is kept |

One sample project drives every window (`mockups/sample-project.js`), so two windows that show the same thing can not disagree.

The main window (`mockups/main-window.html`), from top to bottom:

1. Title bar, 32 px, one bar only, on the bezel, with the jade line along its foot. Brand mark and wordmark, the menu (File, Edit, View, Track, Render, Components, Help), the document name with the unsaved mark and state in the centre, window controls on the right.
2. Tool bar, 52 px, on the chrome. Transport (to start, play, stop, loop); the transport display with position in bars:beats:ticks, time, tempo and meter; the tool group (pointer, pen, split, eraser); snap and grid; follow playback, metronome, undo, redo; on the right the layout select and the primary Render button.
3. Track view. A 280 px header column on the desk and a time ruler with tempo and meter marks and the loop range. Each track header has a head and a control line on a fixed grid. The head, in the material of the track: a kind icon, the name at 15 px semibold, a bracket tag with the backend or kind (UTAU, RVC, AUDIO, BUS) and the voice or format. The control line, on the desk: a volume slider of fixed width at a fixed position, its value in dB in a fixed column, then mute and solo at the right edge. The 3 px identity band runs down the left edge. Lanes on the indigo tray show vocal clips with note thumbnails and audio clips with waveforms. The loop range is a faint tint under the clips; only the bar on the ruler and the two boundary lines are drawn over them. An "add track" row ends the list, and the area below it is flat.
4. Bottom dock with tabs: Piano Roll, Mixer, Workflow, Log. The tool row of the roll holds the tools, snap and follow, the two layer switches (pitch curve, phonemes), the References choice (section 8) and the lyric language. The piano roll on the jade tray shows the keyboard, notes with lyrics, the pitch curve, the hero and the follow spot; below it, on the slate ground, the phoneme row and one parameter lane.
5. Inspector on the right, 320 px, on the slate desk, with tabs for the selected note and the selected track. The Note tab ends with the "Track voice" section (voicebank, resampler, phonemizer). With no note selected the Note tab says so in one line, says what to do in a second, and keeps the "Track voice" section.
6. Status bar, 24 px, on the bezel: current job with progress, selection, hardware (one item a device with its compact usage, the lane in use as a tag beside the device it runs on, section 6), audio format, interface language.

Minimum useful height of the docked piano roll. The docked roll shows at least 12 note rows, one octave, at the smallest checked window (`layout.minRollRows`). A window lower than 860 px switches to a compact layout: track rows 46 px instead of 54 (heads 22 instead of 26), the parameter lane 36 px instead of 60, the dock takes 54% of the height instead of 50%, rounded to whole pixels, and the hardware panel of the component manager takes its compact form (section 6). Measured by the page check, the docked roll shows 14.8 rows at 1600 by 1000 and 12.1 rows at 1280 by 800; the check fails below 12. The compact layout hides no control and no reading; in the hardware panel the captions of load and memory become tooltips.

Docking and detaching. The piano roll, the node workflow, the mixer and the log are dockable panels; a panel can be dragged out into a real operating system window. A docked panel is a tab with its context (track, clip, backend tag) and three actions (detach, maximise, close). A detached panel is a window with a slim 28 px title bar (panel icon and name, context, the project name with the unsaved mark, a "Dock into main window" button, window controls), a slim 40 px tool bar and a 24 px status bar. It has no menu; menus exist only in the main window. A detached window uses the same theme and language as the main window.

| Page | What it shows |
| --- | --- |
| `main-window.html` | As above. The lead vocal track uses a UTAU voicebank and has Japanese kana lyrics; the harmony track uses RVC; the drums track is muted; the chorus clip is selected and partly rendered, the harmony clip is waiting to be rendered. The roll has the keyboard focus; one note is selected, its phrase is lit, and the inspector shows the note |
| `piano-roll-window.html` | The piano roll detached into its own window for the harmony track, with Mandarin lyrics, as the lit stage in a slate frame. A stage strip on the slate desk shows which candidate each stage of the track uses (phonemizer, duration, auto-pitch, content model, voice backend, vocoder), each with its status in words and its number of candidates. The vocoder slot is open and lists the candidates that fit the track, including one that is not bundled. A small transport with a position display. Three parameter lanes under the phoneme row (loudness, formant, tension), each in its lane colour. The hero is a pale blue plate, the colour of the harmony track. The tool bar holds the References choice, which is off in the 24 screenshots. The status bar shows a short hint, the note count, the selection, the devices of this computer with their usage, the lane the track renders on as a tag beside its device, and the lyric language of the clip |
| `component-manager.html` | Three places: a side bar on the slate desk with categories and counts and, at its foot, the hardware of this computer in one display laid out by device, for each device its usage and the lanes that run on it, with a lamp for each lane that is ready; a list on the desk with a column header where every row shows name, version, kind, licence, size, the hardware it runs on (the lane strip) and status; a script plugin row with granted and not granted permissions, under a group header that names the licence of the plugin SDK; a theme row and three interface language rows shown as built in; a detail pane on the indigo tray for a non-commercial vocoder shown as "Not bundled: download from the original source", with a black lacquer head (title, kind tag, status chip), a quiet notice, the primary action, a display with version and size, then licence, the hardware it runs on, audio format, publisher, source host with a reachability line in words, the attribution text, the catalogue signature and the pinned hash in a display. The catalogue-signature row of the detail pane and the catalogue item of the status bar show the state at distribution time: a signed catalogue is agreed but deferred, and until it exists integrity rests on pinned hashes (ADR-0004, item 7). The selected row carries the porcelain tile. In the window 1000 px high the sixteen rows fit exactly; in the window 800 px high the list scrolls and the kit scrollbar shows |
| `mixer.html` | Channel strips for five tracks and a master: a head (name, tag, voice or format) in the material of the track, output, insert slots with lamps, sends with a level in dB, pan, then a sunk well with the dB scale, the ivory fader and the meter window with two peak columns, hold lines and over lamps; below it the readout display (Fader, Peak hold, Loudness; on the master also True peak) and mute and solo. Track strips are on the jade-grey desk; the bus strip is on the slate desk and the master on the slate chrome, inside a 2 px jade frame, with a jade head and a jade well, a loudness target field, the integrated loudness and a loudness bar with its LUFS scale. The empty area between them is a flat, darker ground with "Add bus". One track of the sample project is drawn over full scale on purpose, to show the over state |

Screenshots are in `shots/` as `<page>-<lang>-<width>x<height>.png` at 1600 by 1000 and 1280 by 800, rendered at 100% scale with grayscale antialiasing, with the stand-in system fonts for the interface and the monospace and with the font files of the display face. View them at 100%. `shots/states/`, which `tools/shoot.py` renders and which is not kept in the repository, holds the 52 state screenshots of 23 states; the table below is written by `tools/check_sources.py --write-doc` from the list in `tools/shoot.py`. A state whose text does not depend on the language is kept in English; a state with a popover or a tooltip in all three languages; a state whose layout is tight in the smaller window at both sizes.

<!-- states:begin -->
| State | Parameters | Languages | Sizes | Screenshots |
| --- | --- | --- | --- | ---: |
| `main-window.tracks-focused` | `focus=tracks` | en | 1600 by 1000 | 1 |
| `main-window.no-selection` | `sel=none` | en | 1600 by 1000 | 1 |
| `main-window.references` | `refs=1` | en | both | 2 |
| `main-window.references-dense` | `refs=1&sample=extracted` | en | both | 2 |
| `main-window.references-open` | `refs=open&sample=extracted` | en | both | 2 |
| `main-window.references-fast` | `refs=1&sample=fast` | en | both | 2 |
| `main-window.references-short` | `refs=1&sample=short-harmony` | en | both | 2 |
| `main-window.high-load` | `load=high` | en | both | 2 |
| `main-window.high-load-both` | `load=both` | en | both | 2 |
| `main-window.hardware-tip` | `load=high&tip=hw` | en, ja, zh | 1280 by 800 | 3 |
| `piano-roll-window.no-selection` | `sel=none` | en | 1600 by 1000 | 1 |
| `piano-roll-window.references` | `refs=1` | en, ja, zh; en | 1600 by 1000; 1280 by 800 | 4 |
| `piano-roll-window.references-open` | `refs=open` | en, ja, zh | both | 6 |
| `piano-roll-window.references-open-off` | `refs=open-off` | en, ja, zh | 1600 by 1000 | 3 |
| `piano-roll-window.references-extracted` | `refs=open&sample=extracted&uncheck=lead` | en, ja, zh | 1600 by 1000 | 3 |
| `piano-roll-window.references-empty` | `refs=open&sample=solo` | en, ja, zh | 1600 by 1000 | 3 |
| `piano-roll-window.references-dense` | `refs=1&sample=extracted` | en | both | 2 |
| `piano-roll-window.references-fast` | `refs=1&sample=fast` | en | both | 2 |
| `piano-roll-window.references-short` | `refs=1&sample=short-lead` | en | both | 2 |
| `piano-roll-window.high-load` | `load=high` | en | both | 2 |
| `piano-roll-window.moved-plate` | `handle=lyric` | en | 1600 by 1000 | 1 |
| `component-manager.high-load` | `load=high` | en | both | 2 |
| `component-manager.high-load-both` | `load=both` | en | both | 2 |
<!-- states:end -->

Wording. The wording in the three languages is carried over from version 2, with four labels changed after the critique: in Japanese the section "Pitch transition" of the inspector is ピッチ遷移, the note count of the status bar reads このクリップのノート数：20, and the label of the stage strip is 処理段階 (处理阶段 in Chinese), so that it can not be read as the stage of a theatre beside a roll this document calls the stage. None of the wording was checked by a native speaker; that review is still needed (section 16, question 23).

Wording of the additions, as unverified as the rest.

| Where | English | Japanese | Chinese |
| --- | --- | --- | --- |
| The column of the component list (was "GPU lanes") | Hardware | ハードウェア | 硬件 |
| The line of the detail pane (was "Supported lanes") | Runs on | 対応ハードウェア | 支持的硬件 |
| The category and group of the runtimes (was "Runtimes and GPU lanes") | Hardware runtimes | ハードウェア用ランタイム | 硬件运行时 |
| The title of the hardware panel (was "GPU lanes on this computer") | Hardware on this computer | このコンピューターのハードウェア | 本机硬件 |
| The label before the lane tag in both status bars (was "GPU lane") | none: the name of the device the lane runs on stands there (GPU 0) | the same | the same |
| A row that needs no hardware (was "No GPU needed") | Not applicable | 該当なし | 不适用 |
| The states of a lane in the panel (were "Ready", "Not installed") | Ready; No runtime | 使用可能; ランタイムなし | 可用; 未安装运行时 |
| What each lane runs on (tooltips): cuda13; cuda12-legacy; dml; cpu | GPU with CUDA 13; GPU with CUDA 12 (older drivers); Any GPU with DirectX 12 (DirectML); Processor only, no GPU needed | CUDA 13 対応の GPU; CUDA 12 対応の GPU（旧ドライバー向け）; DirectX 12 対応の GPU（DirectML）; CPU のみで動作（GPU 不要） | 支持 CUDA 13 的 GPU; 支持 CUDA 12 的 GPU（适用于旧版驱动）; 支持 DirectX 12 的 GPU（DirectML）; 仅使用 CPU，无需 GPU |
| Captions of the usage rows | Load, VRAM, Memory | 使用率, VRAM, メモリ | 利用率, 显存, 内存 |
| The lines under a reading in the panel | UtaiEditor 38%; Other 4%; 9.8 GB free | UtaiEditor 38%; その他 4%; 空き 9.8 GB | UtaiEditor 38%; 其他 4%; 空闲 9.8 GB |
| Rows and columns of the tooltip | In use; Other programs; Free; Video memory | 使用中; 他のプログラム; 空き; ビデオメモリ | 已用; 其他程序; 空闲; 显存 |
| The cause of a warning, memory of a GPU | Video memory is almost full. Another model may not fit. | ビデオメモリの空きがわずかです。別のモデルを読み込めない可能性があります。 | 显存即将用尽，可能无法再加载其他模型。 |
| The cause of a warning, load | Other programs are using most of GPU 0. Renders will be slower. | 他のプログラムが GPU 0 の大半を使用しています。レンダリングが遅くなります。 | 其他程序占用了 GPU 0 的大部分算力，渲染会变慢。 |
| The References control and its values | References; 1 shown; None shown; Off | 参照トラック; 1 本を表示中; 表示なし; オフ | 参考轨道; 已显示 1 条; 未显示; 关闭 |
| The popover: switch, caption, empty list, mark of an audio track | Show references; Other tracks with notes; No other track has notes yet.; notes extracted | 参照トラックを表示; ノートのある他のトラック; ノートのある他のトラックはまだありません。; ノート抽出済み | 显示参考轨道; 其他包含音符的轨道; 还没有其他包含音符的轨道。; 已提取音符 |
| The note line of the popover and its command | Audio tracks appear here once their notes are extracted.; Extract notes from audio… | オーディオトラックは、ノートを抽出するとここに表示されます。; オーディオからノートを抽出… | 音频轨道提取音符后会显示在这里。; 从音频提取音符… |

Four strings were reworded by decisions of the project lead (section 19). The Japanese line of the tooltip that says what "UtaiEditor" includes ends in も含まれます where it ended in を含みます: UtaiEditor の使用分には、レンダリング用ワーカーとプラグインも含まれます。 The Chinese state of a lane without its runtime reads 未安装运行时 where it read 无运行时. The Chinese caption of the References popover reads 其他包含音符的轨道 where it read 其他含音符的轨道, and the line of the same popover for an empty list follows it: 还没有其他包含音符的轨道。 where it read 还没有其他含音符的轨道。

The lanes keep their names as values (cuda13, cuda12-legacy, dml, cpu). The tooltips of the other lanes of ADR-0010 (amd-rocm, intel and webgpu, and coreml/mps on a Mac) are not written yet; their wording is open (question 49). The word "lane" is no longer on any page: the interface says "Hardware", and "lane" stays the internal name of one way to run a model, in the tokens, the class names and this document. Two values were reworded after the review so that they read as states and not as commands: 1 本を表示中 and 已显示 1 条 (they were 1 本を表示 and 显示 1 条). The hint in the status bar of the detached roll is the approved one in all three languages. The Chinese text of the notice in the component manager is reworded: at 1280 by 800 it broke after its first clause and left a short first line; it now reads 此声码器采用非商业许可，UtaiEditor 未内置。请从发布方获取，使用前会核对固定的哈希值。 and sets there as two lines of nearly equal length, one sentence each.

## 14. The VOCALOID homage, without copying

The homage is carried by conventions of the genre, not by anything taken from a product:

- the piano roll is the heart of the window, with the lyric written on the note, the pitch curve drawn over the notes and parameter lanes under them;
- a keyboard down the side of the roll that looks like a keyboard: ivory keys, black keys, a shadow;
- a cool jade light on a dark body, with one warm pink mark for the playhead;
- hardware manners: displays with coloured ink, segmented level meters with over lamps, ribbed fader caps, cut corners, a dark bezel;
- Japanese manners: corner brackets for labels, lacquer, porcelain and ivory as the three materials, kana on the notes and a Japanese-first typographic setup.

What is deliberately not done: no layout, icon, artwork, logo, character or name of any product is reproduced, and no product's colour values are used. The palette comes from this project's own icon. Not verified: no comparison against a specific VOCALOID editor release was made here or in the earlier versions.

## 15. Tokens, generator and checks

- `tokens.json` groups: `palette`, `color` (pane, surface, border, text, accent, inlay, status, selection, control, display, brand, track, clip, trackView, lane, pianoRoll, meter, usage), `mix` (opacities and mix ratios, among them the body, the two bridge tones and the edge of a ghost note), `scale` (the level taper, the meter thresholds in dBFS, the loudness scale, the marks from which a memory reading and a load reading are high), `font` (with the type rules and, for the display face, its release, its licence, its files with size and SHA-256, its line metrics, the air round the decimal point of a 13 px reading and the rule for the infinity sign), `shape`, `space`, `size`, `layout` (with the UI scale, the phrase rule and the tail rule of the follow spot, the rules for a pitch curve at a lyric plate and for a lyric at a control point, the fixed fields of the transport readout, the rules of the notes shown from other tracks, of their runs with the marks at the starts of the notes and of their lyrics as running text with the cut mark, and the rules of the hardware display on a real computer), `elevation`, `z`, `motion` (durations, easing, follow playback, the follow spot, meters, the hardware usage, blinking, pointer feedback, transitions, background updates, pixel snapping, rules). A value in braces refers to another token.
- `tools/build_kit.py` resolves the references and writes `mockups/kit.css` and `mockups/kit.data.js`. It refuses component rules that contain a colour literal, read an undefined variable, use spacing off the scale, or carry a literal letter-spacing, opacity, mix ratio or icon size. `--fonts bundled` puts the proposed bundled families first in the stacks of the interface and the monospace. The display face is the bundled one in both modes: the generator writes its `@font-face` rules from the files in `fonts/`, by a path inside this folder, and stops when a file is missing or is not the file the tokens describe. The air round the decimal point of a 13 px reading is a generated variable as well (`--f-display-point-space`), because a component rule may not carry a literal spacing.
- `tools/make_palette.py` computes the identity colour steps of section 3.6 and writes them into `tokens.json` with `--write`.
- `tools/contrast.py` measures the contrast pairs (WCAG and APCA) and the colour differences of section 3.8, writes `contrast.json`, rewrites Appendices A and B with `--write-doc`, and exits with an error when a pair is outside its limits, an identity colour is too close to an accent or to another identity colour, or one of its colour self-tests fails.
- `tools/shoot.py` renders the 24 screenshots with headless Microsoft Edge, with sub-pixel text rendering turned off; with `--states` it renders the 52 state screenshots (23 states, each with the languages and window sizes it is rendered in); with `--lint` it runs the check built into the pages instead. That check walks the rendered page and reports: a missing translation, an ordinary space next to kana or kanji, a native control, a radius above 2 px, content wider or taller than its box or the window, text below 11 px (13 px for Japanese and Chinese), a label that wrapped where wrapping was not intended, a row of tags or chips that leaves one alone on its last line, a wrapped Japanese line that starts with a particle or closing punctuation, clipped text, text contrast under 4.5:1 against the backgrounds of its ancestors (under 3:1 for the lyric of a ghost note, the one exception), a ghost lyric that starts before its note or later than half of its note allows, that has a note or a lyric plate of the edited track across it, or that an edge of a ghost note crosses, a face that should come from a font file and was not loaded, overlapping text, a meter zone stop that differs from the position function, and a docked piano roll under the minimum number of rows. It also reports how much of the status bar is free and whether an item of it gave way. All 24 screenshots and the 52 state screenshots report no issue, and so does every state in all three languages at both sizes (`--lint --states --every`, 138 page checks). The browser needs a profile folder and a temporary folder, `edge-profile` and `tmp`. Both hold data of the computer they were made on (the browser copies the signed-in account into a new profile, and its logs name local paths), so they exist only while a tool runs: every tool that starts the browser does so inside one session of `shoot.py`, which removes what an interrupted run left before it starts and removes both folders when it ends, also after an error, a timeout or an interruption. A browser that does not answer in time is stopped together with the processes it started. One tool runs at a time; a second one that finds the session in use stops and touches nothing. Because nothing is kept between two runs, a tool that needs the text boxes of the page check runs that check itself. `shoot.py` also writes `shots/manifest.json`: for every screenshot the SHA-256 of the file and a digest of the sources of its page (the page, the scripts, the generated kit and the font files), so that `check_sources.py` finds a screenshot that is older than its sources. `--clean` removes the two folders, should a run that was killed from outside have left them.
- `tools/pixel_contrast.py` measures every text against the pixels behind it on the screenshots, with WCAG and APCA (section 3.8). It runs the page check itself, for every screenshot that is kept, so the text boxes are those of the pages as they are now. It holds every text to 4.5:1 except the boxes the page check marks as the lyric of a ghost note, which it holds to 3:1; it accepts that mark only for the lyric element of a ghost note in the grid of a roll. For such a lyric the frame of its note, the top and the bottom edge in the two top and the two bottom rows of the box, is not a ground; every other colour in the box is, an edge that crosses the lyric included.
- `tools/comfort_lint.py` checks the comfort targets CT-01 to CT-15 on the screenshots and tokens of a design folder (this one, or another one given with `--design` and a label), writes `comfort.json` and the table of section 10.3, and exits with an error when a target fails; with `--states` it checks the state screenshots. Its docstring lists every threshold. Each run in `comfort.json` names what it was measured on (the SHA-256 of `tokens.json` and a digest of the screenshots) and, for every screenshot, the number of text styles its window uses. `--hot-self-test` and `--contact-self-test` check the hot-spot search and the contact count against plain code and made-up images. `tools/comfort_probe.py` and `tools/comfort_probe.js` collect the page geometry it needs, inside a session of `shoot.py`.
- `tools/check_sources.py` checks the pages for colour literals, undefined variables, native controls, emoji, arrow characters, network addresses and the style rules above; checks every string for all three languages, for use on its page and for the no-break space rule; counts the variables no rule reads; and checks that the ratios, differences, counts and colour values quoted in this document match `contrast.json`, `tokens.json` and its own counts, that Appendices A and B are the tables `contrast.py` writes, that the comfort table is the one the lint wrote, that the lint reports no failed target for this version or its states, that the table of the states in section 13 is the list in `shoot.py`, that every number of states or of state screenshots the text quotes is the number there, and that no passage about the notes shown from other tracks names the pointer resting on a note as a way to read something. It checks that nothing is stale: that `contrast.json` is what `contrast.py` measures from `tokens.json` now, that the two runs of this version in `comfort.json` were measured on the `tokens.json` and the screenshots of the folder, that every screenshot `shoot.py` lists is there, is the file the manifest names and was rendered from the sources of its page as they are now, and that `index.html` lists the same states. It checks that the folder is clean: nothing lies at its top but what belongs there, so the browser profile and the temporary folder of `shoot.py` fail it, and no image carries a text or metadata chunk. And it scans every text file of the folder, whatever its place, with a short list of general privacy rules (absolute local paths, home folders, user and temporary folder variables). Further patterns can be read from a local text file named by the environment variable `CHECK_SOURCES_PRIVATE`; that file is not part of this folder. With `--write-doc` it writes the counts block below and the table of the states.

- `tools/font_check.py` checks the font files of the display face: that each is the file the tokens describe, of the family and weight they say; that the licence text beside them is the SIL Open Font License 1.1 with the copyright line of the files; that the ten figures have one advance width with no feature switched on and that plus and minus are as wide; that every character a reading is set in is in every file; that `kit.css` loads them from this folder and names no address outside it; and, from the text boxes of the page check, which it runs itself for every screenshot that is kept, that every text a page sets in the display face consists of figures and the signs of a reading alone: no unit, no word, no infinity glyph, no Japanese or Chinese text. `tools/fontinfo.py` reads what these checks need from a font file (advance widths, the character map, names, weight class, line metrics, feature tags) with the standard library alone. `tools/font_sheet.py` checks the candidate files against `fonts/candidates/candidates.json`, renders the candidate sheet and cuts its crops, and fails when a face of the sheet was not loaded from its file. It works on the record of the candidates in `fonts/candidates/`, which is kept outside the repository, so it can not run from the repository alone. `tools/ghost_edge_test.py` is a self-test of two checks: it renders the reference whose lyrics do not fit with the side edges of the ghost notes left under the lyrics (`?edges=keep`), and fails unless the page check and the pixel pass both report them and both are silent on the page as designed.

What was adapted in the checks, and why. The first build of version 3 unified the lint of the three concept explorations and gave it the recalibrated thresholds of section 10.2, each a named constant listed in the docstring. The revision after the two reviews changed the checks in the first list below, and the revision after the final check those in the second, each because a review showed that the check did not see what it was meant to see, or because the design changed what it checks.

- `comfort_lint.py`, CT-11. The green-cyan share is now taken of the chromatic pixels of a window (OKLCH C of 0.004 or more), as the target is worded and as the diagnosis counted version 1; the first build divided by all pixels, which reads lower (section 10.2). The dark hue band is counted the same way. Both shares of all pixels are still reported, without a limit. A new token check holds every palette ground clear of the chroma floor.
- `comfort_lint.py`, CT-01. New: the two colours of a large repetitive pattern, when both parts are wide, may differ by dE00 3.0 at most. The luminance measures did not see the green and grey row stripes of the first build.
- `comfort_lint.py`, CT-04. The mean luminance against the window mean is taken on the keys alone, without the label gutter, which had diluted it.
- `comfort_lint.py`, CT-09. Saturated contacts are counted over the eight neighbours of a pixel, as the violet contacts always were; with four neighbours the lint had missed curve ends that touched the rim of a note.
- `comfort_lint.py`, CT-10 and CT-14. New token checks for the follow spot: the rows it lights keep the chroma cap of a canvas and stay dE00 4 to 12 from the ruler and the lanes, in the tray and on the stage; its motion rules are present.
- `comfort_lint.py`, token names. The body and waveform of an audio clip are read from `bodyAudio` and `waveAudio`.
- `comfort_probe.js`. It reports the rectangle of the keys alone, names the side bar and the bus strip as desk grounds (they are slate desks now), and leaves out a text that an open popover covers or cuts with its edge.
- `mock.js`, page check. The same rule for a text cut by a popover (centre and four corners of its first line), so that `pixel_contrast.py` does not measure a lyric against the popover that hides half of it. This became necessary when the third lane moved notes under the popover of the detached roll.
- `shoot.py`. Two more states: the main window and the detached roll with no note selected.
- `contrast.py`. The pair list follows the roles of this revision: text on the slate furniture and on the lit slate, notices on their slate plate, the stage with its slate ruler, gutter and lanes, the glazed and lacquer heads, the porcelain tile, the jade lines, the lit primary plate, the lamp readings, the lane of the selected track. 320 pairs instead of 283.
- `make_palette.py`. The two audio clip steps are renamed; the values it computes are unchanged.
- `build_kit.py`, `comfort_probe.py`, `pixel_contrast.py`, `pngtool.py`, `tokenlib.py`, `check_sources.py`: unchanged in that revision.

After the final check:

- `comfort_lint.py`, CT-09. The two saturated counts used to leave out every text line box (grown by 1 px) and every element of 20 by 20 px or less as whole rectangles. A lyric plate is such an element and carries such a box, so a curve that ended on the rim of a plate was never counted. Now only the pixels of glyphs and of icons are left out, found by their colour, and the meters; section 10.4 has the rule. For a design rendered with sub-pixel text (version 1) the glyph test is made channel by channel, so that its colour fringes are not counted as contacts.
- `comfort_lint.py`, CT-09, a new check. The same count with glyphs and icons included, only meters left out, limit 0. It cannot pass where a count without masks fails outside a meter. Its detail reports the contacts inside meters.
- `comfort_lint.py`, `--contact-self-test`. Five made-up images: a curve end on the rim of a lyric plate inside the box of its lyric (must be found), the same with one dark pixel between (must not), a coloured glyph and a coloured icon on a coloured ground (left out of the first counts, found by the new one), the lit zones of a meter (reported, not limited).
- `comfort_probe.js`. It reports every icon with the colours it is drawn in.
- `contact_count.py`, new. A second count for CT-09 with no masks and no page geometry, for a check of the lint from outside it. With it the screenshots of the revision before measure 16 and 15 px in the detached roll and 2 and 1 px in the main window, and those of this revision 0; both also show the 30 and 32 px inside the lit meters of the mixer.
- All four runs in `comfort.json` were measured again with the lint as it is now. Apart from the new row, version 2 is unchanged by it, and version 1 changes in one cell, from 0 to 420 px to 0 to 430 px for saturated shapes: contacts inside text boxes and small elements, which the old rule left out there as well.
- `build_kit.py`, `comfort_probe.py`, `contrast.py`, `shoot.py`, `pixel_contrast.py`, `make_palette.py`, `pngtool.py`, `tokenlib.py`, `check_sources.py`: unchanged in this revision.

With the first build of the additions after the approval (the list after this one says what the revision after its two reviews changed again):

- `mock.js`, page check. One exception to 4.5:1, written as such: the lyric of a ghost note needs 3:1 against the body of its note. The lower floor is given to one element (`.ghost-lyric` inside `.note--ghost`) and to nothing else, and every text box the check reports carries its tier. New: the free width of the status bar is reported (`statusSpare`).
- `pixel_contrast.py`. It applies 3:1 to the boxes of that tier and 4.5:1 to all others, reports a box that claims the tier outside a ghost note as a problem, and prints the ghost lyrics apart, with their number and their range.
- `comfort_probe.js`. It marks the text of a ghost lyric.
- `comfort_lint.py`, CT-06. The lyrics of ghost notes are taken out of the check of the lowest text contrast and measured in a check of their own, 3.0 to 5.2:1, on the screenshots and from the tokens for the eight identity colours on the twelve rows a ghost note can lie on. The limit of every other text is unchanged.
- `comfort_lint.py`, CT-15. A new token check: the hardware usage is specified (at most one update a second, no transition, no blinking, a high mark of 80% or more and a lower mark to clear it).
- `contrast.py`. 45 more pairs, 365 in all: the lyric of a ghost note on the lightest and on the darkest row for each identity colour, under a rule of its own (3.0 to 5.2); the edge and the body of a ghost note, reported; the identity band in the References popover; the fills of a usage bar.
- `shoot.py`. A state names the languages it is rendered in; there are eight states and twelve state screenshots; a full `--states` run removes a screenshot that is no longer a state; the page check line shows the free width of the status bar.
- The runs "after" and "states" of `comfort.json` were measured again. The runs of versions 1 and 2 are as they were, so the two new rows read "not measured" for them.
- `build_kit.py`, `comfort_probe.py`, `check_sources.py`, `contact_count.py`, `make_palette.py`, `pngtool.py`, `tokenlib.py`: unchanged.

After the two reviews of the additions:

- `comfort_probe.js`. Ghost notes are no longer left out of the pattern search with the edited notes. The probe reports every ghost note with its track, and for a ghost lyric the ground it lies on (the stage or the tray) and whether it reaches outside the body of its note.
- `comfort_lint.py`, CT-01. Three new checks for every run of ghost notes, on the screenshots and from the tokens (section 10.4). With the bridges of a run switched off (`?bridge=off`) the dense states fail all three, at 0.36 to 0.52, 0.28 to 0.39 and dE00 7.2 to 8.1: the lint now sees what the comfort check had found by hand.
- `comfort_lint.py`, CT-06. The lyric of a ghost note has two ranges, 3.0 to 4.2 on the lit stage and 3.0 to 5.2 on the docked tray, and a check that none reaches outside its note.
- `comfort_lint.py`, CT-15. The specification of the hardware usage is checked part by part: the dead band, the two kinds of high mark and that the load of the application itself has none, the time a warning stays, the slower rate under reduced motion, the setting that hides the readings.
- `contrast.py`. 400 pairs instead of 365: the lyric of a ghost note on the lightest and the darkest row of the stage and of the tray for each identity colour, under two rules; the body of a ghost note against its row on both grounds and against the bridge of a run; the calm amber of a high reading as a fill and as a number; the text of a tooltip. One more reported neighbour pair, the calm amber beside the caution colour and beside hand-drawn pitch.
- `make_palette.py`. A fourteenth step, `ghost`, at L* 62 and C*ab 12 for every hue.
- `shoot.py`. A state names the languages and the window sizes it is rendered in; there are 19 states and 44 state screenshots. `--lint --states --every` checks every state in all three languages at both sizes, also where no screenshot is kept.
- `mock.js`, page check. A ghost lyric that reaches outside its note is an issue. The check reports how many items of a status bar gave way.
- The runs "after" and "states" of `comfort.json` were measured again. The runs of versions 1 and 2 are as they were, so the new rows read "not measured" for them.
- `build_kit.py`, `comfort_probe.py`, `pixel_contrast.py`, `check_sources.py`, `contact_count.py`, `pngtool.py`, `tokenlib.py`: unchanged.

With the display face of the readouts and the decisions of the project lead (section 19), as the revision stands:

- `tokens.json`. `font.family.display` (the face, its release and licence, its two files with size and SHA-256, its line metrics, `pointSpace` and the rule for the infinity sign), `font.rules.displayOnlyFor` and `displayNeverFor`; `monoOnlyFor` no longer names the readouts. `layout.transport`, the fixed fields of the transport readout. `mix.ghostBridge` is unchanged at 16.5%, and `mix.ghostBridgeMarked` (17.5%) is new. `layout.references` has `runStart`, `runStartGap`, `runStartMinSpacing` (9) and `runStepMinSpacing` (16) for the marks of a run, and `lyricFlow`, `lyricCut`, `lyricLimit`, `lyricEdges`, `lyricGap`, `lyricJoinGap`, `lyricMaxDrift` and `lyricCutMark` for the lyrics. The theme is version 0.12.0.
- `build_kit.py`. The `@font-face` rules and the variable of the display face; the font files are compared with the tokens; the variable for the air round the decimal point; `kit.data.js` names the faces a page waits for.
- `src/icons.json`. One icon more, the infinity sign (69 icons).
- `mock.js`. A page builds itself once the font files are loaded (`UTAI.start`). A reading is written by `UTAI.reading` (the decimal point in a span of its own, the infinity sign as an icon), and `UTAI.readoutFields` gives the cells of a transport readout their fixed widths. Ghost lyrics lie in a layer of their own and are set as running text; a run keeps the marks at the starts of its notes, in the three cases of section 8. Page check: a face that did not load is an issue; a ghost lyric is known by its element in the grid of a roll and the ghost note it names, is measured against the body of that note, and is an issue when it starts before its note, starts later than the drift allows, has a note or a lyric plate of the edited track across it, or is crossed by an edge of a ghost note. The issue "a ghost lyric reaches outside its note" is gone, by the project lead's decision. Every text box says which of the three faces it is set in.
- `comfort_probe.py`, `comfort_probe.js`. The font files are copied beside the copy of the pages, and the probe runs after the page has built itself. A ghost lyric carries the rectangle of its note and whether anything lies across it.
- `comfort_lint.py`, CT-12. A text style is counted by one of three faces, and the characters in the display face count with the monospace characters under the one limit of 20%.
- `comfort_lint.py`, CT-01. The profile of a run keeps the marks at the starts of its notes. From the tokens the first harmonic is taken for each of the three cases of a run, and the worst counts: marks with the bridge of a marked run, at every spacing from 16 px up; marks with the rest in the body tone, from 9 to 15 px; no marks, with the approved bridge tone.
- `comfort_lint.py`, CT-06. The lyric of a ghost note is measured on the body of its note for its two ranges and, where it runs past its note, on the row against the floor alone, a new row of the table. The check that no lyric reaches outside its note is replaced by the check that nothing lies across a ghost lyric. The frame of the note in the top and the bottom rows of the box is no ground; an edge across the rows of the glyphs is one.
- `pixel_contrast.py`. The tier of a ghost lyric is accepted for the lyric element in the grid of a roll. A first form of this revision took a second colour as a ground only where it formed an area of 2 by 2 px, after one lyric of the new states had measured 2.82:1 against the top and the bottom edge of its short note. The review found that this also hid a side edge that runs through the glyphs. The rule is narrow now: only the frame rows are left out, a side edge is measured, and the drawing takes the side edges away under a lyric (section 8).
- `ghost_edge_test.py`, new. It shows that the page check and the pixel pass see an edge across a ghost lyric (above): with the edges left in place the page check reports 8 crossings and the pixel pass finds 5 lyrics under 3:1, the lowest at 2.82; on the page as designed, none.
- `contrast.py`. 428 pairs instead of 400: the muted text of a ghost lyric on the lightest and the darkest row of the stage and of the tray, held to 4.5 as ordinary text; the mark at the start of a note in a run, its left edge against the free pixel before it, on both grounds for each identity colour, reported; and the body of a ghost note against the bridge of a marked run, beside the pair for the approved bridge, reported.
- `shoot.py`. Four more states: 23 states and 52 state screenshots. A session holds the browser profile and the temporary folder and always removes them; one tool runs at a time; a browser that does not answer is stopped with its processes; four browsers render at once, each with a profile of its own (the screenshots are the same, byte for byte, as with one); the manifest of the screenshots.
- `pixel_contrast.py`, `font_check.py`, `styles_view.py`, `salience_view.py`. Each collects what it needs from the pages itself, inside a session, where it used to read files an earlier run had left in the temporary folder.
- `comfort_lint.py`. A run names the tokens and the screenshots it was measured on and the text styles of each screenshot; `--findings` writes every finding of a run to a file; the option to reuse the probe data of an earlier run is gone with the folder that held them.
- `check_sources.py`. The checks that nothing is stale and that the folder is clean, the table of the states, Appendices A and B compared with the tables `contrast.py` writes, and the privacy scan over every text file of the folder.
- New: `fontinfo.py`, `font_check.py`, `font_sheet.py`. `styles_view.py` names the three faces.
- The runs "after" and "states" of `comfort.json` were measured again. The runs of versions 1 and 2 are as they were, so the new row reads "not measured" for them.
- `contact_count.py`, `make_palette.py`, `pngtool.py`, `tokenlib.py`, `cv.py`: unchanged.

Counts, written by `tools/check_sources.py --write-doc`:

<!-- counts:begin -->
- Theme variables generated from the tokens: 377. Read by a component rule, a page rule or a generated class: 357. Not read by any rule: 20.
- Unread, but another token points at the value (the generator writes the resolved value into the variable that points at it, and rules read that one). Count: 5. Names: `--c-accent-manual`, `--c-accent-range-dim`, `--c-accent-signal`, `--c-accent-structure`, `--c-text-ink`.
- Unread and not needed by these pages; kept for the product (states, sizes and layers the mockups do not show). Count: 15. Names: `--c-lane-breath`, `--c-status-neutral`, `--c-status-neutral-surface`, `--c-surface-scrim`, `--e-window`, `--m-dur-base`, `--m-dur-slow`, `--m-ease-linear`, `--s-cut-lg`, `--z-base`, `--z-drag`, `--z-floating`, `--z-modal`, `--z-panel`, `--z-toast`.
- Icons in the set: 69.
- Strings: component-manager 104 keys, main-window 109 keys, mixer 43 keys, piano-roll-window 74 keys; every key has en, ja and zh text.
- Measured colour pairs: 428 contrast pairs; 8 identity colours, 6 accent pairs and 18 reported neighbour pairs for distinguishability.
- Screenshots: 24 of the 4 pages (3 languages, 2 window sizes) and 52 of 23 other states, 76 in all.
- Page checks of every state in every language at both sizes (`shoot.py --lint --states --every`): 138.
- Text styles a window, measured (CT-12, limit 14): main window 14 (13 in `main-window.no-selection`); detached piano roll 9 (8 in `piano-roll-window.no-selection`); mixer 9; component manager 11 (12 in `component-manager.high-load`).
<!-- counts:end -->

In the product, the same data should feed both the CSS variables and the canvas palette, with a schema check on the theme file. The generator here is a sketch of that pipeline, not the pipeline itself.

## 16. Decisions taken, and open questions

Chosen by the owner from the synthesis the project lead recommended, and built here:

1. The lacquerware concept is the base: jet bezel, tinted trays, jade-grey furniture, corner brackets, the porcelain hero, the larger position readout, mixer strip heads in the identity colours.
2. The keyboard and the look of the touch controls come from "Hisui, refined", which the owner named in particular; at the owner's request the pitch labels stand left of the keys, as there, and there is no wide dark gutter between the keys and the roll.
3. The follow spot comes from "Butai": about 5 L* lighter, a thin jade lamp bar, following the selection, with no blur or gradient.

Decided by the project lead, and built here:

4. The pitch curve is drawn in ink over the hero plate. Audio clips keep a neutral body with the identity colour in band and waveform. The hero is judged by eye; the salience model is a hint.
5. The comfort targets are the fifteen of the diagnosis with the recalibrated values of section 10.2.

The two reviews of the first build, point by point. "Applied" means the design or a check was changed; the section says where.

| Point of the comfort audit | Answer |
| --- | --- |
| The green-cyan share was measured of all pixels, not of the chromatic pixels (blocker) | Applied. The lint measures the share of the chromatic pixels. The design passes that reading in every window because part of the furniture is slate now (sections 3.2, 10.2) |
| The detached roll passed the hot-spot limit only while a note was selected (blocker) | Applied. Two state screenshots with no note selected are rendered and linted; the stage is 0.9 L* lighter, its lanes are lit slate, and the shadow of a sharp key is 5 px. Measured with no selection: section 7 |
| The light keyboard is back as a grating, with small margins | Applied in part. The key ratio is measured on the keys alone; the shadow is longer. The keyboard itself stays as chosen: it is the part of "Hisui, refined" the owner named first, and the recalibrated limits were set for it |
| The jade-tinted spot pushed the stage over the chroma cap and past the pane limits at some scroll positions | Applied. The spot is neutral; its results are checked from the tokens for both row kinds in every roll (section 8) |
| The spot switches a large area in one frame; drag, auto-repeat and Continuous follow were not specified | Applied. Three rules in `motion.spot` (section 9) |
| Meter readings near white | Applied. The reading is one lamp step lighter than its column (L* 64 to 71) |
| Amber control points are vivid marks the lint does not count | Applied. Control points are hollow, a 1 px outline round a dark centre; the lint says why they are not counted |
| Curve ends touch the rim of a note | Not solved by the revision after the two reviews, which gave the halo round caps and reported no contact; both the fix and the report were wrong (the final check, below). Solved now: the coloured stroke stops before the lyric plate (section 3.4) |
| The position readout outranks the hero in the salience model | Declined. The larger soft-mint position readout is part of the chosen base, the rank is a hint by the project lead's decision, and a second ink for its smaller digits would be a fifteenth text style in the main window |
| The dark hue band, if counted of chromatic pixels, is over the limit in the mixer | Applied. It is counted of chromatic pixels and measures 35% at most: the bus strip is a slate desk lighter than L* 20 |
| The lane of the selected track is over the canvas chroma cap | Applied. It is the tray one small step lighter, C*ab 6.1 |

| Point of the art critique | Answer |
| --- | --- |
| The component manager was not finished to the level of the other windows | Applied: lacquer head, displays in jade ink, the lane strip, a quiet notice (sections 12, 13). One part differently: the selected row carries a porcelain tile, not a name plate, because a plate as long as a name broke the hot-spot limit (section 12) |
| Green and grey row stripes across the roll | Applied. Sharp rows are a step of the same jade (dE00 1.5 to 1.6), the difference is reported, and the lint checks it (section 3.2) |
| The main window has less impact than version 1 | Applied in three of the four proposed ways: the jade line under the title bar, glazed and lacquer heads on the track headers, the lit primary plate. Declined: the lit stage for the docked roll. The deep tray is the mark of the chosen base in the main window, and the question stays open (question 2) |
| The primary plate was darker than in "Hisui, refined" | Applied. L* 66 again; the wide button of the component manager got a short label instead (section 6) |
| The ink curve on the hero was a two-pixel grey band on level stretches | Applied. The ink curve is drawn through pixel centres (section 8) |
| Number fields in primary text, not jade ink | Kept; accepted by the project lead (question 4) |
| "Supported lanes" wrapped under its label at 1280 by 800 | Applied. The lane strip fits the value column in one line |
| Empty bordered slots in the mixer | Applied. A free place has no outline |
| Three statements of where the lit phrase ends | Applied. One token, `layout.spotTailBeats`, read by the page script and named in `motion.spot` and in section 8 |
| The quoted lift of the spot did not match the image | Applied. Section 8 gives the value computed from the tokens and the value measured on the screenshots |
| The token name "ink" for the grey body of an audio clip | Applied. `bodyAudio` and `waveAudio` |
| The licence of the plugin SDK was on no page | Applied. The header of the "Script plugins" group names it |
| A few labels read translated | Applied for the four labels named (section 13); the native review is still open (question 23) |

| Point of the final check | Answer |
| --- | --- |
| CT-09 was still missed in the detached roll and in the main window: 16 and 2 px of contact where a curve ended on the lit rim of a note, hidden from the lint by the areas it left out (blocker) | Applied, in the three parts asked for. The drawing: the coloured stroke of a curve stops 2 px before a lyric plate and its halo runs on under the plate, pieces too short to read are not drawn, and handles lie above the plates (section 3.4); the rims keep their chroma. The lint: only the pixels of glyphs and icons and the meters are left out, the count is repeated with glyphs and icons included, and a self-test holds the case (sections 10.4 and 15). The document: section 10.4 and the row on curve ends above said that the round caps had removed the contacts; both are corrected. Measured now: 0 px in the 24 screenshots and the four states |

Decided while building, each open to being reversed:

1. The hero plate is L* 85 at C*ab 20, paler in colour than in the lacquerware concept (C*ab 28), where the higher chroma had been chosen to satisfy the salience model. It keeps the hue of its track.
2. Both heroes keep their plates whichever pane has the keyboard focus. In the lacquerware concept the selected note fell back to a mid-tone body without focus while the clip kept its plate; one rule for both is simpler, and the selection stays visible in the pane one is not typing in.
3. The detached piano roll is the lit stage, about 8 L* lighter than the docked tray, in a slate frame. It is the ground of its own the project lead allowed for that window, and the measured reasons are in section 3.2.
4. Two furniture materials: jade-grey for the work furniture, slate for the side furniture and the output side (section 3.2). The lacquerware concept had jade-grey furniture throughout; with it no window with a roll could keep the green-cyan share of its chromatic pixels at 70%. The jade-grey stays where the owner's choice shows it most: the tool bars, the rulers, the track headers, the track strips and the lists.
5. Sharp rows are a deeper, greyer step of the jade of the natural rows, as in the lacquerware concept. The first build had made them near-neutral to lower the green share counted of all pixels; that made stripes of two colours and is withdrawn.
6. The primary button is the lit jade key cap of "Hisui, refined" at L* 66, and the label of a primary action is short (section 6).
7. The key column is 100 px wide with a 26 px label gutter and a 2 px dark line before the roll; the shadow of a sharp key is 5 px. Measured reasons in section 7.
8. Meter lamps, the progress ladder and the switched-on plates follow "Hisui, refined"; the reading of a meter is one lamp step lighter than its column, not near white; the lamp of an insert slot is a calm jade that still reaches 3:1 on its slot.
9. Number fields are dark windows with primary text, not jade ink: jade ink is kept for readings and read-only states. The integrated loudness of the master, a live value that stood on the strip, has a one-line display of its own.
10. A muted track keeps the colour of its name. The lacquerware concept dimmed it; that was a fifteenth text style in the main window, one over the budget, once the wordmark had two tones. The mute button is a lit amber plate, and the band and the clip of the track still fade.
11. Notes outside the lit phrase keep their colour. "Butai" dimmed them one step; here the spot changes the ground only, so a note has one colour wherever it lies.
12. The follow spot is a neutral light (#E2E5E4 at 5.5%), not a jade-tinted one, so the rows it lights keep their hue and stay under the chroma cap.
13. A track header has a head in the material of its track, as its mixer strip has. The selected track is marked on its control line, not on its head: primary text on a lighter glaze would fall under the APCA floor of 75.
14. A notice is a quiet slate plate with a band and an icon in the status colour and a title in primary text. With an amber title the caution notice was six of the seven most salient elements of the Chinese component manager, against a limit of five.
15. The selected row of a list carries a porcelain tile of fixed size (section 12).
16. The detached roll shows three parameter lanes, and its tool bar is slate like the rest of its frame. A third lane is useful in the larger editor, and the lanes are part of what keeps that window from being one field of jade (section 10.4).
17. The theme row of the component manager reads "Hisui Nuri Dark", the name in `tokens.json`.
18. A pitch curve stops 2 px before a lyric plate and ends there in a dark cap; a piece of a curve under 6 px beside a plate or a handle is not drawn; handles lie above the lyric plates, and a control point never covers a lyric: the lyric moves aside (section 3.4). Two other ways to keep a curve off a rim were not taken: a dark outline round every lyric plate, which would box each lyric inside its note, and a rim under C*ab 30, which would only move the rim below the threshold of the count.

Open. The project lead settles these during implementation and reports each answer to the owner. Where an answer would change what the owner approved, or concerns a point the owner's approval set aside for later (question 25), the owner sees it before it is built.

1. The hero. Is the porcelain plate obvious at a glance, and is its tone right (L* 85, C*ab 20)? It is the judgement the project lead reserved for the eye. The model ranks it second in the detached roll and well down the list in the main window (section 10.4).
2. Tray and stage. The same roll is a deep tray when docked and a lit stage in its own window. Is the difference acceptable? The alternative the critique proposed, a lit stage in both places, gives up the deep tray of the lacquerware concept in the main window.
3. Slate furniture. Are the slate inspector, side bar, stage strip, bus strip and master acceptable beside the jade-grey furniture the owner chose? If jade-grey is wanted everywhere, the green-cyan share has to be counted of all pixels (41 to 66% in the first build) or its limit has to rise: counted of chromatic pixels the first build measured 58 to 83%, over the limit in the main window at 1280 by 800, in the detached roll and in one mixer screenshot. That would be a decision of the project lead on the target, not of this design.
4. Number fields. Primary text, as built and as in "Hisui, refined", or jade ink, as the brief of this version words it? Jade ink needs two more text styles in the main window, or a lighter budget rule. Answered by the project lead: primary text, as built.
5. The follow spot. The phrase rule (a rest of 0.2 beat ends a phrase) is untested on real songs, on several selected notes and on phrases wider than the view. Is the lamp bar wanted on the docked roll as well as on the stage, and should the spot be a setting?
6. Margins. Section 10.4 lists them; all with stand-in fonts and one sample project. The lint has to be run again with the bundled fonts, with a dense and an empty project, and at window sizes other than the two checked.
7. Lanes in the detached roll. With three lanes the window keeps its green-cyan share at 62%. With fewer lanes shown the share rises; by area, two lanes give about 66 to 68%, one lane about 71 to 74% and none about 77 to 81% (estimated from the areas, not rendered). Should the target hold for every lane setting, or for the default layout? If for every setting, the stage itself has to carry less jade when it stands alone, which changes the look of the roll.
8. Muted tracks keep the colour of their name (decision 10). Enough, with the amber plate and the faded band and clip?
9. A warm identity on a vocal track gives a brown clip body, track head and strip head. Should vocal tracks be offered the cool identities first, or should warm bodies get a recipe of their own?
10. Semibold 15 px track names in Japanese and Chinese look heavy in the stand-in faces; check with the bundled faces.
11. The toolkit. The look relies on 1 px rims, inset edges, cut corners and hard-edged overlays; these need a check in the chosen UI toolkit and at 125% and 150% scaling.
12. Controls on the chrome (tool bars, the master strip) differ from their ground by about 1.4 L* and are carried by their hairline. Enough?
13. Mute is amber and solo is soft mint. Mute shares the deep amber of the caution status.
14. Is a light theme or a high-contrast theme wanted? The token structure allows either as a second data file; neither is drawn, and the comfort targets were set for a dark theme.
15. Icon style: the angular filled vector set shown here, or pixel art to match a pixel-art product icon?
16. Font families and the bundle size (section 4.2). The display face of the readouts is chosen and built (Oxanium, two files, 58 KB together); the interface families and the monospace are still a proposal drawn with stand-ins.
17. Status colours still share hues with two identity colours (the info blue with sora, the error colour with akane).
18. Detached windows: does closing one dock the panel back or hide it; which layouts ship by default; is the component manager a dockable panel or always its own window?
19. Title bar on macOS. The mockups follow the Windows convention; the Mac layout (controls on the left, the system menu bar) is not drawn.
20. Smallest supported window and the compact layout; behaviour below 1280 by 800 is not designed. The numbers of the compact layout (section 13) are the project lead's to set during implementation, as conventional defaults, under the rule above: the numbers drawn in the screenshots at 1280 by 800 are part of the approved look; the smallest supported window, and what happens below 1280 by 800, stay open.
21. The wordmark reads "UTAI EDITOR" in two tones between corner brackets. Is that the wanted wordmark?
22. Meter calibration (caution from −6 dBFS, over from 0 dBFS, the fader taper, the loudness range), a true-peak ceiling, and whether a bus can send to a bus: sample values and open behaviour, as in version 2. The project lead sets these as conventional defaults during implementation.
23. Wording. No native speaker has read the Japanese or the Chinese; the four labels changed after the art critique are this designer's choice among the candidates of the critique and are as unverified as the rest.
24. Follow playback: Page by default, Continuous opt-in for the focused pane only. Is that the wanted default?
25. Meter zones. In a lit meter the amber zone stands directly on the green zone (and the red zone would stand on the amber one when a signal goes over): two saturated hues edge to edge, 30 to 32 px in the mixer screenshots. CT-09 is worded for thin lines and for a window at rest, and the lint leaves meters out, as it did for version 2, whose green lamp stayed just under the chroma the count starts at (section 10.4). A dark line of 2 px between the zones would remove the contact and change the look of the meter. Is it wanted? Deferred to implementation: it is decided when the meters are built, and the owner sees it first (see the rule above question 1).
26. A handle on a lyric. Answered: a control point never covers a lyric, and the lyric moves aside (section 3.4, rule five). A state screenshot shows a plate that slid along its note; the plate in the row above or below its note is specified and not drawn.

## 17. The additions after the approval

The owner approved version 3 and then asked for four changes. The project lead decided how each is realised; the details below are this designer's. A first build of them was reviewed twice, and this section describes them as they stand after that revision; section 18 has the reviews point by point. Everything else of the approved version is unchanged, with the one exception named in section 2.

| What was asked for | What was built | Where |
| --- | --- | --- |
| Ghost notes show their lyrics too, and are light and translucent as a whole, with a faint edge at the most: a clear outline would compete with the track being edited | A translucent body in a pale, greyed step of the identity colour of the other track (20% over the row), a 1 px edge at 12% (1.17 to 1.30:1 on the body), the lyric in muted text, which runs past a note that is too short for it and is shortened only before the next lyric (first built as: drawn only when it fits its note; changed by a decision of the project lead, section 19). Below everything of the edited track; never the hero, never lit by the follow spot, no pitch curve, no pointer input. A dense run is bridged into one quiet band in which every note start is marked where the starts are 9 px apart or more | Section 8; `color.track.*.ghost`, `mix.ghostBody`, `mix.ghostBridge`, `mix.ghostBridgeMarked`, `mix.ghostEdge`, `pianoRoll.ghostText`, `layout.references` |
| Whether ghost notes are shown, and of which tracks, can be set. A track without note content, such as an audio track whose notes were not extracted, is not offered | A "References" control in the tool row of the docked and of the detached roll, with a popover: one switch for all (with a keyboard shortcut and a command of the View menu), one check row for each other track with notes, a note line that says when an audio track appears, and the command that extracts the notes | Section 8; eight states of the detached roll and five of the main window (section 13) |
| The column titled "GPU lane" also holds cpu, so it gets a word like "hardware"; the lanes stay as the values | "Hardware" in the column header and in the panel title, "Hardware runtimes" for the category, "Runs on" in the detail pane; in the status bars the name of the device stands where the label stood; each lane has a tooltip that says in plain words what it runs on; no page says "lane" any more | Section 13, wording table |
| Beside the places that show hardware, show how much of it is in use, so that one knows how much is left | For each device load and memory as numbers with flat bars, the part UtaiEditor itself uses and what is free: one display laid out by device in the hardware panel, with the lanes of each device under its usage; a compact form with a twin bar in the status bars of the main window and of the detached roll and in the panel of a low window; a tooltip with the full breakdown. A warning only when memory is nearly full or when other programs take most of a device | Sections 6 and 9; `color.usage`, `scale.usage`, `motion.usage`, `layout.hardware`; five states with high readings (ten screenshots) and one with the tooltip |

Decided while building the additions, each open to being reversed:

1. The ghost body is the `ghost` step (L* 62, C*ab 12) at 20% and the edge the `line` step at 12%. Tried before: the `fill` step at 40% with an edge at 18%, where the edge still read as a thin frame; then the `fill` step at 38%, quiet on the stage and close to a second note colour on the docked tray.
2. The ghost lyric is the muted text colour, not a colour of its own. A colour of its own would be a tenth style in the detached roll and a fifteenth in the main window, one over its budget. On the body it gives 3.43 to 4.11:1 on the stage and 4.21 to 5.15:1 on the tray, inside the 3:1 exception and under an edited lyric.
3. The exception is narrow by construction: one element, one tier in the text boxes, one range for each ground in each check. No floor of another text was lowered.
4. A ghost lyric has no plate, and the pitch curve of the edited track is not cut for it. A plate would lift every ghost lyric to the level of an edited one. A lyric that does not fit its note was not drawn. The project lead reversed that (section 19): it is drawn and runs past its note, and is shortened only before the next lyric; it is still never cut inside a character.
5. A dense run of ghost notes is bridged into a band (section 8). The lint was changed first, so that it measures ghost notes; the bridge is what makes the dense states pass it. The rule is in pixels, like the rule for subdivision lines. The project lead kept the band and decided where the starts are marked in it: wherever they are 9 px apart or more (section 19).
6. The References control is a label with a select that states its value, as "Lyric language" does, not an icon button: the state (off, how many tracks, or none) is on screen at rest.
7. A row of the popover repeats the head of a track header (band, name, tag, voice), so a track looks the same wherever it is listed. The identity colour is the 3 px band, not a square chip: a square of 10 px in the `mid` step would be a vivid point mark for every row.
8. The popover hangs from the right edge of its control and slides clear of the playhead flag when it opens.
9. A track that becomes eligible starts unchecked, and ghost notes take no pointer input: a reference never appears, and never takes an edit, without being asked.
10. No audio track with extracted notes was added to the sample project; a variant of the sample shows that case in state screenshots.
11. Usage bars are grey and flat, and the part of UtaiEditor is the lighter of two greys. The calm amber is the only colour they ever take. The project lead has accepted the calm amber for a high reading, in place of the caution colour of the kit (section 19).
12. Two kinds of high mark, because the two readings mean different things: memory at 90% of its total, cleared below 85%; load when other programs take 50% of a device, cleared below 40%. The load of UtaiEditor itself never warns.
13. While a reading is high its bar is amber, a neutral warning icon stands before the device, and in the panel the number is amber. In a status bar the number stays neutral: an amber number would be a fifteenth text style in the main window.
14. A status bar shows one item a device and no word "Hardware": the device name stands where the label stood, with the lane tag beside the device it runs on. That, a twin bar of 24 px and a tighter memory figure gave the hint of the detached roll its approved wording back.
15. The hardware panel is one display laid out by device, with a compact form for a low window. A lane that can not be used reads "No runtime"; "Runtime not installed", which says it in full, is its tooltip, because it does not fit a row beside the longest lane name in a side bar of 240 px.
16. A row of the component list that needs no hardware reads "Not applicable". "No GPU needed" named one kind of hardware in a column that is no longer about GPUs.
17. What gives way in a status bar that is too narrow (a longer lane name, a third device, a smaller window, a warning icon in the tightest language): first the hint of a detached panel, as a whole and never cut; then the devices other than the one the lane runs on, which stay in the hardware panel. The page script does this; no rendered state needs it.

The three small corrections of the last check:

1. The lamp bar of the follow spot lies on whole pixels in the compact layout at 1280 by 800 (section 9): the dock height is rounded.
2. The Chinese notice of the component manager at 1280 by 800 no longer breaks short after its first clause (section 13): it is reworded and sets as two even lines.
3. The rule that a pitch control point never covers a lyric is written down (section 3.4, `layout.curveRules.lyricClear`), and a state screenshot shows a lyric that moved aside.

Open, settled in the same way as those of section 16:

27. Ghost notes. Is the body light enough and still findable (a lift of 7.5 to 11.4 L* at a chroma of C*ab 8 or less), and is the faint edge wanted at all? Is a ghost lyric at 3.4 to 4.1:1 on the stage readable enough as a reference? The edge is answered in principle by the request of the owner (the table above): a faint edge is acceptable, a clear outline is not.
28. The ghost lyric on the docked tray. It measures 4.21 to 5.15:1, under the 5.26 of an edited lyric but not under 4.2 as on the stage. A dimmer ink needs a fifteenth text style in the main window while references are shown; a lighter body is a louder ghost (section 8). Is the budget of 14 styles to hold in that state, or may it have one more?
29. Runs. A dense, regular reference is drawn as a band with its notes a small step lighter. The other reading of the comfort targets is to call ghost notes content, like edited notes, and to leave them out of CT-01; then every ghost note could be drawn on its own at any density. The band was built because the brief of the additions says that ghost notes add no pattern. Is the band wanted, and is 64 px the right span? Answered by the project lead (section 19): the band stays; every note start in it is marked where the starts are 9 px apart or more, and below that the marks may be left out. Still open: the span of 64 px.
30. The high marks. Memory at 90% and 85%; other programs at 50% and 40% of a device; a warning that needs 3 s to show, stays 5 s and needs 3 s to clear. These are first values, to be tuned on real work.
31. The part of UtaiEditor. It is shown for load and for memory of both devices. A share of GPU load for one process is not available on every system; where it is not, the bar shows one fill and the breakdown shows memory alone. Not drawn.
32. More devices. A computer with two GPUs shows both in the panel; a status bar shows the device of the lane in use and the CPU. Is that the wanted rule?
33. The hardware panel in a low window drops the captions of load and memory, the part of the other programs and what is free into tooltips. Acceptable, or should the side bar scroll and keep the full form? Answered by the project lead: accepted as designed (section 19).
34. The status bars carry no word "Hardware". The brief of the additions asked for the label of the status bars to be retitled; this revision drops the label and lets the device name stand in its place, which is what gave the hint of the detached roll its approved wording back. If the word is wanted in the bars, either that hint is shortened again or the CPU leaves the bar of the detached roll. Answered by the project lead: accepted as designed, the device names stand in the bars (section 19).
35. The commands. Shift+R for "Show references", "Show references" and "Show hardware usage" in the View menu, "Extract notes from audio" in the Track menu: proposals. No shortcut map and no menu tree is designed yet.
36. The words. "References" and 参照トラック, 参考轨道 for the control; "Hardware" and ハードウェア, 硬件 for the column; "Hardware runtimes", "Runs on", "No runtime", "Not applicable" and their translations. None was read by a native speaker (question 23). Four strings were reworded by the project lead (section 13).

## 18. The two reviews of the additions

A first build of the additions was reviewed by a UX and art review and by a comfort check. The comfort check measured with tools of its own and rendered states the build had not: both devices high, a dense reference, the References popover at 1280 by 800. "Applied" means the design or a check was changed; the section says where.

| Point of the UX and art review | Answer |
| --- | --- |
| The high mark of 90% held for load as for memory, so the GPU bar turned amber on every render of the application itself. While a reading was high only the bar changed and the number kept its jade ink, unlike the over readout of the mixer (major) | Applied. Memory keeps 90% and 85%. Load warns only when other programs take half of a device or more; the load of the application itself never does. A warning icon stands before the device name in both status bars and in the panel, the number takes the amber in the panel, and the tooltip names the cause (sections 3.5, 6 and 9; `scale.usage`, CT-15) |
| After the retitle one hardware title stood over two unrelated lists: lanes with install states, where "Not installed" read as missing hardware, and devices. Nothing said which device a lane runs on (major) | Applied. One display laid out by device: name, usage, then the lanes that run on it, each with its state. A lane that can not be used reads "No runtime". The fuller "Runtime not installed" that the review proposed is its tooltip: beside the longest lane name it does not fit a row of the side bar (section 6) |
| In the docked roll the blue ghosts stood out by hue, with a saturation close to that of the edited notes; the permitted range of the ghost lyric reached 5.11:1, practically that of an edited lyric | Applied for the body, and for the lyric in part. The body is a greyed step of the identity colour on every ground: C*ab 8.3 or less and dE00 8.7 or less from its row for all eight identity colours (the review asked for 9 and 8; the darkest row of the tray with the hue furthest from jade measures 8.7). The lyric is held to 3.0 to 4.2:1 on the stage, as asked. On the docked tray it stays inside 3.0 to 5.2:1, at 4.21 to 5.15: a lower ratio there needs a dimmer ink, a fifteenth text style in the main window, or a lighter body, a louder ghost. Put to the project lead (section 17, question 28) |
| The note line of the popover said why audio tracks are missing but not how to extract their notes; the caption "Tracks with notes" was slightly wrong, because the edited track has notes too | Applied. A command row "Extract notes from audio…" stands under the note line and opens the command; the caption reads "Other tracks with notes" (section 8) |
| Cases not specified: a ghost note without a lyric; the value when the switch is on and nothing is checked; the popover with no eligible track; whether a newly eligible track starts checked; overlapping ghost notes of two references; what a click on a ghost note does | Applied. A ghost note without a lyric is its body alone, and the page script draws extracted notes as ghost notes. The value reads "None shown". The list says "No other track has notes yet." A newly eligible track starts unchecked. Overlapping ghost notes do not add up: the track higher in the list covers the other, and one lyric is drawn for one place. A ghost note takes no pointer input (section 8, `layout.references`) |
| Key states of the additions were not rendered: the popover with its switch off, the row of an audio track with extracted notes, the popover at 1280 by 800, high load in the detached roll, a lyric plate moved aside by a control point | Applied. All are states now, with the popover in three languages (section 13). The popover with its switch off keeps the contrast of every text: only the identity bands fade |
| The hardware item of a status bar hardly grouped by device, its gaps were uneven, and at 518 px it took about 40% of the bar at 1280 | Applied. Each device is an item of its own between the hairlines of the bar; 4 px from bar to load and 6 px from load to memory; each number in a field as wide as its own widest value. The word "Hardware" left the bars, as the review suggested, and the item takes about 440 px (section 6; question 34 puts the dropped word to the project lead) |
| The display showed used of total but never what is free; the part of UtaiEditor was a tone difference in a bar of 32 by 3 px; the tooltip had no numbers; "UtaiEditor 38% · 3.4 GB" under the two rows joined two quantities without captions; the darker fill had no key | Applied. The tooltip of a hardware item is a table with what is in use, the part of UtaiEditor, the part of other programs and what is free, for load and for memory; a click on the item opens the panel. In the panel each reading has its own line under it: the part of UtaiEditor and the part of the others, each with the key of its fill, under the load; the part of UtaiEditor and what is free under the memory (section 6) |
| The approved hint of the status bar of the detached roll had been shortened in English and Japanese | Applied. The approved wording is back in both languages; the room came from the hardware item (section 6). The bar keeps 46 px free in Japanese at 1280 by 800, and 13 px with no note selected |
| The category "Runtimes and hardware" promised hardware and listed runtimes; the detail line "Hardware" had lost the meaning "supported"; the lane names under a column called "Hardware" were unexplained; two values of the References control read like commands in Japanese and Chinese | Applied. The category reads "Hardware runtimes", the detail line "Runs on", and each lane has a tooltip in plain words wherever it is shown, without a vendor name. The values read 1 本を表示中 and 已显示 1 条. The native check is still open (section 13) |
| The rules for real hardware were missing: long device names, two GPUs, shared memory, which engine the load reads, whether "UtaiEditor" includes its worker processes | Applied as a specification (section 6, `layout.hardware`). Not drawn: the sample devices carry no model name |
| Turning ghost notes on and off took one click in the approved version and three now | Applied. The switch has a keyboard shortcut, shown in the popover, and is a command of the View menu. Declined: a click on the label "References" that flips the switch. A label with a hidden second action beside a select is hard to discover and easy to hit by mistake; the shortcut is shown where the switch is |

| Point of the comfort check | Answer |
| --- | --- |
| With both devices over the high mark the main window counted six elements near the peak of the salience map, against five; the state had not been rendered, and the state with one device high already stood at five (blocker) | Applied. The fills of a high reading are the calm amber #AE8B54 and its darker step #8C7046, not the caution colour, and the warning icon is neutral. States with every reading high are rendered and linted for the main window and the component manager at both sizes: four elements in each, of five (section 10.4). The lamp amber #C29341 that the check proposed held the status bars but left the bars of the panel at 0.92 of the peak, so the fills went one step calmer |
| A regular run of ghost notes formed a stripe over the limits of CT-02, and of CT-01 in the smaller detached roll; the lint could not see it, because it left out every note, ghost notes included, so the statement that ghost notes add no pattern rested on no evidence (major) | Applied. The lint no longer leaves ghost notes out and measures every run of them against the limits of a large pattern; states with a dense reference are rendered for both rolls at both sizes. The drawing: the rests inside a run are bridged, so a run is one band (section 8). The statement is corrected. Not taken: the lower body value the check proposed, 16% of the `fill` step with a dimmer lyric ink. The dimmer ink is a fifteenth text style in the main window, the muted ink on such a body exceeds its ceiling on the tray at 6.2:1, and, as the check says itself, no visible body passes CT-01 for a run of more than 1% of the window. Of the two ways out the check left to the project lead, the one a designer can take was built, the bridge; the other, calling ghost notes content, is question 29 |
| At 1280 by 800 the References popover covered the playhead flag, the peak of the salience map of the roll, and 56 elements then stood near a lower peak; the build had rendered the popover at 1600 by 1000 only (major) | Applied. The popover slides clear of the flag when it opens (section 8, `layout.references.popover`); the state is rendered at 1280 by 800 in three languages and counts one element, the flag. The sentence that claimed the flag stayed free is corrected (section 10.4) |
| The usage display used up two margins of the component manager: the calm square fell from 7 to 4 tiles at 1280 by 800, and the green-cyan share rose to 68.1 to 68.2% at 1600 by 1000 | Applied. One display instead of two. The calm square is 6 tiles at 1280 by 800. The green-cyan share is 67.9 to 68.0% at 1600 by 1000 and 65.8 to 66.7% at 1280 by 800; the aim of 68% is met by a hair in the larger window |
| Three gaps in the motion rules: a bar could change between grey and amber every second; the numbers had no dead band; nothing could pause or hide the readings | Applied. A warning needs 3 s to show, stays 5 s at the least and needs 3 s to clear; a dead band of 2 points or 0.2 GB; a setting "Show hardware usage"; one update in 5 s under reduced motion. CT-15 checks each part (section 9) |
| A ghost lyric was not clipped to its body, so on a short note it spilled onto the row, where it measures up to 6.8:1 | Applied in another way. A ghost lyric is drawn only when the whole of it fits its note; clipping would cut a glyph, which the type rules do not allow (section 4.3). The page check and the comfort lint both fail on a ghost lyric outside its note (section 8). The project lead has since decided otherwise: a lyric that does not fit runs past its note, and the two checks hold instead that nothing lies across it (section 19) |

## 19. The display face of the readouts, and the decisions of the project lead

What was asked. The transport readout, the row of numbers at the top of the main window, was to become part of the design. Its face was the cause: live readings were set in a programmers' monospace, drawn with a stand-in for another programmers' monospace. This revision gives the live readings a display face that belongs to the design and draws it from the real font files. It also applies the decisions the project lead took on open points of the additions and, after a review and a final check of a first form of this revision, on the points those two raised. Nothing else of the approved design changed. This section describes the revision as it stands; the table further down answers the review and the final check point by point.

| What | What was built | Where |
| --- | --- | --- |
| A face for the live readings | Oxanium 2.000 (SIL Open Font License 1.1), in its Medium and SemiBold, chosen from six families that were inspected, five of them drawn on a candidate sheet. The font files and the licence text lie in `fonts/`; the pages load them with `@font-face` from there, with no network access | Section 4.2; `fonts/`; `font.family.display`; the candidate sheet is kept outside the repository |
| Where it is used | Every live number on a dark display: the four cells of the transport readout; the position readout of a detached panel; the readings of each mixer strip and of the master, with the integrated loudness; and every usage number of the hardware panel, the load and the memory of a device in jade ink and, under them, the part of UtaiEditor, the part of the other programs and what is free in muted ink | Section 6; `font.rules.displayOnlyFor` |
| Units | A unit is always set in the interface face, muted, apart from its number, in every display: BPM, dB, dBFS, dBTP, LUFS, and GB in the hardware panel. The percent sign alone stays attached to its number | Sections 4.2 and 6; `font.rules.displayNeverFor` |
| The decimal point at 13 px | 1 px of air on each side of the point of a 13 px reading. Only the point is spaced, so the figures keep their one width and a right-aligned column stays aligned | Section 4.2; `font.family.display.pointSpace` |
| The infinity sign | The icon of the icon set, everywhere a silent level is shown; the infinity glyph of the face is in no screenshot, and `tools/font_check.py` fails on it | Section 4.2; `font.family.display.infinity` |
| The transport | The cells of the transport readout are fields of fixed width, as wide as the approved cells were. The display is as wide as it was approved and stands where it stood; the tools after it did not move, and they do not move when a number changes | Section 6; `layout.transport` |
| What keeps the monospace | The micro numerals of rulers, scales and key names, because they are printed on the furniture and the squared figures grey out at 11 px; the pinned hash, because it is compared character by character; positions in a field, because they are typed. The usage numbers of a status bar and of a tooltip keep the interface face | Section 4.2 |
| Decision of the project lead on dense references | Where the note starts of a run are 9 px apart or more, every start is marked: the bridge ends one pixel before the note, and the note keeps its left edge. Below 9 px, very dense notes at a low zoom, the marks are left out, because marks that close would form a stripe pattern; zooming in shows them. The run stays inside the limits of a large pattern in every case | Section 8; `layout.references.runStart`, `runStartMinSpacing`, `runStepMinSpacing`, `mix.ghostBridge`, `mix.ghostBridgeMarked`; four state screenshots with sixteenths and thirty-seconds |
| Decision on ghost lyrics that do not fit | A lyric runs past a short note, as the lyrics of the edited track do, and is shortened only before the next lyric; a shortened lyric carries a small, quiet cut mark, so that it is not read as another syllable. When not even one character fits, the lyric is not drawn at that zoom, and zooming in shows it | Section 8; `layout.references.lyricFlow`, `lyricCut`, `lyricLimit`, `lyricEdges`; four state screenshots |
| Decision: accepted as designed | The calm amber of a high hardware reading, in place of the caution colour of the kit; the device names in the status bars where the word "Hardware" stood; the compact hardware panel at 1280 by 800, which moves the part of the other programs and what is free into tooltips and keeps load, used of total and the part of UtaiEditor on screen. No change | Section 6; section 17, decision 11 and questions 33 and 34 |
| Decision: wording | Four strings: the Japanese note on what "UtaiEditor" includes, the Chinese state of a lane without its runtime, the Chinese caption of the References popover, and the Chinese line of that popover for an empty list, which now matches the caption | Section 13 |
| Decision: text styles | The two text styles the display face adds to the component manager are accepted, because every window stays within the limit of 14. No style was removed elsewhere | Section 4.1 |

What changed on screen beside the glyphs. Each point was measured against the screenshots of the revision before, pixel by pixel.

- The transport display of the main window is as wide as it was and stands where it stood: 392 px in English, 385 px in Japanese and Chinese. Outside the display nothing differs; the tool groups after it are the same pixels. In the detached roll the position display is 142 px wide in English and 122 px in Japanese and Chinese, as before, and the three transport buttons before it did not move.
- The figures stand where the figures of the stand-in stood, centred on the height of their line, so no display changed its height and no caption moved.
- In a mixer strip a reading stands on the baseline of its caption and its unit. With the stand-in monospace it stood one pixel above it; the row heights are unchanged.
- In the full form of the hardware panel the bars are 2 px shorter than they were (83 px where they were 85 in English, 92 where they were 94 in Japanese and Chinese): the column of the values, with the unit set apart, is that much wider. The twin bars of the compact form are unchanged.
- A comparison of every pixel with the screenshots of the revision before finds no other difference in the 24 screenshots: what differs lies inside the transport display of the main window, inside the position display of the detached roll, in the readout displays of the mixer with the integrated loudness, and in the hardware panel of the component manager. In the state screenshots that existed before, 44 of them, it finds, beside these, the rows of the dense references (the marks), the Japanese tooltip and the Chinese strings of the References popover. The ghost notes and ghost lyrics of the other reference states are the same pixel for pixel, although the lyrics now lie in a layer of their own. Eight state screenshots are new: the reference whose notes start close together and the reference whose lyrics do not fit, each in both rolls at both window sizes.

Text styles (CT-12), as measured. The main window keeps its 14 styles: the two styles of the transport readout changed their face, and no style was added there. The mixer and the detached roll keep 9. The component manager has 11 where it had 9: the readings of its hardware panel and the parts under them are two styles in the display face beside the names and words in the interface face. It has 12 in the state where one reading is high and another is not (10 before), and 11 where every reading is high (10 before). The limit is 14. The brief asked for a style to be removed elsewhere for each one the face adds; none was removed, and the project lead accepted that while each window stays within the limit.

The review and the final check of the first form of this revision, point by point. "Applied" means the design, a check or this document was changed; the section says where.

| Point | Answer |
| --- | --- |
| Review: the start marks of a run were drawn only where notes start 16 px apart or more, so sixteenths at the usual zoom carried none, and the bridge had been moved closer to the body for every run (major) | Applied, by the decision of the project lead: every start is marked from 9 px; from 9 to under 16 px the rest takes the body tone, so that the marks fit under the limit of a large pattern; the approved bridge tone is back wherever a run carries no marks. Four state screenshots show sixteenths and thirty-seconds in both rolls at both sizes (section 8) |
| Review: at 1280 by 800 the new state screenshots dropped ghost lyrics, and four sixteenths showed two of their four characters, while the document said every lyric shows (major) | Applied. The lyrics of a row are set as running text, so the four characters all show; a lyric is shortened only before the next lyric. What is left is the case the project lead ruled on: when not even one character fits, the lyric is not drawn at that zoom, and zooming in shows it. No sentence of this document or of the tokens claims more (section 8) |
| Review: the part of UtaiEditor, the part of the other programs and what is free stayed in the interface face, on the same dark display as the readings above them (major) | Applied. Every usage number of the hardware panel is in the display face, the secondary ones in muted ink (section 6) |
| Review: the narrow decimal point nearly closed up with the figures at 13 px | Applied. 1 px of air on each side of the point of a 13 px reading (section 4.2) |
| Review: the infinity glyph of the face read like a box at 13 px | Applied. The infinity sign is the icon of the set everywhere (section 4.2) |
| Review: the narrowing of the pixel check for ghost lyrics also hid a side edge that runs through the glyphs | Applied. Only the frame of the note in the top and the bottom rows of the box is left out; a side edge is measured, the drawing takes the side edges away under a lyric, and a self-test shows that both checks see an edge that is left in place (sections 3.8 and 15) |
| Review: a shortened lyric carried no sign that it was cut | Applied. The cut mark (section 8) |
| Review: GB was set inside the reading in the display face, where every other unit stands apart | Applied. Units are always apart, in the interface face, muted (section 6) |
| Review and final check: the component manager gained text styles and none was removed elsewhere | Accepted by the project lead while each window stays within 14. The counts are stated as measured (section 4.1 and above) |
| Review: with cells as wide as their content the transport display had shrunk and the tools after it had moved, and they would move with every change of a number | Applied. Fixed fields at the approved widths (section 6) |
| Review: the record of the downloads did not name the archive members that were copied | Applied in that record, which is kept outside the repository with the downloads: for every archive it lists the members that were copied, with path, size and SHA-256, and where each lies under `fonts/`. The hashes of the bundled files are in section 4.2 and in `tokens.json`, those of the candidates in the list of the candidates (`fonts/candidates/candidates.json`), which is kept outside the repository as well |
| Review: Saira and Chakra Petch had been looked up and were mentioned nowhere | Applied. Section 4.2 says that they were looked up and why they were not compared |
| Review: the Chinese line for an empty list no longer matched the reworded caption | Applied, by the decision of the project lead (section 13) |
| Final check: 44 of the 76 screenshots were not what the sources drew (blocker) | Applied. Every screenshot was rendered again from the sources as they are. `shots/manifest.json` records what each was rendered from, and `tools/check_sources.py` fails on a screenshot that is older than its sources (section 15) |
| Final check: this document described cells as wide as their content, one bridge tone, marks from 16 px, lyrics without a cut mark and hardware lines in the interface face, none of which the folder built; its counts were stale (blocker) | Applied. Sections 4, 6, 8, 10, 12, 13, 15 and 17 and this section describe what `tokens.json`, the kit and the pages build. The table of the states and the counts are written from the lists the tools use, and the source check compares them |
| Final check: `contrast.json` and `comfort.json` did not match `tokens.json` (blocker) | Applied. Both were measured again, and the tables of this document were written from them. The source check now fails when `contrast.json` is not what the tokens give, and when a run of `comfort.json` was measured on other tokens or other screenshots |
| Final check: the folder held the profile and the temporary folder of the browser, with data of the computer they were made on (blocker) | Applied. Both are gone. Every tool that starts the browser removes them when it ends, whatever happens, and the source check fails while either exists (section 15) |
| Final check: the request was repeated nearly word for word in two places | Applied. Sections 4.2 and 19 state the task in this document's own words |
| Final check: `index.html` did not list two states | Applied; the source check compares the list of `index.html` with the one of `tools/shoot.py` |
| Final check: a new render of the candidate sheet differed from the delivered images by a pixel or two | Applied. The sheet and its crops were rendered again with the kit as it is |
| Final check: the font log of the release carries the public address of the author of the face | Kept as it is: it is unchanged text of the release (question 45) |

Checks. Every check of `tools/` was run on this revision, in this order: the generator (377 theme variables, 69 icons, the two font files as the tokens describe them); the contrast pairs (428, none outside its limits); the 24 screenshots and the 52 state screenshots; the page check on all 76 and on every state in three languages at both sizes (138 more), without an issue; the pixel contrast on the 76 screenshots (13,609 text boxes, none under its floor, 460 ghost lyrics at 3.51 to 4.87); the comfort lint on the pages and on the states (fifteen targets, none failed) with its two self-tests; the second contact count (no contact in 70 of the 76 screenshots, 186 px inside the lit meters of the six mixer screenshots); the font check (671 of 13,811 text boxes are set in the display face, each of figures and signs alone); the self-test of the edge checks; the candidate sheet; and the source check, which also holds that nothing is stale and that the folder is clean. Section 15 lists what was adapted in the checks and why.

Open, settled in the same way as those of section 16:

37. The face. Is Oxanium the wanted voice for the readouts, squared and technical, or is it too much of a display for a window of lacquer? The quietest alternative on the sheet is Barlow Semi Condensed; it reads as narrow interface text. Saira and Chakra Petch were not compared (section 4.2). Answered by the owner (2026-12-07): Oxanium.
38. The regular weight of the display face is drawn with the Medium of the family, because its Regular greys out at 13 px on the dark ground. A second way is the SemiBold for every reading, with one file less; the readings of a mixer strip would then weigh as much as the transport.
39. Two faces for figures stay side by side. The tempo stands in the display face in the transport and in the monospace on the ruler under it; a position stands in the display face in the transport and in the monospace in a field of the inspector. This revision changed the live readings only. Should positions in fields follow, or the marks of the ruler at a size where the display face holds?
40. The fields of the transport. At the approved widths they hold bars up to 999 with a beat of one digit, a time up to 999:59.999, a tempo up to 999.99 and a meter of one digit over one digit (`layout.transport.room`). A value that outgrows its field widens the cell by whole figures. How wide the fields are for longer songs and for meters with two digits is a decision for the product.
41. The lyrics of a fast passage as running text. So that every character of a fast passage shows, a ghost lyric may start up to half the length of its note late (`lyricMaxDrift`). The half is this designer's value. Is a lyric that starts late acceptable, or should every lyric start exactly at its note, with more lyrics left out at a low zoom?
42. The part of a ghost lyric that stands on the row past its note reads at 4.5 to 7.0:1, on dark rows more than the 5.26:1 of an edited lyric by ratio, though less by the APCA measure. This follows from the decision that such a lyric runs past its note; it is stated here so that it can be judged on the state screenshots.
43. The thresholds of a run. The 9 px from which the starts are marked are the decision of the project lead. The 16 px from which the end of a note shows as a step as well, and the bridge at 17.5% for such a run, are this designer's values, set so that each case stays under the limit of a large pattern.
44. The candidate sheet still shows the infinity glyph of each face in its plain rows, the chosen face included: it is the evidence for the rule. Its row "as built" shows the icon. The sheet is no screenshot of the product; should it lose the glyph as well?
45. The font log. `fonts/Oxanium-FONTLOG.txt` is unchanged text of the release and carries the public address of the author of the face. The licence asks for the licence text to travel with the font files, not for the font log. Should the font log be bundled? How the privacy scan of the repository treats a contact address inside an unmodified third-party licence or notice file, such as this font log, is an open question of ADR-0018.
46. The bundle. The licence text has to travel with the two font files, and the place where the application lists its licences should name the face. The licence was read by this designer, not by a lawyer.

Not verified: the display face in the toolkit of the product, on macOS, and at a UI scale other than 100%; the mockups draw it in a browser on Windows with grayscale antialiasing. A ghost lyric of which not one character fits is specified and was not rendered: no sample has one. Whether the figures are comfortable over a long session is for use to tell.

Open, from the architecture records: what the ADRs require the interface to show and the mockups do not draw. These are recorded as questions, not as a design, and are settled in the same way as those of section 16:

47. Playback and process states. How and where are these shown: Hold, with its reason and the render progress at the playhead and its reason in the transport, and the prominent warning after 3 s of Hold (ADR-0008, item 13); a failed phrase, marked failed with its reason, for example on the render line of its clip, and the failure count (ADR-0008, item 14); a hold after a device event, a headset that switched to hands-free included, with its reason and its actions (Retry, "Use system default"), and the reason for silence from outside the engine (session mute, volume 0, ducking, a per-application device redirect) (ADR-0020, items 11 to 18); audio restarting, with its error code (ADR-0013, item 25); and core restarting while it replays the command journal (ADR-0002, item 8)? The transport readout has four fixed cells and no place for a reason yet (section 6), the render line of a clip has no failed state (section 12), and the sentence of section 9 on what changes during playback without input names none of these states.
48. Windows outside the kit. The guardian has no web view (ADR-0002), so its minimal native report window after a UI death, which offers Stop while playback and a running export go on (ADR-0002, item 3), can not use the kit of this design. Who shows the coded error with which the shell refuses to start when its pin check fails (ADR-0015, item 8), and in what form, is open as well; whether such a refused start is final, so that the guardian does not start the UI again, is an open question of ADR-0002. How do these look? Where the wording of the guardian's report window in three languages comes from is an open question of ADR-0013; the texts of the error codes live in the shared message catalogue (ADR-0013, item 14; ADR-0016, item 15).
49. More lanes in the lane strip. ADR-0010 defines more lanes than the four of the mockups: amd-rocm, intel and webgpu on Windows, and coreml/mps on a Mac. How many cells fit the value column of the component list at 1280 by 800 when more lanes are offered, and after how many cells the strip wraps in a narrow column, is not checked; the tooltip wording of these lanes is not written (section 13). If the strip, once drawn with more lanes, looks clearly different from the approved one, the owner sees it before it is built. Under ADR-0010 the webgpu lane is evaluated before it is used; what that evaluation needs, and which Windows ML EPs are integrated first, are open questions of ADR-0010.


## Appendix A. Measured contrast

Generated by `tools/contrast.py --write-doc`. A background written as "A over B" is colour A composited on colour B; "A@mix.name" is colour A at the opacity of that token. "Needs" is 4.5 for text and readouts, 3.0 for non-text marks, a window for waveforms, and "exempt" for disabled text, decorative lines and the reported rows. "APCA Lc" is the lightness contrast of the pair; negative values are light on dark.

<!-- contrast:begin -->

**Text**

| Foreground | Background | Use | Ratio | Needs | APCA Lc |
| --- | --- | --- | ---: | ---: | ---: |
| `text.primary` #DCE1DF | `pane.well` #111212 | Body text on wells, fields and displays, the title bar, status bar and tab strip (the bezel) | 14.19 | 4.5 | -87.2 |
| `text.primary` #DCE1DF | `pane.rest` #1D1E1E | Body text on the empty mixer area | 12.64 | 4.5 | -86.0 |
| `text.primary` #DCE1DF | `pane.trackView` #1F2B31 | Body text on the track view and the component detail pane | 10.96 | 4.5 | -84.1 |
| `text.primary` #DCE1DF | `pane.lanes` #21252C | Body text on parameter lanes and the phoneme row | 11.63 | 4.5 | -84.9 |
| `text.primary` #DCE1DF | `pane.stage.lanes` #2A2D32 | Body text on the lanes and the phoneme row of the stage, and notices | 10.45 | 4.5 | -83.4 |
| `text.primary` #DCE1DF | `pane.trackHeaders` #2C3331 | Body text on desk panes (track headers, component list, mixer track strips) | 9.77 | 4.5 | -82.3 |
| `text.primary` #DCE1DF | `pane.inspector` #303439 | Body text on slate desk panes (inspector, side bar of the component manager, bus strips, stage strip) | 9.47 | 4.5 | -81.8 |
| `text.primary` #DCE1DF | `pane.toolBar` #343B38 | Body text on chrome (tool bars, rulers, panel headers) | 8.68 | 4.5 | -80.1 |
| `text.primary` #DCE1DF | `pane.masterStrip` #363A3F | Body text on slate chrome (section headers of slate panes, the master strip, the ruler and lane heads of the stage) | 8.66 | 4.5 | -80.0 |
| `text.primary` #DCE1DF | `surface.overlay` #1D2321 | Body text on menus and popovers | 12.08 | 4.5 | -85.4 |
| `text.primary` #DCE1DF | `surface.control` #373E3C | Body text on controls and hovered menu rows | 8.28 | 4.5 | -79.1 |
| `text.primary` #DCE1DF | `surface.controlSlate` #393D42 | Body text on controls on slate furniture | 8.27 | 4.5 | -79.1 |
| `text.primary` #DCE1DF | `surface.hover` #3C4441 | Body text on hovered rows and buttons | 7.58 | 4.5 | -77.3 |
| `text.primary` #DCE1DF | `surface.pressed` #414846 | Body text on pressed buttons | 7.09 | 4.5 | -75.9 |
| `text.primary` #DCE1DF | `surface.selected` #1B3F33 | Body text on selected rows | 8.80 | 4.5 | -80.2 |
| `text.secondary` #BDC2C0 | `pane.well` #111212 | Secondary text on wells, fields and displays, the title bar, status bar and tab strip (the bezel) | 10.40 | 4.5 | -68.5 |
| `text.secondary` #BDC2C0 | `pane.rest` #1D1E1E | Secondary text on the empty mixer area | 9.26 | 4.5 | -67.3 |
| `text.secondary` #BDC2C0 | `pane.trackView` #1F2B31 | Secondary text on the track view and the component detail pane | 8.04 | 4.5 | -65.4 |
| `text.secondary` #BDC2C0 | `pane.lanes` #21252C | Secondary text on parameter lanes and the phoneme row | 8.52 | 4.5 | -66.2 |
| `text.secondary` #BDC2C0 | `pane.stage.lanes` #2A2D32 | Secondary text on the lanes and the phoneme row of the stage, and notices | 7.66 | 4.5 | -64.7 |
| `text.secondary` #BDC2C0 | `pane.trackHeaders` #2C3331 | Secondary text on desk panes (track headers, component list, mixer track strips) | 7.16 | 4.5 | -63.6 |
| `text.secondary` #BDC2C0 | `pane.inspector` #303439 | Secondary text on slate desk panes (inspector, side bar of the component manager, bus strips, stage strip) | 6.95 | 4.5 | -63.1 |
| `text.secondary` #BDC2C0 | `pane.toolBar` #343B38 | Secondary text on chrome (tool bars, rulers, panel headers) | 6.37 | 4.5 | -61.4 |
| `text.secondary` #BDC2C0 | `pane.masterStrip` #363A3F | Secondary text on slate chrome (section headers of slate panes, the master strip, the ruler and lane heads of the stage) | 6.35 | 4.5 | -61.3 |
| `text.secondary` #BDC2C0 | `surface.overlay` #1D2321 | Secondary text on menus and popovers | 8.86 | 4.5 | -66.7 |
| `text.secondary` #BDC2C0 | `surface.control` #373E3C | Secondary text on controls and hovered menu rows | 6.07 | 4.5 | -60.4 |
| `text.secondary` #BDC2C0 | `surface.controlSlate` #393D42 | Secondary text on controls on slate furniture | 6.06 | 4.5 | -60.4 |
| `text.secondary` #BDC2C0 | `surface.hover` #3C4441 | Secondary text on hovered rows and buttons | 5.56 | 4.5 | -58.6 |
| `text.secondary` #BDC2C0 | `surface.pressed` #414846 | Secondary text on pressed buttons | 5.20 | 4.5 | -57.2 |
| `text.secondary` #BDC2C0 | `surface.selected` #1B3F33 | Secondary text on selected rows | 6.45 | 4.5 | -61.5 |
| `text.muted` #A5AAA8 | `pane.well` #111212 | Captions and units on wells, fields and displays, the title bar, status bar and tab strip (the bezel) | 7.97 | 4.5 | -55.0 |
| `text.muted` #A5AAA8 | `pane.rest` #1D1E1E | Captions and units on the empty mixer area | 7.09 | 4.5 | -53.8 |
| `text.muted` #A5AAA8 | `pane.trackView` #1F2B31 | Captions and units on the track view and the component detail pane | 6.16 | 4.5 | -51.9 |
| `text.muted` #A5AAA8 | `pane.lanes` #21252C | Captions and units on parameter lanes and the phoneme row | 6.53 | 4.5 | -52.7 |
| `text.muted` #A5AAA8 | `pane.stage.lanes` #2A2D32 | Captions and units on the lanes and the phoneme row of the stage, and notices | 5.87 | 4.5 | -51.2 |
| `text.muted` #A5AAA8 | `pane.trackHeaders` #2C3331 | Captions and units on desk panes (track headers, component list, mixer track strips) | 5.49 | 4.5 | -50.1 |
| `text.muted` #A5AAA8 | `pane.inspector` #303439 | Captions and units on slate desk panes (inspector, side bar of the component manager, bus strips, stage strip) | 5.32 | 4.5 | -49.6 |
| `text.muted` #A5AAA8 | `pane.toolBar` #343B38 | Captions and units on chrome (tool bars, rulers, panel headers) | 4.88 | 4.5 | -47.9 |
| `text.muted` #A5AAA8 | `pane.masterStrip` #363A3F | Captions and units on slate chrome (section headers of slate panes, the master strip, the ruler and lane heads of the stage) | 4.86 | 4.5 | -47.8 |
| `text.muted` #A5AAA8 | `surface.overlay` #1D2321 | Captions and units on menus and popovers | 6.78 | 4.5 | -53.2 |
| `text.muted` #A5AAA8 | `surface.control` #373E3C | Captions and units on controls and hovered menu rows | 4.65 | 4.5 | -46.9 |
| `text.muted` #A5AAA8 | `surface.controlSlate` #393D42 | Captions and units on controls on slate furniture | 4.64 | 4.5 | -46.9 |
| `text.disabled` #6A706E | `pane.trackHeaders` #2C3331 | Disabled text on desk panes (exempt) | 2.56 | exempt | -21.3 |
| `text.disabled` #6A706E | `surface.control` #373E3C | Disabled control labels (exempt) | 2.17 | exempt | -18.1 |
| `text.muted` #A5AAA8 | `surface.selected` #1B3F33 | Second lines and captions on a selected row | 4.94 | 4.5 | -48.0 |
| `control.primaryLabel` #15201B | `control.primaryPlate` #46B38C | Ink label on the primary button and on the Play button while playing | 6.45 | 4.5 | 51.2 |
| `control.primaryLabel` #15201B | `control.primaryPressed` #3FA882 | Ink label on the pressed primary button | 5.69 | 4.5 | 46.0 |
| `control.onGlyph` #DCE1DF | `control.onPlate` #1B3F33 | Glyph on a switched-on button; check mark | 8.80 | 4.5 | -80.2 |
| `display.value` #7BE2B8 | `display.ground` #111212 | Position readout, the one large display number (26 px semibold) | 11.99 | 4.5 | -76.8 |
| `display.ink` #94D1B8 | `display.ground` #111212 | Live numbers in jade ink: transport readouts, mixer readouts | 10.79 | 4.5 | -70.6 |
| `status.error` #FF6B57 | `display.ground` #111212 | Over readout in the readout display of a strip | 6.70 | 4.5 | -48.2 |
| `brand.wordAccent` #94D1B8 | `pane.titleBar` #111212 | Second word of the wordmark | 10.79 | 4.5 | -70.6 |

**Marks**

| Foreground | Background | Use | Ratio | Needs | APCA Lc |
| --- | --- | --- | ---: | ---: | ---: |
| `accent.signalSoft` #7BE2B8 | `pane.trackHeaders` #2C3331 | Soft-signal marks on desk panes: selected-row bar, tag brackets | 8.25 | 3.0 | -71.9 |
| `control.primaryPlate` #46B38C | `pane.toolBar` #343B38 | The primary button against a tool bar | 4.42 | 3.0 | -43.8 |
| `control.primaryPlate` #46B38C | `pane.componentDetail` #1F2B31 | The primary button in the component detail pane | 5.58 | 3.0 | -47.8 |
| `control.primaryEdge` #94D1B8 | `control.primaryPlate` #46B38C | Light top edge of the primary button on its plate (a rim of light, decorative; exempt) | 1.49 | exempt | -18.9 |
| `status.warning` #FFB347 | `status.warningSurface` #40311A | Glyph and edge of a mute button that is on | 7.05 | 3.0 | -64.0 |
| `status.ok` #7BE2B8 | `status.okSurface` #173A30 | Glyph and edge of a solo button that is on | 7.96 | 3.0 | -71.1 |
| `selection.edge` #A2C3B5 | `pane.trackView` #1F2B31 | Pearl hairline of the selected clip on the track view | 7.60 | 3.0 | -62.4 |
| `selection.focusEdge` #52FFC0 | `pane.lit.trackView` #212D33 | Keyboard focus edge of the selected clip in the focused track view | 11.04 | 3.0 | -86.4 |
| `selection.focusEdge` #52FFC0 | `accent.lineEdge` #0F1211 | Keyboard focus edge against the dark line outside it | 14.73 | 3.0 | -90.0 |
| `selection.focusMark` #7BE2B8 | `pane.panelHeader` #343B38 | Focus mark on the header or active tab of the focused pane | 7.33 | 3.0 | -69.7 |
| `selection.idleMark` #808B87 | `pane.panelHeader` #343B38 | Line on the active tab of a pane without focus | 3.26 | 3.0 | -31.1 |
| `control.onEdge` #3FA882 | `pane.toolBar` #343B38 | Edge of a switched-on button on chrome | 3.90 | 3.0 | -38.5 |
| `control.onEdge` #3FA882 | `pane.trackHeaders` #2C3331 | Edge of a switched-on check box or switch on desk panes | 4.39 | 3.0 | -40.7 |
| `border.focus` #52FFC0 | `pane.well` #111212 | Keyboard focus edge of a field | 14.68 | 3.0 | -89.9 |
| `border.focus` #52FFC0 | `pane.trackHeaders` #2C3331 | Keyboard focus edge on desk panes | 10.11 | 3.0 | -85.0 |
| `accent.now` #FF7EA8 | `pane.lit.trackView` #212D33 | Playhead on the track view | 5.92 | 3.0 | -51.4 |
| `accent.now` #FF7EA8 | `pane.ruler` #343B38 | Playhead flag on a ruler | 4.81 | 3.0 | -47.8 |
| `accent.now` #FF7EA8 | `accent.lineEdge` #0F1211 | Playhead against its dark edge | 7.89 | 3.0 | -55.0 |
| `accent.range` #A794FF | `pane.ruler` #343B38 | Loop range bar on the ruler | 4.55 | 3.0 | -44.9 |
| `accent.range` #A794FF | `pane.lit.trackView` #212D33 | Loop range edges on the track view | 5.59 | 3.0 | -48.5 |
| `accent.range` #A794FF | `accent.lineEdge` #0F1211 | Loop range edge against its dark edge | 7.47 | 3.0 | -52.1 |
| `brand.bracket` #A2C3B5 | `pane.titleBar` #111212 | Corner brackets of the wordmark | 9.84 | 3.0 | -65.5 |
| `inlay.frame` #287057 | `pane.rest` #1D1E1E | Jade frame of the master strip beside the empty area (decorative: the head plate names the master; exempt) | 2.82 | exempt | -20.6 |
| `inlay.frame` #287057 | `pane.titleBar` #111212 | Jade line along the foot of a title bar | 3.17 | 3.0 | -21.9 |
| `accent.structureHigh` #3FA882 | `pane.well` #111212 | Jade band on the lacquer head of the detail pane | 6.38 | 3.0 | -45.6 |
| `selection.plate` #AFDFCB | `surface.selected` #1B3F33 | Porcelain tile on the selected row of a list | 7.89 | 3.0 | -73.3 |
| `selection.plateInk` #15201B | `selection.plate` #AFDFCB | Icon in ink on the porcelain tile | 11.35 | 3.0 | 78.9 |

**Status**

| Foreground | Background | Use | Ratio | Needs | APCA Lc |
| --- | --- | --- | ---: | ---: | ---: |
| `text.secondary` #BDC2C0 | `status.okSurface` #173A30 | Chip text: installed, ready | 6.91 | 4.5 | -62.8 |
| `text.secondary` #BDC2C0 | `status.infoSurface` #19384D | Chip text: update available | 6.79 | 4.5 | -62.5 |
| `text.secondary` #BDC2C0 | `status.warningSurface` #40311A | Chip text: not bundled, caution | 6.96 | 4.5 | -63.1 |
| `text.secondary` #BDC2C0 | `status.errorSurface` #47231F | Chip text: error | 7.62 | 4.5 | -64.4 |
| `text.muted` #A5AAA8 | `status.okSurface` #173A30 | Chip text in a component row: installed, built in | 5.29 | 4.5 | -49.3 |
| `text.muted` #A5AAA8 | `status.infoSurface` #19384D | Chip text in a component row: update available | 5.20 | 4.5 | -49.0 |
| `text.muted` #A5AAA8 | `status.warningSurface` #40311A | Chip text in a component row: not bundled | 5.33 | 4.5 | -49.6 |
| `status.info` #6CC4FF | `pane.notice` #2A2D32 | Icon and band of a notice: information | 7.22 | 3.0 | -61.8 |
| `status.warning` #FFB347 | `pane.notice` #2A2D32 | Icon and band of a notice: caution | 7.76 | 3.0 | -65.7 |
| `status.error` #FF6B57 | `pane.notice` #2A2D32 | Icon and band of a notice: error | 4.93 | 3.0 | -44.3 |
| `text.secondary` #BDC2C0 | `status.neutralSurface` #373E3C | Chip text: not installed | 6.07 | 4.5 | -60.4 |
| `status.ok` #7BE2B8 | `status.okSurface` #173A30 | Chip edge: installed, ready | 7.96 | 3.0 | -71.1 |
| `status.info` #6CC4FF | `status.infoSurface` #19384D | Chip edge: update available | 6.40 | 3.0 | -59.6 |
| `status.warning` #FFB347 | `status.warningSurface` #40311A | Chip edge: caution | 7.05 | 3.0 | -64.0 |
| `status.error` #FF6B57 | `status.errorSurface` #47231F | Chip edge: error | 4.90 | 3.0 | -44.0 |
| `border.strong` #808B87 | `status.neutralSurface` #373E3C | Chip edge: not installed (carries no status, exempt) | 3.11 | exempt | -30.2 |
| `status.warning` #FFB347 | `pane.componentDetail` #1F2B31 | Caution mark in the component detail pane | 8.14 | 3.0 | -66.3 |
| `status.warning` #FFB347 | `pane.statusBar` #111212 | Caution mark on the status bar | 10.54 | 3.0 | -69.5 |

**Text**

| Foreground | Background | Use | Ratio | Needs | APCA Lc |
| --- | --- | --- | ---: | ---: | ---: |
| `usage.highInk` #AE8B54 | `display.ground` #111212 | Number of a reading that is high, in the hardware display | 5.92 | 4.5 | -42.4 |
| `text.primary` #DCE1DF | `surface.pressed` #414846 | Head line and key numbers of a tooltip | 7.09 | 4.5 | -75.9 |
| `text.secondary` #BDC2C0 | `surface.pressed` #414846 | Running text of a tooltip | 5.20 | 4.5 | -57.2 |

**Status**

| Foreground | Background | Use | Ratio | Needs | APCA Lc |
| --- | --- | --- | ---: | ---: | ---: |
| `status.info` #6CC4FF | `surface.control` #373E3C | Update mark on a stage slot | 5.73 | 3.0 | -57.5 |

**Piano roll**

| Foreground | Background | Use | Ratio | Needs | APCA Lc |
| --- | --- | --- | ---: | ---: | ---: |
| `pianoRoll.keyLabel` #BDC2C0 | `pianoRoll.keyGutter` #2C3331 | Octave label in the gutter left of the keys | 7.16 | 4.5 | -63.6 |
| `pianoRoll.keyTick` #A2C3B5 | `pianoRoll.keyGutter` #2C3331 | Octave tick beside the C label | 6.78 | 3.0 | -60.6 |
| `pianoRoll.keyNatural` #8E9996 | `pianoRoll.keyGutter` #2C3331 | Natural keys against the label gutter | 4.40 | 3.0 | -40.4 |
| `pianoRoll.keyLabel` #BDC2C0 | `pane.stage.keyGutter` #303439 | Octave label in the gutter of the stage | 6.95 | 4.5 | -63.1 |
| `pianoRoll.keyTick` #A2C3B5 | `pane.stage.keyGutter` #303439 | Octave tick in the gutter of the stage | 6.57 | 3.0 | -60.1 |
| `pianoRoll.keyNatural` #8E9996 | `pane.stage.keyGutter` #303439 | Natural keys against the gutter of the stage | 4.26 | 3.0 | -39.9 |
| `pianoRoll.keyNatural` #8E9996 | `pianoRoll.keySharp` #202523 | Natural key against sharp key (displayed Michelson held to 0.90 by the comfort lint, CT-04; no ratio required here) | 5.29 | exempt | -43.2 |
| `pianoRoll.keyNatural` #8E9996 | `pianoRoll.keyShade` #6D7875 | Natural key against its shaded front face and the shadow of a sharp key (one ivory step, decorative; exempt) | 1.56 | exempt | -15.3 |
| `pianoRoll.phonemeText` #BDC2C0 | `pane.lanes` #21252C | Phoneme hints | 8.52 | 4.5 | -66.2 |
| `pianoRoll.phonemeText` #BDC2C0 | `pane.stage.lanes` #2A2D32 | Phoneme hints on the stage | 7.66 | 4.5 | -64.7 |
| `pianoRoll.ghostText` #A5AAA8 | `pane.spot over color.pane.stage.rollNatural` #34413B | Lyric of a ghost note where it runs past a short note, on the row: the stage under the follow spot (its lightest row) | 4.54 | 4.5 | -46.4 |
| `pianoRoll.ghostText` #A5AAA8 | `pane.stage.rollSharp` #28332E | Lyric of a ghost note where it runs past a short note, on the row: a sharp row of the stage (its darkest row) | 5.56 | 4.5 | -50.3 |
| `pianoRoll.ghostText` #A5AAA8 | `pane.spot over color.pane.lit.rollNatural` #26302C | Lyric of a ghost note where it runs past a short note, on the row: the docked tray under the follow spot (its lightest row) | 5.78 | 4.5 | -51.0 |
| `pianoRoll.ghostText` #A5AAA8 | `pane.rollSharp` #19201D | Lyric of a ghost note where it runs past a short note, on the row: a sharp row of the resting tray (its darkest row) | 7.04 | 4.5 | -53.7 |
| `pianoRoll.pitchAuto` #52FFC0 | `pane.lit.rollNatural` #1B2521 | Pitch curve on the docked tray | 12.32 | 3.0 | -87.9 |
| `pianoRoll.pitchAuto` #52FFC0 | `pane.spot over color.pane.stage.rollNatural` #34413B | Pitch curve on the lit stage, under the follow spot | 8.36 | 3.0 | -81.3 |
| `pianoRoll.pitchManual` #FFD27A | `pane.lit.rollNatural` #1B2521 | Hand-drawn pitch on the docked tray | 11.06 | 3.0 | -80.6 |
| `pianoRoll.pitchManual` #FFD27A | `pane.spot over color.pane.stage.rollNatural` #34413B | Hand-drawn pitch on the lit stage, under the follow spot | 7.51 | 3.0 | -74.0 |
| `pianoRoll.playhead` #FF7EA8 | `pane.lit.rollNatural` #1B2521 | Playhead on the docked tray | 6.60 | 3.0 | -53.0 |
| `pianoRoll.playhead` #FF7EA8 | `pane.spot over color.pane.stage.rollNatural` #34413B | Playhead on the lit stage, under the follow spot | 4.48 | 3.0 | -46.3 |
| `pianoRoll.partBound` #8070D5 | `pane.lit.rollNatural` #1B2521 | Part boundary on the docked tray | 3.90 | 3.0 | -31.6 |
| `pianoRoll.partBound` #8070D5 | `accent.lineEdge` #0F1211 | Part boundary against its dark edge | 4.66 | 3.0 | -33.6 |
| `pianoRoll.spotLamp` #3FA882 | `pane.ruler` #343B38 | Lamp bar of the follow spot on the ruler | 3.90 | 3.0 | -38.5 |
| `pianoRoll.spotLamp` #3FA882 | `pane.stage.ruler` #363A3F | Lamp bar of the follow spot on the ruler of the stage | 3.89 | 3.0 | -38.4 |
| `accent.now` #FF7EA8 | `pane.stage.ruler` #363A3F | Playhead flag on the ruler of the stage | 4.80 | 3.0 | -47.8 |
| `pane.spot over color.pane.lit.rollNatural` #26302C | `pane.lit.rollNatural` #1B2521 | Follow spot against the rows beside it, docked tray (a lift of about 5 L*, held low on purpose; exempt) | 1.16 | exempt | 0.0 |
| `pane.spot over color.pane.stage.rollNatural` #34413B | `pane.stage.rollNatural` #2A3731 | Follow spot against the rows beside it, lit stage (held low on purpose; exempt) | 1.16 | exempt | 0.0 |
| `pane.rollNatural` #1A231F | `pane.rollSharp` #19201D | Natural rows against sharp rows, docked tray at rest (decorative, exempt) | 1.03 | exempt | 0.0 |
| `pane.lit.rollNatural` #1B2521 | `pane.lit.rollSharp` #1A221F | Natural rows against sharp rows, docked tray with focus (decorative, exempt) | 1.03 | exempt | 0.0 |
| `pane.stage.rollNatural` #2A3731 | `pane.stage.rollSharp` #28332E | Natural rows against sharp rows, lit stage (decorative, exempt) | 1.05 | exempt | 0.0 |
| `pianoRoll.gridBar` #DCE1DF15 | `pane.lit.rollNatural` #1B2521 | Bar line on a natural row (decorative, exempt) | 1.23 | exempt | 0.0 |
| `pianoRoll.gridBeat` #DCE1DF08 | `pane.lit.rollNatural` #1B2521 | Beat line on a natural row (decorative, exempt) | 1.08 | exempt | 0.0 |

**Track view**

| Foreground | Background | Use | Ratio | Needs | APCA Lc |
| --- | --- | --- | ---: | ---: | ---: |
| `track.hisui.line` #94D1B8 | `surface.selected` #1B3F33 | Tag brackets on the selected track header | 6.69 | 3.0 | -63.6 |
| `clip.text` #DCE1DF | `track.hisui.bodyAudio` #343B38 | Name on an audio clip (one body for every identity) | 8.68 | 4.5 | -80.1 |
| `text.secondary` #BDC2C0 | `track.wakaba.bodyAudio@mix.mutedClip over color.pane.trackView` #2A3334 | Clip name on a muted track | 7.18 | 4.5 | -63.6 |
| `track.hisui.bodyAudio` #343B38 | `pane.trackView` #1F2B31 | Body of an audio clip against the track view (a quiet step on purpose: the band and the waveform carry it; exempt) | 1.26 | exempt | 0.0 |
| `trackView.laneSelected over color.pane.trackView` #263137 | `pane.trackView` #1F2B31 | Lane of the selected track against the tray (one small step; exempt) | 1.09 | exempt | 0.0 |
| `trackView.gridBar` #DCE1DF0D | `pane.trackView` #1F2B31 | Every fourth bar line (decorative, exempt) | 1.14 | exempt | 0.0 |

**Lanes and meters**

| Foreground | Background | Use | Ratio | Needs | APCA Lc |
| --- | --- | --- | ---: | ---: | ---: |
| `lane.loudness` #6FD0DC | `pane.lanes` #21252C | Loudness lane curve | 8.59 | 3.0 | -66.8 |
| `lane.formant` #DE9CE6 | `pane.lanes` #21252C | Formant lane curve | 7.33 | 3.0 | -58.4 |
| `lane.tension` #EB8F4D | `pane.lanes` #21252C | Tension lane curve | 6.27 | 3.0 | -51.2 |
| `lane.breath` #BCE472 | `pane.lanes` #21252C | Breath lane curve | 10.60 | 3.0 | -79.1 |
| `lane.loudness` #6FD0DC | `pane.stage.lanes` #2A2D32 | Loudness lane curve on the stage | 7.72 | 3.0 | -65.3 |
| `lane.formant` #DE9CE6 | `pane.stage.lanes` #2A2D32 | Formant lane curve on the stage | 6.58 | 3.0 | -56.9 |
| `lane.tension` #EB8F4D | `pane.stage.lanes` #2A2D32 | Tension lane curve on the stage | 5.64 | 3.0 | -49.7 |
| `meter.low` #44AA85 | `meter.well` #111212 | Lit meter column below the caution threshold | 6.55 | 3.0 | -46.7 |
| `meter.mid` #C29341 | `meter.well` #111212 | Lit meter column from the caution threshold | 6.74 | 3.0 | -47.8 |
| `meter.high` #DB5F4F | `meter.well` #111212 | Lit meter column from the over threshold | 5.15 | 3.0 | -37.8 |
| `meter.loudness` #3C9FD0 | `meter.well` #111212 | Loudness bar | 6.31 | 3.0 | -45.2 |
| `meter.lowTip` #56BD98 | `meter.well` #111212 | The reading: top segment of a meter below the caution threshold | 8.16 | 3.0 | -56.4 |
| `meter.midTip` #D5A74D | `meter.well` #111212 | The reading from the caution threshold | 8.46 | 3.0 | -58.0 |
| `meter.highTip` #ED7A68 | `meter.well` #111212 | The reading from the over threshold | 6.78 | 3.0 | -48.3 |
| `meter.loudnessTip` #4CB3E3 | `meter.well` #111212 | The reading of the loudness bar | 7.92 | 3.0 | -55.1 |
| `meter.lowTip` #56BD98 | `meter.low` #44AA85 | The reading against the lit column below it (one lamp step, held down on purpose; exempt) | 1.24 | exempt | -8.9 |
| `meter.low` #44AA85 | `meter.lowGap` #307E62 | Lit segment against its gap (the LED ladder, held low by CT-02; exempt) | 1.71 | exempt | -18.5 |
| `meter.over` #FF6B57 | `pane.faderWell` #1F2B31 | Over lamp that is lit, in the fader well of a strip | 5.17 | 3.0 | -45.0 |
| `meter.over` #FF6B57 | `pane.masterWell` #1B2521 | Over lamp that is lit, in the well of the master strip | 5.62 | 3.0 | -46.1 |
| `meter.hold` #DCE1DF | `meter.well` #111212 | Peak hold line | 14.19 | 3.0 | -87.2 |
| `meter.target` #DCE1DF | `meter.well` #111212 | Loudness target line above the bar | 14.19 | 3.0 | -87.2 |
| `meter.target` #DCE1DF | `border.dark` #111212 | Loudness target line against its dark edge | 14.19 | 3.0 | -87.2 |
| `usage.own` #BDC2C0 | `usage.well` #111212 | Usage bar: the part UtaiEditor itself uses | 10.40 | 3.0 | -68.5 |
| `usage.other` #808B87 | `usage.well` #111212 | Usage bar: the part other programs use | 5.33 | 3.0 | -38.3 |
| `usage.ownHigh` #AE8B54 | `usage.well` #111212 | Usage bar of a reading that is high: the part UtaiEditor itself uses | 5.92 | 3.0 | -42.4 |
| `usage.otherHigh` #8C7046 | `usage.well` #111212 | Usage bar of a reading that is high: the part other programs use | 4.04 | 3.0 | -28.9 |
| `usage.own` #BDC2C0 | `usage.other` #808B87 | The two parts of a usage bar against each other (a 1 px dark line stands between them, and the numbers say the same; exempt) | 1.95 | exempt | -29.5 |
| `text.muted` #A5AAA8 | `pane.faderWell` #1F2B31 | Scale labels in the fader well | 6.16 | 4.5 | -51.9 |
| `text.muted` #A5AAA8 | `pane.masterWell` #1B2521 | Scale labels in the well of the master strip | 6.69 | 4.5 | -53.0 |

**Controls**

| Foreground | Background | Use | Ratio | Needs | APCA Lc |
| --- | --- | --- | ---: | ---: | ---: |
| `control.switchThumbOn` #A6B2AE | `control.onPlate` #1B3F33 | Ivory thumb of a switched-on switch | 5.32 | 3.0 | -51.5 |
| `accent.structureHigh` #3FA882 | `pane.trackHeaders` #2C3331 | Slider fill on desk panes | 4.39 | 3.0 | -40.7 |
| `accent.structureHigh` #3FA882 | `pane.inspector` #303439 | Slider fill on slate desk panes | 4.26 | 3.0 | -40.2 |
| `accent.structureHigh` #3FA882 | `surface.control` #373E3C | Slider fill on a send row | 3.72 | 3.0 | -37.5 |
| `control.thumb` #A6B2AE | `pane.trackHeaders` #2C3331 | Ivory slider thumb on desk panes | 5.91 | 3.0 | -53.7 |
| `control.thumb` #A6B2AE | `pane.inspector` #303439 | Ivory slider thumb on slate desk panes | 5.73 | 3.0 | -53.1 |
| `control.thumb` #A6B2AE | `surface.control` #373E3C | Ivory slider thumb on a send row | 5.01 | 3.0 | -50.5 |
| `control.faderCap` #8E9996 | `pane.faderWell` #1F2B31 | Ivory fader cap in the fader well | 4.94 | 3.0 | -42.2 |
| `control.faderCap` #8E9996 | `pane.masterWell` #1B2521 | Ivory fader cap in the well of the master strip | 5.36 | 3.0 | -43.4 |
| `control.faderCapMark` #0F1211 | `control.faderCap` #8E9996 | Dark groove on the fader cap | 6.41 | 3.0 | 47.5 |
| `control.lampOn` #5C9D83 | `surface.control` #373E3C | Lamp of an insert slot that is on; sill of a lit lane cell | 3.45 | 3.0 | -34.2 |
| `control.lampOn` #5C9D83 | `surface.controlSlate` #393D42 | Lamp of an insert slot that is on, slate strips | 3.44 | 3.0 | -34.2 |
| `control.lampOn` #5C9D83 | `display.ground` #111212 | Lamp of a lane that is ready, in a display | 5.90 | 3.0 | -42.3 |
| `control.progress` #5C9D83 | `meter.well` #111212 | Lit part of the progress bar | 5.90 | 3.0 | -42.3 |

**Borders**

| Foreground | Background | Use | Ratio | Needs | APCA Lc |
| --- | --- | --- | ---: | ---: | ---: |
| `border.strong` #808B87 | `pane.trackHeaders` #2C3331 | Control outline on desk panes | 3.67 | 3.0 | -33.4 |
| `border.strong` #808B87 | `pane.inspector` #303439 | Control outline on slate desk panes | 3.56 | 3.0 | -32.8 |
| `border.strong` #808B87 | `pane.well` #111212 | Control outline in wells, check box outline | 5.33 | 3.0 | -38.3 |
| `border.strong` #808B87 | `pane.toolBar` #343B38 | Control outline on chrome | 3.26 | 3.0 | -31.1 |
| `border.default` #48524F | `pane.trackHeaders` #2C3331 | Panel divider (decorative, exempt) | 1.60 | exempt | -8.6 |
| `border.subtle` #363E3B | `pane.trackHeaders` #2C3331 | Row divider (decorative, exempt) | 1.17 | exempt | 0.0 |

**Identity colours**

| Foreground | Background | Use | Ratio | Needs | APCA Lc |
| --- | --- | --- | ---: | ---: | ---: |
| `pianoRoll.noteText` #E9EDEB | `track.hisui.fill` #326B56 | Lyric on a note, hisui | 5.27 | 4.5 | -73.6 |
| `pianoRoll.noteText` #E9EDEB | `track.hisui.sel` #3B745E | Lyric on the selected note in a pane without focus, hisui | 4.62 | 4.5 | -70.0 |
| `track.hisui.plateInk` #15201B | `track.hisui.plate` #AFDFCB | Ink on the hero plate: the lyric of the selected note, the name of the selected clip, the pitch curve over the plate, hisui | 11.35 | 4.5 | 78.9 |
| `track.hisui.plate` #AFDFCB | `track.hisui.fill` #326B56 | Hero plate against the note bodies of its track, hisui | 4.22 | 3.0 | -59.0 |
| `track.hisui.plate` #AFDFCB | `track.hisui.bodySel` #275A48 | Name plate of the selected clip against its body, hisui | 5.39 | 3.0 | -65.1 |
| `clip.text` #DCE1DF | `track.hisui.body` #1D4E3D | Name on a vocal clip and on the glazed head of its track header and mixer strip, hisui | 7.19 | 4.5 | -76.0 |
| `text.secondary` #BDC2C0 | `track.hisui.body` #1D4E3D | Tag and voice on a glazed head, hisui | 5.27 | 4.5 | -57.3 |
| `track.hisui.line` #94D1B8 | `track.hisui.body` #1D4E3D | Tag brackets on a glazed head, hisui | 5.46 | 3.0 | -59.4 |
| `track.hisui.wave` #68A089 | `track.hisui.body` #1D4E3D | Note thumbnail on a vocal clip, hisui | 3.16 | 3.0 to 3.3 | -33.2 |
| `track.hisui.waveSel` #77AF98 | `track.hisui.bodySel` #275A48 | Note thumbnail on the selected vocal clip, hisui | 3.17 | 3.0 to 3.3 | -37.0 |
| `track.hisui.waveAudio` #4C9479 | `track.hisui.bodyAudio` #343B38 | Waveform on an audio clip, hisui | 3.18 | 3.0 to 3.3 | -30.4 |
| `track.hisui.mid` #3FA882 | `pane.trackView` #1F2B31 | Identity band along a vocal clip, hisui | 4.93 | 3.0 | -42.5 |
| `track.hisui.waveAudio` #4C9479 | `pane.trackView` #1F2B31 | Identity band along an audio clip, hisui | 4.02 | 3.0 | -34.4 |
| `track.hisui.mid` #3FA882 | `pane.trackHeaders` #2C3331 | Identity band on a track header and on a mixer strip, hisui | 4.39 | 3.0 | -40.7 |
| `track.hisui.line` #94D1B8 | `pane.well` #111212 | Tag brackets on a lacquer head, hisui | 10.79 | 3.0 | -70.6 |
| `pianoRoll.pitchAuto` #52FFC0 | `pianoRoll.pitchHalo over color.track.hisui.fill` #16241F | Pitch curve crossing a note, against its dark halo, hisui | 12.57 | 3.0 | -88.2 |
| `pianoRoll.pitchManual` #FFD27A | `pianoRoll.pitchHalo over color.track.hisui.fill` #16241F | Hand-drawn pitch crossing a note, against its dark halo, hisui | 11.29 | 3.0 | -80.8 |
| `selection.edge` #A2C3B5 | `track.hisui.bodySel` #275A48 | Pearl hairline of the selected clip against its body, hisui | 4.17 | 3.0 | -50.3 |
| `track.hisui.mid` #3FA882 | `surface.overlay` #1D2321 | Identity band of a track in the References popover, hisui | 5.43 | 3.0 | -43.8 |
| `pianoRoll.ghostText` #A5AAA8 | `track.hisui.ghost@mix.ghostBody over color.pane.spot over color.pane.stage.rollNatural` #43534C | Lyric of a ghost note on its body, on the stage under the follow spot (its lightest row), hisui | 3.46 | 3.0 to 4.2 | -40.5 |
| `pianoRoll.ghostText` #A5AAA8 | `track.hisui.ghost@mix.ghostBody over color.pane.stage.rollSharp` #3A4842 | Lyric of a ghost note on its body, on a sharp row of the stage (its darkest row), hisui | 4.08 | 3.0 to 4.2 | -44.2 |
| `pianoRoll.ghostText` #A5AAA8 | `track.hisui.ghost@mix.ghostBody over color.pane.spot over color.pane.lit.rollNatural` #384640 | Lyric of a ghost note on its body, on the docked tray under the follow spot (its lightest row), hisui | 4.21 | 3.0 to 5.2 | -44.9 |
| `pianoRoll.ghostText` #A5AAA8 | `track.hisui.ghost@mix.ghostBody over color.pane.rollSharp` #2E3934 | Lyric of a ghost note on its body, on a sharp row of the resting tray (its darkest row), hisui | 5.09 | 3.0 to 5.2 | -48.7 |
| `track.hisui.line@mix.ghostEdge over color.track.hisui.ghost@mix.ghostBody over color.pane.stage.rollNatural` #465B52 | `track.hisui.ghost@mix.ghostBody over color.pane.stage.rollNatural` #3B4B44 | Edge of a ghost note against its body (held faint on purpose, so that it is no frame; exempt), hisui | 1.26 | exempt | 0.0 |
| `track.hisui.ghost@mix.ghostBody over color.pane.stage.rollNatural` #3B4B44 | `pane.stage.rollNatural` #2A3731 | Body of a ghost note against the row it lies on, stage (translucent on purpose; exempt), hisui | 1.35 | exempt | 0.0 |
| `track.hisui.ghost@mix.ghostBody over color.pane.lit.rollNatural` #2F3D37 | `pane.lit.rollNatural` #1B2521 | Body of a ghost note against the row it lies on, docked tray (translucent on purpose; exempt), hisui | 1.38 | exempt | 0.0 |
| `track.hisui.ghost@mix.ghostBody over color.pane.lit.rollNatural` #2F3D37 | `track.hisui.ghost@mix.ghostBridge over color.pane.lit.rollNatural` #2C3933 | Body of a ghost note against the bridge of a run without start marks, the approved tone (one small step, held low by CT-01; exempt), hisui | 1.06 | exempt | 0.0 |
| `track.hisui.ghost@mix.ghostBody over color.pane.lit.rollNatural` #2F3D37 | `track.hisui.ghost@mix.ghostBridgeMarked over color.pane.lit.rollNatural` #2D3A34 | Body of a ghost note against the bridge of a run with start marks (a smaller step, so that the marks fit under CT-01; exempt), hisui | 1.04 | exempt | 0.0 |
| `track.hisui.line@mix.ghostEdge over color.track.hisui.ghost@mix.ghostBody over color.pane.stage.rollNatural` #465B52 | `pane.stage.rollNatural` #2A3731 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, stage (a mark one pixel wide, not a frame; exempt), hisui | 1.70 | exempt | -10.5 |
| `track.hisui.line@mix.ghostEdge over color.track.hisui.ghost@mix.ghostBody over color.pane.lit.rollNatural` #3B4F46 | `pane.lit.rollNatural` #1B2521 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, docked tray (a mark one pixel wide, not a frame; exempt), hisui | 1.79 | exempt | -9.7 |
| `pianoRoll.noteText` #E9EDEB | `track.sora.fill` #2E6687 | Lyric on a note, sora | 5.28 | 4.5 | -73.6 |
| `pianoRoll.noteText` #E9EDEB | `track.sora.sel` #386F91 | Lyric on the selected note in a pane without focus, sora | 4.62 | 4.5 | -70.0 |
| `track.sora.plateInk` #161F25 | `track.sora.plate` #B2D9F8 | Ink on the hero plate: the lyric of the selected note, the name of the selected clip, the pitch curve over the plate, sora | 11.28 | 4.5 | 78.6 |
| `track.sora.plate` #B2D9F8 | `track.sora.fill` #2E6687 | Hero plate against the note bodies of its track, sora | 4.21 | 3.0 | -58.7 |
| `track.sora.plate` #B2D9F8 | `track.sora.bodySel` #235674 | Name plate of the selected clip against its body, sora | 5.34 | 3.0 | -64.6 |
| `clip.text` #DCE1DF | `track.sora.body` #174A66 | Name on a vocal clip and on the glazed head of its track header and mixer strip, sora | 7.19 | 4.5 | -75.9 |
| `text.secondary` #BDC2C0 | `track.sora.body` #174A66 | Tag and voice on a glazed head, sora | 5.27 | 4.5 | -57.2 |
| `track.sora.line` #7CCBFF | `track.sora.body` #174A66 | Tag brackets on a glazed head, sora | 5.36 | 3.0 | -58.4 |
| `track.sora.wave` #6A9ABC | `track.sora.body` #174A66 | Note thumbnail on a vocal clip, sora | 3.15 | 3.0 to 3.3 | -33.1 |
| `track.sora.waveSel` #79A9CD | `track.sora.bodySel` #235674 | Note thumbnail on the selected vocal clip, sora | 3.15 | 3.0 to 3.3 | -36.8 |
| `track.sora.waveAudio` #488DB7 | `track.sora.bodyAudio` #343B38 | Waveform on an audio clip, sora | 3.15 | 3.0 to 3.3 | -30.2 |
| `track.sora.mid` #4E9ECF | `pane.trackView` #1F2B31 | Identity band along a vocal clip, sora | 4.91 | 3.0 | -42.3 |
| `track.sora.waveAudio` #488DB7 | `pane.trackView` #1F2B31 | Identity band along an audio clip, sora | 3.98 | 3.0 | -34.2 |
| `track.sora.mid` #4E9ECF | `pane.trackHeaders` #2C3331 | Identity band on a track header and on a mixer strip, sora | 4.38 | 3.0 | -40.5 |
| `track.sora.line` #7CCBFF | `pane.well` #111212 | Tag brackets on a lacquer head, sora | 10.58 | 3.0 | -69.6 |
| `pianoRoll.pitchAuto` #52FFC0 | `pianoRoll.pitchHalo over color.track.sora.fill` #152329 | Pitch curve crossing a note, against its dark halo, sora | 12.59 | 3.0 | -88.2 |
| `pianoRoll.pitchManual` #FFD27A | `pianoRoll.pitchHalo over color.track.sora.fill` #152329 | Hand-drawn pitch crossing a note, against its dark halo, sora | 11.31 | 3.0 | -80.8 |
| `selection.edge` #A2C3B5 | `track.sora.bodySel` #235674 | Pearl hairline of the selected clip against its body, sora | 4.15 | 3.0 | -50.2 |
| `track.sora.mid` #4E9ECF | `surface.overlay` #1D2321 | Identity band of a track in the References popover, sora | 5.41 | 3.0 | -43.6 |
| `pianoRoll.ghostText` #A5AAA8 | `track.sora.ghost@mix.ghostBody over color.pane.spot over color.pane.stage.rollNatural` #445351 | Lyric of a ghost note on its body, on the stage under the follow spot (its lightest row), sora | 3.43 | 3.0 to 4.2 | -40.3 |
| `pianoRoll.ghostText` #A5AAA8 | `track.sora.ghost@mix.ghostBody over color.pane.stage.rollSharp` #3A4747 | Lyric of a ghost note on its body, on a sharp row of the stage (its darkest row), sora | 4.10 | 3.0 to 4.2 | -44.3 |
| `pianoRoll.ghostText` #A5AAA8 | `track.sora.ghost@mix.ghostBody over color.pane.spot over color.pane.lit.rollNatural` #394545 | Lyric of a ghost note on its body, on the docked tray under the follow spot (its lightest row), sora | 4.22 | 3.0 to 5.2 | -44.9 |
| `pianoRoll.ghostText` #A5AAA8 | `track.sora.ghost@mix.ghostBody over color.pane.rollSharp` #2E3839 | Lyric of a ghost note on its body, on a sharp row of the resting tray (its darkest row), sora | 5.12 | 3.0 to 5.2 | -48.8 |
| `track.sora.line@mix.ghostEdge over color.track.sora.ghost@mix.ghostBody over color.pane.stage.rollNatural` #445A5F | `track.sora.ghost@mix.ghostBody over color.pane.stage.rollNatural` #3C4B49 | Edge of a ghost note against its body (held faint on purpose, so that it is no frame; exempt), sora | 1.25 | exempt | 0.0 |
| `track.sora.ghost@mix.ghostBody over color.pane.stage.rollNatural` #3C4B49 | `pane.stage.rollNatural` #2A3731 | Body of a ghost note against the row it lies on, stage (translucent on purpose; exempt), sora | 1.36 | exempt | 0.0 |
| `track.sora.ghost@mix.ghostBody over color.pane.lit.rollNatural` #303C3C | `pane.lit.rollNatural` #1B2521 | Body of a ghost note against the row it lies on, docked tray (translucent on purpose; exempt), sora | 1.38 | exempt | 0.0 |
| `track.sora.ghost@mix.ghostBody over color.pane.lit.rollNatural` #303C3C | `track.sora.ghost@mix.ghostBridge over color.pane.lit.rollNatural` #2C3838 | Body of a ghost note against the bridge of a run without start marks, the approved tone (one small step, held low by CT-01; exempt), sora | 1.06 | exempt | 0.0 |
| `track.sora.ghost@mix.ghostBody over color.pane.lit.rollNatural` #303C3C | `track.sora.ghost@mix.ghostBridgeMarked over color.pane.lit.rollNatural` #2D3939 | Body of a ghost note against the bridge of a run with start marks (a smaller step, so that the marks fit under CT-01; exempt), sora | 1.05 | exempt | 0.0 |
| `track.sora.line@mix.ghostEdge over color.track.sora.ghost@mix.ghostBody over color.pane.stage.rollNatural` #445A5F | `pane.stage.rollNatural` #2A3731 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, stage (a mark one pixel wide, not a frame; exempt), sora | 1.70 | exempt | -10.5 |
| `track.sora.line@mix.ghostEdge over color.track.sora.ghost@mix.ghostBody over color.pane.lit.rollNatural` #394D53 | `pane.lit.rollNatural` #1B2521 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, docked tray (a mark one pixel wide, not a frame; exempt), sora | 1.77 | exempt | -9.4 |
| `pianoRoll.noteText` #E9EDEB | `track.kaki.fill` #7F583E | Lyric on a note, kaki | 5.28 | 4.5 | -73.7 |
| `pianoRoll.noteText` #E9EDEB | `track.kaki.sel` #886146 | Lyric on the selected note in a pane without focus, kaki | 4.62 | 4.5 | -70.1 |
| `track.kaki.plateInk` #241C17 | `track.kaki.plate` #F4CDB4 | Ink on the hero plate: the lyric of the selected note, the name of the selected clip, the pitch curve over the plate, kaki | 11.36 | 4.5 | 78.9 |
| `track.kaki.plate` #F4CDB4 | `track.kaki.fill` #7F583E | Hero plate against the note bodies of its track, kaki | 4.23 | 3.0 | -59.1 |
| `track.kaki.plate` #F4CDB4 | `track.kaki.bodySel` #6C4A32 | Name plate of the selected clip against its body, kaki | 5.35 | 3.0 | -64.9 |
| `clip.text` #DCE1DF | `track.kaki.body` #5E3E29 | Name on a vocal clip and on the glazed head of its track header and mixer strip, kaki | 7.23 | 4.5 | -76.1 |
| `text.secondary` #BDC2C0 | `track.kaki.body` #5E3E29 | Tag and voice on a glazed head, kaki | 5.30 | 4.5 | -57.5 |
| `track.kaki.line` #EB8F4D | `track.kaki.body` #5E3E29 | Tag brackets on a glazed head, kaki | 3.90 | 3.0 | -42.5 |
| `track.kaki.wave` #B58C70 | `track.kaki.body` #5E3E29 | Note thumbnail on a vocal clip, kaki | 3.16 | 3.0 to 3.3 | -33.2 |
| `track.kaki.waveSel` #C69B7F | `track.kaki.bodySel` #6C4A32 | Note thumbnail on the selected vocal clip, kaki | 3.15 | 3.0 to 3.3 | -37.0 |
| `track.kaki.waveAudio` #AD7C5A | `track.kaki.bodyAudio` #343B38 | Waveform on an audio clip, kaki | 3.18 | 3.0 to 3.3 | -30.3 |
| `track.kaki.mid` #CD8654 | `pane.trackView` #1F2B31 | Identity band along a vocal clip, kaki | 4.93 | 3.0 | -42.4 |
| `track.kaki.waveAudio` #AD7C5A | `pane.trackView` #1F2B31 | Identity band along an audio clip, kaki | 4.01 | 3.0 | -34.3 |
| `track.kaki.mid` #CD8654 | `pane.trackHeaders` #2C3331 | Identity band on a track header and on a mixer strip, kaki | 4.39 | 3.0 | -40.6 |
| `track.kaki.line` #EB8F4D | `pane.well` #111212 | Tag brackets on a lacquer head, kaki | 7.66 | 3.0 | -53.6 |
| `pianoRoll.pitchAuto` #52FFC0 | `pianoRoll.pitchHalo over color.track.kaki.fill` #25201A | Pitch curve crossing a note, against its dark halo, kaki | 12.63 | 3.0 | -88.2 |
| `pianoRoll.pitchManual` #FFD27A | `pianoRoll.pitchHalo over color.track.kaki.fill` #25201A | Hand-drawn pitch crossing a note, against its dark halo, kaki | 11.35 | 3.0 | -80.9 |
| `selection.edge` #A2C3B5 | `track.kaki.bodySel` #6C4A32 | Pearl hairline of the selected clip against its body, kaki | 4.13 | 3.0 | -50.2 |
| `track.kaki.mid` #CD8654 | `surface.overlay` #1D2321 | Identity band of a track in the References popover, kaki | 5.43 | 3.0 | -43.7 |
| `pianoRoll.ghostText` #A5AAA8 | `track.kaki.ghost@mix.ghostBody over color.pane.spot over color.pane.stage.rollNatural` #4B514A | Lyric of a ghost note on its body, on the stage under the follow spot (its lightest row), kaki | 3.46 | 3.0 to 4.2 | -40.6 |
| `pianoRoll.ghostText` #A5AAA8 | `track.kaki.ghost@mix.ghostBody over color.pane.stage.rollSharp` #42463F | Lyric of a ghost note on its body, on a sharp row of the stage (its darkest row), kaki | 4.09 | 3.0 to 4.2 | -44.3 |
| `pianoRoll.ghostText` #A5AAA8 | `track.kaki.ghost@mix.ghostBody over color.pane.spot over color.pane.lit.rollNatural` #40443E | Lyric of a ghost note on its body, on the docked tray under the follow spot (its lightest row), kaki | 4.22 | 3.0 to 5.2 | -44.9 |
| `pianoRoll.ghostText` #A5AAA8 | `track.kaki.ghost@mix.ghostBody over color.pane.rollSharp` #363732 | Lyric of a ghost note on its body, on a sharp row of the resting tray (its darkest row), kaki | 5.10 | 3.0 to 5.2 | -48.8 |
| `track.kaki.line@mix.ghostEdge over color.track.kaki.ghost@mix.ghostBody over color.pane.stage.rollNatural` #575143 | `track.kaki.ghost@mix.ghostBody over color.pane.stage.rollNatural` #434942 | Edge of a ghost note against its body (held faint on purpose, so that it is no frame; exempt), kaki | 1.17 | exempt | 0.0 |
| `track.kaki.ghost@mix.ghostBody over color.pane.stage.rollNatural` #434942 | `pane.stage.rollNatural` #2A3731 | Body of a ghost note against the row it lies on, stage (translucent on purpose; exempt), kaki | 1.34 | exempt | 0.0 |
| `track.kaki.ghost@mix.ghostBody over color.pane.lit.rollNatural` #373B35 | `pane.lit.rollNatural` #1B2521 | Body of a ghost note against the row it lies on, docked tray (translucent on purpose; exempt), kaki | 1.38 | exempt | 0.0 |
| `track.kaki.ghost@mix.ghostBody over color.pane.lit.rollNatural` #373B35 | `track.kaki.ghost@mix.ghostBridge over color.pane.lit.rollNatural` #323731 | Body of a ghost note against the bridge of a run without start marks, the approved tone (one small step, held low by CT-01; exempt), kaki | 1.07 | exempt | 0.0 |
| `track.kaki.ghost@mix.ghostBody over color.pane.lit.rollNatural` #373B35 | `track.kaki.ghost@mix.ghostBridgeMarked over color.pane.lit.rollNatural` #343832 | Body of a ghost note against the bridge of a run with start marks (a smaller step, so that the marks fit under CT-01; exempt), kaki | 1.05 | exempt | 0.0 |
| `track.kaki.line@mix.ghostEdge over color.track.kaki.ghost@mix.ghostBody over color.pane.stage.rollNatural` #575143 | `pane.stage.rollNatural` #2A3731 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, stage (a mark one pixel wide, not a frame; exempt), kaki | 1.58 | exempt | -8.6 |
| `track.kaki.line@mix.ghostEdge over color.track.kaki.ghost@mix.ghostBody over color.pane.lit.rollNatural` #4D4538 | `pane.lit.rollNatural` #1B2521 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, docked tray (a mark one pixel wide, not a frame; exempt), kaki | 1.67 | exempt | -8.0 |
| `pianoRoll.noteText` #E9EDEB | `track.wakaba.fill` #58663D | Lyric on a note, wakaba | 5.26 | 4.5 | -73.7 |
| `pianoRoll.noteText` #E9EDEB | `track.wakaba.sel` #616E45 | Lyric on the selected note in a pane without focus, wakaba | 4.65 | 4.5 | -70.3 |
| `track.wakaba.plateInk` #1C1F16 | `track.wakaba.plate` #CED9B4 | Ink on the hero plate: the lyric of the selected note, the name of the selected clip, the pitch curve over the plate, wakaba | 11.30 | 4.5 | 78.8 |
| `track.wakaba.plate` #CED9B4 | `track.wakaba.fill` #58663D | Hero plate against the note bodies of its track, wakaba | 4.20 | 3.0 | -58.9 |
| `track.wakaba.plate` #CED9B4 | `track.wakaba.bodySel` #495631 | Name plate of the selected clip against its body, wakaba | 5.34 | 3.0 | -64.9 |
| `clip.text` #DCE1DF | `track.wakaba.body` #3E4A28 | Name on a vocal clip and on the glazed head of its track header and mixer strip, wakaba | 7.17 | 4.5 | -76.1 |
| `text.secondary` #BDC2C0 | `track.wakaba.body` #3E4A28 | Tag and voice on a glazed head, wakaba | 5.26 | 4.5 | -57.4 |
| `track.wakaba.line` #BCE472 | `track.wakaba.body` #3E4A28 | Tag brackets on a glazed head, wakaba | 6.54 | 3.0 | -70.2 |
| `track.wakaba.wave` #8D9A70 | `track.wakaba.body` #3E4A28 | Note thumbnail on a vocal clip, wakaba | 3.16 | 3.0 to 3.3 | -33.3 |
| `track.wakaba.waveSel` #9CA97E | `track.wakaba.bodySel` #495631 | Note thumbnail on the selected vocal clip, wakaba | 3.16 | 3.0 to 3.3 | -37.0 |
| `track.wakaba.waveAudio` #7B8D59 | `track.wakaba.bodyAudio` #343B38 | Waveform on an audio clip, wakaba | 3.17 | 3.0 to 3.3 | -30.2 |
| `track.wakaba.mid` #84A051 | `pane.trackView` #1F2B31 | Identity band along a vocal clip, wakaba | 4.92 | 3.0 | -42.2 |
| `track.wakaba.waveAudio` #7B8D59 | `pane.trackView` #1F2B31 | Identity band along an audio clip, wakaba | 4.00 | 3.0 | -34.2 |
| `track.wakaba.mid` #84A051 | `pane.trackHeaders` #2C3331 | Identity band on a track header and on a mixer strip, wakaba | 4.39 | 3.0 | -40.4 |
| `track.wakaba.line` #BCE472 | `pane.well` #111212 | Tag brackets on a lacquer head, wakaba | 12.94 | 3.0 | -81.4 |
| `pianoRoll.pitchAuto` #52FFC0 | `pianoRoll.pitchHalo over color.track.wakaba.fill` #1E231A | Pitch curve crossing a note, against its dark halo, wakaba | 12.53 | 3.0 | -88.1 |
| `pianoRoll.pitchManual` #FFD27A | `pianoRoll.pitchHalo over color.track.wakaba.fill` #1E231A | Hand-drawn pitch crossing a note, against its dark halo, wakaba | 11.26 | 3.0 | -80.8 |
| `selection.edge` #A2C3B5 | `track.wakaba.bodySel` #495631 | Pearl hairline of the selected clip against its body, wakaba | 4.14 | 3.0 | -50.3 |
| `track.wakaba.mid` #84A051 | `surface.overlay` #1D2321 | Identity band of a track in the References popover, wakaba | 5.42 | 3.0 | -43.5 |
| `pianoRoll.ghostText` #A5AAA8 | `track.wakaba.ghost@mix.ghostBody over color.pane.spot over color.pane.stage.rollNatural` #475349 | Lyric of a ghost note on its body, on the stage under the follow spot (its lightest row), wakaba | 3.43 | 3.0 to 4.2 | -40.3 |
| `pianoRoll.ghostText` #A5AAA8 | `track.wakaba.ghost@mix.ghostBody over color.pane.stage.rollSharp` #3D473F | Lyric of a ghost note on its body, on a sharp row of the stage (its darkest row), wakaba | 4.11 | 3.0 to 4.2 | -44.3 |
| `pianoRoll.ghostText` #A5AAA8 | `track.wakaba.ghost@mix.ghostBody over color.pane.spot over color.pane.lit.rollNatural` #3C453D | Lyric of a ghost note on its body, on the docked tray under the follow spot (its lightest row), wakaba | 4.22 | 3.0 to 5.2 | -44.9 |
| `pianoRoll.ghostText` #A5AAA8 | `track.wakaba.ghost@mix.ghostBody over color.pane.rollSharp` #313831 | Lyric of a ghost note on its body, on a sharp row of the resting tray (its darkest row), wakaba | 5.12 | 3.0 to 5.2 | -48.8 |
| `track.wakaba.line@mix.ghostEdge over color.track.wakaba.ghost@mix.ghostBody over color.pane.stage.rollNatural` #4E5D47 | `track.wakaba.ghost@mix.ghostBody over color.pane.stage.rollNatural` #3F4B41 | Edge of a ghost note against its body (held faint on purpose, so that it is no frame; exempt), wakaba | 1.30 | exempt | 0.0 |
| `track.wakaba.ghost@mix.ghostBody over color.pane.stage.rollNatural` #3F4B41 | `pane.stage.rollNatural` #2A3731 | Body of a ghost note against the row it lies on, stage (translucent on purpose; exempt), wakaba | 1.36 | exempt | 0.0 |
| `track.wakaba.ghost@mix.ghostBody over color.pane.lit.rollNatural` #333C35 | `pane.lit.rollNatural` #1B2521 | Body of a ghost note against the row it lies on, docked tray (translucent on purpose; exempt), wakaba | 1.38 | exempt | 0.0 |
| `track.wakaba.ghost@mix.ghostBody over color.pane.lit.rollNatural` #333C35 | `track.wakaba.ghost@mix.ghostBridge over color.pane.lit.rollNatural` #2F3831 | Body of a ghost note against the bridge of a run without start marks, the approved tone (one small step, held low by CT-01; exempt), wakaba | 1.06 | exempt | 0.0 |
| `track.wakaba.ghost@mix.ghostBody over color.pane.lit.rollNatural` #333C35 | `track.wakaba.ghost@mix.ghostBridgeMarked over color.pane.lit.rollNatural` #303932 | Body of a ghost note against the bridge of a run with start marks (a smaller step, so that the marks fit under CT-01; exempt), wakaba | 1.05 | exempt | 0.0 |
| `track.wakaba.line@mix.ghostEdge over color.track.wakaba.ghost@mix.ghostBody over color.pane.stage.rollNatural` #4E5D47 | `pane.stage.rollNatural` #2A3731 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, stage (a mark one pixel wide, not a frame; exempt), wakaba | 1.76 | exempt | -11.4 |
| `track.wakaba.line@mix.ghostEdge over color.track.wakaba.ghost@mix.ghostBody over color.pane.lit.rollNatural` #43503C | `pane.lit.rollNatural` #1B2521 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, docked tray (a mark one pixel wide, not a frame; exempt), wakaba | 1.84 | exempt | -10.2 |
| `pianoRoll.noteText` #E9EDEB | `track.akane.fill` #875349 | Lyric on a note, akane | 5.29 | 4.5 | -73.7 |
| `pianoRoll.noteText` #E9EDEB | `track.akane.sel` #905C52 | Lyric on the selected note in a pane without focus, akane | 4.63 | 4.5 | -70.1 |
| `track.akane.plateInk` #261B19 | `track.akane.plate` #FBC9BF | Ink on the hero plate: the lyric of the selected note, the name of the selected clip, the pitch curve over the plate, akane | 11.34 | 4.5 | 78.8 |
| `track.akane.plate` #FBC9BF | `track.akane.fill` #875349 | Hero plate against the note bodies of its track, akane | 4.22 | 3.0 | -58.9 |
| `track.akane.plate` #FBC9BF | `track.akane.bodySel` #73453C | Name plate of the selected clip against its body, akane | 5.37 | 3.0 | -64.9 |
| `clip.text` #DCE1DF | `track.akane.body` #653A32 | Name on a vocal clip and on the glazed head of its track header and mixer strip, akane | 7.20 | 4.5 | -76.0 |
| `text.secondary` #BDC2C0 | `track.akane.body` #653A32 | Tag and voice on a glazed head, akane | 5.28 | 4.5 | -57.3 |
| `track.akane.line` #FF9480 | `track.akane.body` #653A32 | Tag brackets on a glazed head, akane | 4.45 | 3.0 | -48.7 |
| `track.akane.wave` #BE877C | `track.akane.body` #653A32 | Note thumbnail on a vocal clip, akane | 3.15 | 3.0 to 3.3 | -33.1 |
| `track.akane.waveSel` #CE968B | `track.akane.bodySel` #73453C | Note thumbnail on the selected vocal clip, akane | 3.16 | 3.0 to 3.3 | -36.9 |
| `track.akane.waveAudio` #B77668 | `track.akane.bodyAudio` #343B38 | Waveform on an audio clip, akane | 3.17 | 3.0 to 3.3 | -30.4 |
| `track.akane.mid` #D57F6E | `pane.trackView` #1F2B31 | Identity band along a vocal clip, akane | 4.90 | 3.0 | -42.2 |
| `track.akane.waveAudio` #B77668 | `pane.trackView` #1F2B31 | Identity band along an audio clip, akane | 4.01 | 3.0 | -34.4 |
| `track.akane.mid` #D57F6E | `pane.trackHeaders` #2C3331 | Identity band on a track header and on a mixer strip, akane | 4.36 | 3.0 | -40.4 |
| `track.akane.line` #FF9480 | `pane.well` #111212 | Tag brackets on a lacquer head, akane | 8.76 | 3.0 | -59.9 |
| `pianoRoll.pitchAuto` #52FFC0 | `pianoRoll.pitchHalo over color.track.akane.fill` #271F1C | Pitch curve crossing a note, against its dark halo, akane | 12.64 | 3.0 | -88.3 |
| `pianoRoll.pitchManual` #FFD27A | `pianoRoll.pitchHalo over color.track.akane.fill` #271F1C | Hand-drawn pitch crossing a note, against its dark halo, akane | 11.36 | 3.0 | -80.9 |
| `selection.edge` #A2C3B5 | `track.akane.bodySel` #73453C | Pearl hairline of the selected clip against its body, akane | 4.16 | 3.0 | -50.3 |
| `track.akane.mid` #D57F6E | `surface.overlay` #1D2321 | Identity band of a track in the References popover, akane | 5.39 | 3.0 | -43.5 |
| `pianoRoll.ghostText` #A5AAA8 | `track.akane.ghost@mix.ghostBody over color.pane.spot over color.pane.stage.rollNatural` #4C514B | Lyric of a ghost note on its body, on the stage under the follow spot (its lightest row), akane | 3.45 | 3.0 to 4.2 | -40.5 |
| `pianoRoll.ghostText` #A5AAA8 | `track.akane.ghost@mix.ghostBody over color.pane.stage.rollSharp` #424640 | Lyric of a ghost note on its body, on a sharp row of the stage (its darkest row), akane | 4.09 | 3.0 to 4.2 | -44.3 |
| `pianoRoll.ghostText` #A5AAA8 | `track.akane.ghost@mix.ghostBody over color.pane.spot over color.pane.lit.rollNatural` #41433F | Lyric of a ghost note on its body, on the docked tray under the follow spot (its lightest row), akane | 4.25 | 3.0 to 5.2 | -45.1 |
| `pianoRoll.ghostText` #A5AAA8 | `track.akane.ghost@mix.ghostBody over color.pane.rollSharp` #363633 | Lyric of a ghost note on its body, on a sharp row of the resting tray (its darkest row), akane | 5.15 | 3.0 to 5.2 | -48.9 |
| `track.akane.line@mix.ghostEdge over color.track.akane.ghost@mix.ghostBody over color.pane.stage.rollNatural` #5A524A | `track.akane.ghost@mix.ghostBody over color.pane.stage.rollNatural` #444943 | Edge of a ghost note against its body (held faint on purpose, so that it is no frame; exempt), akane | 1.20 | exempt | 0.0 |
| `track.akane.ghost@mix.ghostBody over color.pane.stage.rollNatural` #444943 | `pane.stage.rollNatural` #2A3731 | Body of a ghost note against the row it lies on, stage (translucent on purpose; exempt), akane | 1.35 | exempt | 0.0 |
| `track.akane.ghost@mix.ghostBody over color.pane.lit.rollNatural` #383A36 | `pane.lit.rollNatural` #1B2521 | Body of a ghost note against the row it lies on, docked tray (translucent on purpose; exempt), akane | 1.37 | exempt | 0.0 |
| `track.akane.ghost@mix.ghostBody over color.pane.lit.rollNatural` #383A36 | `track.akane.ghost@mix.ghostBridge over color.pane.lit.rollNatural` #333732 | Body of a ghost note against the bridge of a run without start marks, the approved tone (one small step, held low by CT-01; exempt), akane | 1.05 | exempt | 0.0 |
| `track.akane.ghost@mix.ghostBody over color.pane.lit.rollNatural` #383A36 | `track.akane.ghost@mix.ghostBridgeMarked over color.pane.lit.rollNatural` #343833 | Body of a ghost note against the bridge of a run with start marks (a smaller step, so that the marks fit under CT-01; exempt), akane | 1.04 | exempt | 0.0 |
| `track.akane.line@mix.ghostEdge over color.track.akane.ghost@mix.ghostBody over color.pane.stage.rollNatural` #5A524A | `pane.stage.rollNatural` #2A3731 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, stage (a mark one pixel wide, not a frame; exempt), akane | 1.62 | exempt | -9.3 |
| `track.akane.line@mix.ghostEdge over color.track.akane.ghost@mix.ghostBody over color.pane.lit.rollNatural` #50453F | `pane.lit.rollNatural` #1B2521 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, docked tray (a mark one pixel wide, not a frame; exempt), akane | 1.70 | exempt | -8.4 |
| `pianoRoll.noteText` #E9EDEB | `track.ayame.fill` #76567A | Lyric on a note, ayame | 5.26 | 4.5 | -73.6 |
| `pianoRoll.noteText` #E9EDEB | `track.ayame.sel` #7F5E82 | Lyric on the selected note in a pane without focus, ayame | 4.65 | 4.5 | -70.3 |
| `track.ayame.plateInk` #221B22 | `track.ayame.plate` #E9CBEB | Ink on the hero plate: the lyric of the selected note, the name of the selected clip, the pitch curve over the plate, ayame | 11.38 | 4.5 | 78.9 |
| `track.ayame.plate` #E9CBEB | `track.ayame.fill` #76567A | Hero plate against the note bodies of its track, ayame | 4.20 | 3.0 | -58.8 |
| `track.ayame.plate` #E9CBEB | `track.ayame.bodySel` #644767 | Name plate of the selected clip against its body, ayame | 5.38 | 3.0 | -65.0 |
| `clip.text` #DCE1DF | `track.ayame.body` #573C5A | Name on a vocal clip and on the glazed head of its track header and mixer strip, ayame | 7.22 | 4.5 | -76.2 |
| `text.secondary` #BDC2C0 | `track.ayame.body` #573C5A | Tag and voice on a glazed head, ayame | 5.29 | 4.5 | -57.5 |
| `track.ayame.line` #DE9CE6 | `track.ayame.body` #573C5A | Tag brackets on a glazed head, ayame | 4.55 | 3.0 | -49.7 |
| `track.ayame.wave` #AB8AAE | `track.ayame.body` #573C5A | Note thumbnail on a vocal clip, ayame | 3.17 | 3.0 to 3.3 | -33.4 |
| `track.ayame.waveSel` #BA98BD | `track.ayame.bodySel` #644767 | Note thumbnail on the selected vocal clip, ayame | 3.15 | 3.0 to 3.3 | -36.8 |
| `track.ayame.waveAudio` #A179A6 | `track.ayame.bodyAudio` #343B38 | Waveform on an audio clip, ayame | 3.17 | 3.0 to 3.3 | -30.2 |
| `track.ayame.mid` #BB82C2 | `pane.trackView` #1F2B31 | Identity band along a vocal clip, ayame | 4.89 | 3.0 | -42.0 |
| `track.ayame.waveAudio` #A179A6 | `pane.trackView` #1F2B31 | Identity band along an audio clip, ayame | 4.01 | 3.0 | -34.2 |
| `track.ayame.mid` #BB82C2 | `pane.trackHeaders` #2C3331 | Identity band on a track header and on a mixer strip, ayame | 4.36 | 3.0 | -40.2 |
| `track.ayame.line` #DE9CE6 | `pane.well` #111212 | Tag brackets on a lacquer head, ayame | 8.94 | 3.0 | -60.8 |
| `pianoRoll.pitchAuto` #52FFC0 | `pianoRoll.pitchHalo over color.track.ayame.fill` #242026 | Pitch curve crossing a note, against its dark halo, ayame | 12.54 | 3.0 | -88.2 |
| `pianoRoll.pitchManual` #FFD27A | `pianoRoll.pitchHalo over color.track.ayame.fill` #242026 | Hand-drawn pitch crossing a note, against its dark halo, ayame | 11.26 | 3.0 | -80.8 |
| `selection.edge` #A2C3B5 | `track.ayame.bodySel` #644767 | Pearl hairline of the selected clip against its body, ayame | 4.17 | 3.0 | -50.4 |
| `track.ayame.mid` #BB82C2 | `surface.overlay` #1D2321 | Identity band of a track in the References popover, ayame | 5.39 | 3.0 | -43.3 |
| `pianoRoll.ghostText` #A5AAA8 | `track.ayame.ghost@mix.ghostBody over color.pane.spot over color.pane.stage.rollNatural` #4A5150 | Lyric of a ghost note on its body, on the stage under the follow spot (its lightest row), ayame | 3.45 | 3.0 to 4.2 | -40.5 |
| `pianoRoll.ghostText` #A5AAA8 | `track.ayame.ghost@mix.ghostBody over color.pane.stage.rollSharp` #404645 | Lyric of a ghost note on its body, on a sharp row of the stage (its darkest row), ayame | 4.09 | 3.0 to 4.2 | -44.3 |
| `pianoRoll.ghostText` #A5AAA8 | `track.ayame.ghost@mix.ghostBody over color.pane.spot over color.pane.lit.rollNatural` #3F4344 | Lyric of a ghost note on its body, on the docked tray under the follow spot (its lightest row), ayame | 4.25 | 3.0 to 5.2 | -45.1 |
| `pianoRoll.ghostText` #A5AAA8 | `track.ayame.ghost@mix.ghostBody over color.pane.rollSharp` #343738 | Lyric of a ghost note on its body, on a sharp row of the resting tray (its darkest row), ayame | 5.10 | 3.0 to 5.2 | -48.8 |
| `track.ayame.line@mix.ghostEdge over color.track.ayame.ghost@mix.ghostBody over color.pane.stage.rollNatural` #55535B | `track.ayame.ghost@mix.ghostBody over color.pane.stage.rollNatural` #424948 | Edge of a ghost note against its body (held faint on purpose, so that it is no frame; exempt), ayame | 1.22 | exempt | 0.0 |
| `track.ayame.ghost@mix.ghostBody over color.pane.stage.rollNatural` #424948 | `pane.stage.rollNatural` #2A3731 | Body of a ghost note against the row it lies on, stage (translucent on purpose; exempt), ayame | 1.35 | exempt | 0.0 |
| `track.ayame.ghost@mix.ghostBody over color.pane.lit.rollNatural` #363B3B | `pane.lit.rollNatural` #1B2521 | Body of a ghost note against the row it lies on, docked tray (translucent on purpose; exempt), ayame | 1.38 | exempt | 0.0 |
| `track.ayame.ghost@mix.ghostBody over color.pane.lit.rollNatural` #363B3B | `track.ayame.ghost@mix.ghostBridge over color.pane.lit.rollNatural` #313736 | Body of a ghost note against the bridge of a run without start marks, the approved tone (one small step, held low by CT-01; exempt), ayame | 1.07 | exempt | 0.0 |
| `track.ayame.ghost@mix.ghostBody over color.pane.lit.rollNatural` #363B3B | `track.ayame.ghost@mix.ghostBridgeMarked over color.pane.lit.rollNatural` #323838 | Body of a ghost note against the bridge of a run with start marks (a smaller step, so that the marks fit under CT-01; exempt), ayame | 1.05 | exempt | 0.0 |
| `track.ayame.line@mix.ghostEdge over color.track.ayame.ghost@mix.ghostBody over color.pane.stage.rollNatural` #55535B | `pane.stage.rollNatural` #2A3731 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, stage (a mark one pixel wide, not a frame; exempt), ayame | 1.64 | exempt | -9.6 |
| `track.ayame.line@mix.ghostEdge over color.track.ayame.ghost@mix.ghostBody over color.pane.lit.rollNatural` #4A4750 | `pane.lit.rollNatural` #1B2521 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, docked tray (a mark one pixel wide, not a frame; exempt), ayame | 1.73 | exempt | -8.8 |
| `pianoRoll.noteText` #E9EDEB | `track.asagi.fill` #086B74 | Lyric on a note, asagi | 5.28 | 4.5 | -73.4 |
| `pianoRoll.noteText` #E9EDEB | `track.asagi.sel` #1B747D | Lyric on the selected note in a pane without focus, asagi | 4.63 | 4.5 | -69.9 |
| `track.asagi.plateInk` #122021 | `track.asagi.plate` #A2DFE6 | Ink on the hero plate: the lyric of the selected note, the name of the selected clip, the pitch curve over the plate, asagi | 11.35 | 4.5 | 78.9 |
| `track.asagi.plate` #A2DFE6 | `track.asagi.fill` #086B74 | Hero plate against the note bodies of its track, asagi | 4.23 | 3.0 | -58.8 |
| `track.asagi.plate` #A2DFE6 | `track.asagi.bodySel` #025A62 | Name plate of the selected clip against its body, asagi | 5.39 | 3.0 | -64.8 |
| `clip.text` #DCE1DF | `track.asagi.body` #044D54 | Name on a vocal clip and on the glazed head of its track header and mixer strip, asagi | 7.23 | 4.5 | -75.9 |
| `text.secondary` #BDC2C0 | `track.asagi.body` #044D54 | Tag and voice on a glazed head, asagi | 5.30 | 4.5 | -57.2 |
| `track.asagi.line` #6FD0DC | `track.asagi.body` #044D54 | Tag brackets on a glazed head, asagi | 5.35 | 3.0 | -57.9 |
| `track.asagi.wave` #54A0A9 | `track.asagi.body` #044D54 | Note thumbnail on a vocal clip, asagi | 3.18 | 3.0 to 3.3 | -33.3 |
| `track.asagi.waveSel` #64AFB8 | `track.asagi.bodySel` #025A62 | Note thumbnail on the selected vocal clip, asagi | 3.17 | 3.0 to 3.3 | -36.8 |
| `track.asagi.waveAudio` #22949F | `track.asagi.bodyAudio` #343B38 | Waveform on an audio clip, asagi | 3.17 | 3.0 to 3.3 | -30.6 |
| `track.asagi.mid` #3FA4AF | `pane.trackView` #1F2B31 | Identity band along a vocal clip, asagi | 4.93 | 3.0 | -42.5 |
| `track.asagi.waveAudio` #22949F | `pane.trackView` #1F2B31 | Identity band along an audio clip, asagi | 4.01 | 3.0 | -34.6 |
| `track.asagi.mid` #3FA4AF | `pane.trackHeaders` #2C3331 | Identity band on a track header and on a mixer strip, asagi | 4.39 | 3.0 | -40.7 |
| `track.asagi.line` #6FD0DC | `pane.well` #111212 | Tag brackets on a lacquer head, asagi | 10.48 | 3.0 | -69.2 |
| `pianoRoll.pitchAuto` #52FFC0 | `pianoRoll.pitchHalo over color.track.asagi.fill` #0E2425 | Pitch curve crossing a note, against its dark halo, asagi | 12.66 | 3.0 | -88.2 |
| `pianoRoll.pitchManual` #FFD27A | `pianoRoll.pitchHalo over color.track.asagi.fill` #0E2425 | Hand-drawn pitch crossing a note, against its dark halo, asagi | 11.37 | 3.0 | -80.8 |
| `selection.edge` #A2C3B5 | `track.asagi.bodySel` #025A62 | Pearl hairline of the selected clip against its body, asagi | 4.17 | 3.0 | -50.0 |
| `track.asagi.mid` #3FA4AF | `surface.overlay` #1D2321 | Identity band of a track in the References popover, asagi | 5.43 | 3.0 | -43.8 |
| `pianoRoll.ghostText` #A5AAA8 | `track.asagi.ghost@mix.ghostBody over color.pane.spot over color.pane.stage.rollNatural` #42534F | Lyric of a ghost note on its body, on the stage under the follow spot (its lightest row), asagi | 3.45 | 3.0 to 4.2 | -40.5 |
| `pianoRoll.ghostText` #A5AAA8 | `track.asagi.ghost@mix.ghostBody over color.pane.stage.rollSharp` #394845 | Lyric of a ghost note on its body, on a sharp row of the stage (its darkest row), asagi | 4.08 | 3.0 to 4.2 | -44.2 |
| `pianoRoll.ghostText` #A5AAA8 | `track.asagi.ghost@mix.ghostBody over color.pane.spot over color.pane.lit.rollNatural` #374643 | Lyric of a ghost note on its body, on the docked tray under the follow spot (its lightest row), asagi | 4.21 | 3.0 to 5.2 | -44.8 |
| `pianoRoll.ghostText` #A5AAA8 | `track.asagi.ghost@mix.ghostBody over color.pane.rollSharp` #2D3937 | Lyric of a ghost note on its body, on a sharp row of the resting tray (its darkest row), asagi | 5.09 | 3.0 to 5.2 | -48.7 |
| `track.asagi.line@mix.ghostEdge over color.track.asagi.ghost@mix.ghostBody over color.pane.stage.rollNatural` #405B59 | `track.asagi.ghost@mix.ghostBody over color.pane.stage.rollNatural` #3A4B47 | Edge of a ghost note against its body (held faint on purpose, so that it is no frame; exempt), asagi | 1.26 | exempt | 0.0 |
| `track.asagi.ghost@mix.ghostBody over color.pane.stage.rollNatural` #3A4B47 | `pane.stage.rollNatural` #2A3731 | Body of a ghost note against the row it lies on, stage (translucent on purpose; exempt), asagi | 1.35 | exempt | 0.0 |
| `track.asagi.ghost@mix.ghostBody over color.pane.lit.rollNatural` #2E3D3A | `pane.lit.rollNatural` #1B2521 | Body of a ghost note against the row it lies on, docked tray (translucent on purpose; exempt), asagi | 1.38 | exempt | 0.0 |
| `track.asagi.ghost@mix.ghostBody over color.pane.lit.rollNatural` #2E3D3A | `track.asagi.ghost@mix.ghostBridge over color.pane.lit.rollNatural` #2B3936 | Body of a ghost note against the bridge of a run without start marks, the approved tone (one small step, held low by CT-01; exempt), asagi | 1.06 | exempt | 0.0 |
| `track.asagi.ghost@mix.ghostBody over color.pane.lit.rollNatural` #2E3D3A | `track.asagi.ghost@mix.ghostBridgeMarked over color.pane.lit.rollNatural` #2C3A37 | Body of a ghost note against the bridge of a run with start marks (a smaller step, so that the marks fit under CT-01; exempt), asagi | 1.04 | exempt | 0.0 |
| `track.asagi.line@mix.ghostEdge over color.track.asagi.ghost@mix.ghostBody over color.pane.stage.rollNatural` #405B59 | `pane.stage.rollNatural` #2A3731 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, stage (a mark one pixel wide, not a frame; exempt), asagi | 1.69 | exempt | -10.4 |
| `track.asagi.line@mix.ghostEdge over color.track.asagi.ghost@mix.ghostBody over color.pane.lit.rollNatural` #364F4D | `pane.lit.rollNatural` #1B2521 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, docked tray (a mark one pixel wide, not a frame; exempt), asagi | 1.79 | exempt | -9.6 |
| `pianoRoll.noteText` #E9EDEB | `track.hai.fill` #5C625F | Lyric on a note, hai | 5.28 | 4.5 | -73.8 |
| `pianoRoll.noteText` #E9EDEB | `track.hai.sel` #656B67 | Lyric on the selected note in a pane without focus, hai | 4.61 | 4.5 | -70.1 |
| `track.hai.plateInk` #1B1E1C | `track.hai.plate` #C9D8CF | Ink on the hero plate: the lyric of the selected note, the name of the selected clip, the pitch curve over the plate, hai | 11.37 | 4.5 | 78.9 |
| `track.hai.plate` #C9D8CF | `track.hai.fill` #5C625F | Hero plate against the note bodies of its track, hai | 4.22 | 3.0 | -59.0 |
| `track.hai.plate` #C9D8CF | `track.hai.bodySel` #4D5250 | Name plate of the selected clip against its body, hai | 5.38 | 3.0 | -65.1 |
| `clip.text` #DCE1DF | `track.hai.body` #424744 | Name on a vocal clip and on the glazed head of its track header and mixer strip, hai | 7.16 | 4.5 | -76.1 |
| `text.secondary` #BDC2C0 | `track.hai.body` #424744 | Tag and voice on a glazed head, hai | 5.25 | 4.5 | -57.4 |
| `track.hai.line` #B9C0BC | `track.hai.body` #424744 | Tag brackets on a glazed head, hai | 5.11 | 3.0 | -55.9 |
| `track.hai.wave` #919693 | `track.hai.body` #424744 | Note thumbnail on a vocal clip, hai | 3.15 | 3.0 to 3.3 | -33.3 |
| `track.hai.waveSel` #9FA5A1 | `track.hai.bodySel` #4D5250 | Note thumbnail on the selected vocal clip, hai | 3.17 | 3.0 to 3.3 | -37.1 |
| `track.hai.waveAudio` #808884 | `track.hai.bodyAudio` #343B38 | Waveform on an audio clip, hai | 3.16 | 3.0 to 3.3 | -30.0 |
| `track.hai.mid` #919894 | `pane.trackView` #1F2B31 | Identity band along a vocal clip, hai | 4.92 | 3.0 | -42.1 |
| `track.hai.waveAudio` #808884 | `pane.trackView` #1F2B31 | Identity band along an audio clip, hai | 3.99 | 3.0 | -34.0 |
| `track.hai.mid` #919894 | `pane.trackHeaders` #2C3331 | Identity band on a track header and on a mixer strip, hai | 4.38 | 3.0 | -40.3 |
| `track.hai.line` #B9C0BC | `pane.well` #111212 | Tag brackets on a lacquer head, hai | 10.12 | 3.0 | -67.0 |
| `pianoRoll.pitchAuto` #52FFC0 | `pianoRoll.pitchHalo over color.track.hai.fill` #1E2221 | Pitch curve crossing a note, against its dark halo, hai | 12.58 | 3.0 | -88.2 |
| `pianoRoll.pitchManual` #FFD27A | `pianoRoll.pitchHalo over color.track.hai.fill` #1E2221 | Hand-drawn pitch crossing a note, against its dark halo, hai | 11.30 | 3.0 | -80.8 |
| `selection.edge` #A2C3B5 | `track.hai.bodySel` #4D5250 | Pearl hairline of the selected clip against its body, hai | 4.17 | 3.0 | -50.5 |
| `track.hai.mid` #919894 | `surface.overlay` #1D2321 | Identity band of a track in the References popover, hai | 5.42 | 3.0 | -43.4 |
| `pianoRoll.ghostText` #A5AAA8 | `track.hai.ghost@mix.ghostBody over color.pane.spot over color.pane.stage.rollNatural` #47524D | Lyric of a ghost note on its body, on the stage under the follow spot (its lightest row), hai | 3.45 | 3.0 to 4.2 | -40.5 |
| `pianoRoll.ghostText` #A5AAA8 | `track.hai.ghost@mix.ghostBody over color.pane.stage.rollSharp` #3E4743 | Lyric of a ghost note on its body, on a sharp row of the stage (its darkest row), hai | 4.08 | 3.0 to 4.2 | -44.2 |
| `pianoRoll.ghostText` #A5AAA8 | `track.hai.ghost@mix.ghostBody over color.pane.spot over color.pane.lit.rollNatural` #3C4541 | Lyric of a ghost note on its body, on the docked tray under the follow spot (its lightest row), hai | 4.21 | 3.0 to 5.2 | -44.9 |
| `pianoRoll.ghostText` #A5AAA8 | `track.hai.ghost@mix.ghostBody over color.pane.rollSharp` #323835 | Lyric of a ghost note on its body, on a sharp row of the resting tray (its darkest row), hai | 5.09 | 3.0 to 5.2 | -48.7 |
| `track.hai.line@mix.ghostEdge over color.track.hai.ghost@mix.ghostBody over color.pane.stage.rollNatural` #4E5853 | `track.hai.ghost@mix.ghostBody over color.pane.stage.rollNatural` #3F4A45 | Edge of a ghost note against its body (held faint on purpose, so that it is no frame; exempt), hai | 1.25 | exempt | 0.0 |
| `track.hai.ghost@mix.ghostBody over color.pane.stage.rollNatural` #3F4A45 | `pane.stage.rollNatural` #2A3731 | Body of a ghost note against the row it lies on, stage (translucent on purpose; exempt), hai | 1.35 | exempt | 0.0 |
| `track.hai.ghost@mix.ghostBody over color.pane.lit.rollNatural` #333C38 | `pane.lit.rollNatural` #1B2521 | Body of a ghost note against the row it lies on, docked tray (translucent on purpose; exempt), hai | 1.38 | exempt | 0.0 |
| `track.hai.ghost@mix.ghostBody over color.pane.lit.rollNatural` #333C38 | `track.hai.ghost@mix.ghostBridge over color.pane.lit.rollNatural` #2F3834 | Body of a ghost note against the bridge of a run without start marks, the approved tone (one small step, held low by CT-01; exempt), hai | 1.06 | exempt | 0.0 |
| `track.hai.ghost@mix.ghostBody over color.pane.lit.rollNatural` #333C38 | `track.hai.ghost@mix.ghostBridgeMarked over color.pane.lit.rollNatural` #303935 | Body of a ghost note against the bridge of a run with start marks (a smaller step, so that the marks fit under CT-01; exempt), hai | 1.05 | exempt | 0.0 |
| `track.hai.line@mix.ghostEdge over color.track.hai.ghost@mix.ghostBody over color.pane.stage.rollNatural` #4E5853 | `pane.stage.rollNatural` #2A3731 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, stage (a mark one pixel wide, not a frame; exempt), hai | 1.68 | exempt | -10.2 |
| `track.hai.line@mix.ghostEdge over color.track.hai.ghost@mix.ghostBody over color.pane.lit.rollNatural` #434C48 | `pane.lit.rollNatural` #1B2521 | Start of a ghost note in a run: its left edge against the free pixel of the row before it, docked tray (a mark one pixel wide, not a frame; exempt), hai | 1.77 | exempt | -9.4 |

428 pairs measured, 0 outside their limits. APCA limits (comfort target CT-06): text at a magnitude of 90 or less, large or bold text 85 or less, primary text 75 or more.

<!-- contrast:end -->

## Appendix B. Measured colour differences

Generated by `tools/contrast.py --write-doc`. Differences are CIEDE2000.

<!-- distinct:begin -->

**Identity colours against the accent lines and against each other** (needs 12)

| Identity colour | Line | Also the lane | To `accent.signal` | To `accent.now` | To `accent.range` | To `accent.manual` | Nearest identity colour |
| --- | --- | --- | ---: | ---: | ---: | ---: | --- |
| `track.hisui` | #94D1B8 | none | 14.1 | 56.1 | 38.2 | 30.0 | `asagi` 14.7 |
| `track.sora` | #7CCBFF | none | 36.9 | 49.5 | 22.5 | 48.5 | `asagi` 13.5 |
| `track.kaki` | #EB8F4D | tension | 53.8 | 32.1 | 46.4 | 20.4 | `akane` 14.2 |
| `track.wakaba` | #BCE472 | breath | 19.5 | 65.5 | 70.9 | 21.7 | `hisui` 20.1 |
| `track.akane` | #FF9480 | none | 62.1 | 17.8 | 36.8 | 28.7 | `kaki` 14.2 |
| `track.ayame` | #DE9CE6 | formant | 49.7 | 16.0 | 14.2 | 51.3 | `hai` 24.7 |
| `track.asagi` | #6FD0DC | loudness | 24.4 | 56.6 | 30.3 | 38.6 | `sora` 13.5 |
| `track.hai` | #B9C0BC | none | 25.4 | 32.5 | 28.5 | 24.8 | `hisui` 16.4 |

**Accent lines against each other** (needs 12)

| Colour | Colour | Difference |
| --- | --- | ---: |
| `accent.signal` #52FFC0 | `accent.now` #FF7EA8 | 76.6 |
| `accent.signal` #52FFC0 | `accent.range` #A794FF | 49.3 |
| `accent.signal` #52FFC0 | `accent.manual` #FFD27A | 36.1 |
| `accent.now` #FF7EA8 | `accent.range` #A794FF | 27.0 |
| `accent.now` #FF7EA8 | `accent.manual` #FFD27A | 45.9 |
| `accent.range` #A794FF | `accent.manual` #FFD27A | 56.1 |

**Neighbouring colours with different jobs** (reported, no threshold; the part "Colours that sit close together" says how each pair is told apart)

| Colour | Colour | Where they can meet | Difference |
| --- | --- | --- | ---: |
| `accent.signalSoft` #7BE2B8 | `accent.signal` #52FFC0 | Mint family: the soft signal (focus mark, position readout, bar of a selected row, ok status, solo) beside the full signal (pitch curve, keyboard focus edge) | 7.7 |
| `accent.structureHigh` #3FA882 | `accent.signalSoft` #7BE2B8 | Jade slider fill beside soft-signal marks | 15.6 |
| `display.ink` #94D1B8 | `accent.signalSoft` #7BE2B8 | Jade ink of live numbers beside the soft signal of the position readout | 6.9 |
| `control.primaryPlate` #46B38C | `accent.structureHigh` #3FA882 | Jade plate of the primary button beside a jade slider fill | 3.2 |
| `track.hisui.mid` #3FA882 | `selection.edge` #A2C3B5 | Band of a hisui clip against the pearl hairline of the selected clip | 16.4 |
| `track.hisui.plate` #AFDFCB | `selection.edge` #A2C3B5 | Hero plate of a hisui clip beside the pearl hairline | 7.3 |
| `meter.low` #44AA85 | `accent.structureHigh` #3FA882 | Lit meter column beside a jade slider fill | 0.8 |
| `status.warning` #FFB347 | `accent.manual` #FFD27A | Amber family: caution status (deep) and hand-drawn pitch (light) | 9.6 |
| `meter.mid` #C29341 | `status.warning` #FFB347 | Amber family: the caution zone of a meter and the caution status | 12.5 |
| `usage.highInk` #AE8B54 | `accent.manual` #FFD27A | Amber family: a hardware reading that is high (the calm amber) and hand-drawn pitch | 20.4 |
| `usage.highInk` #AE8B54 | `status.warning` #FFB347 | Amber family: a hardware reading that is high (the calm amber) and the caution status | 17.6 |
| `status.warning` #FFB347 | `track.kaki.line` #EB8F4D | Caution status beside the kaki identity colour | 13.1 |
| `status.error` #FF6B57 | `track.akane.line` #FF9480 | Error status beside the akane identity colour | 8.8 |
| `status.info` #6CC4FF | `track.sora.line` #7CCBFF | Info status beside the sora identity colour | 2.2 |
| `meter.loudness` #3C9FD0 | `track.sora.line` #7CCBFF | Loudness bar beside the sora identity colour | 12.9 |
| `accent.range` #A794FF | `track.ayame.line` #DE9CE6 | Range accent beside the ayame identity colour | 14.2 |
| `pianoRoll.partBound` #8070D5 | `accent.range` #A794FF | Part boundary (dim violet) and loop range (full violet) | 12.4 |
| `accent.now` #FF7EA8 | `track.akane.line` #FF9480 | Playhead beside the akane identity colour | 17.8 |

8 identity colours, 6 accent pairs and 18 neighbour pairs measured; 0 under the threshold. Self-test of the CIEDE2000 code against published pairs: largest error 0.00004.

<!-- distinct:end -->
