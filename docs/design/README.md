# Visual design: Hisui Nuri

The visual design of UtaiEditor: a jade lacquerware look with ivory touch controls, dark displays with jade ink for live numbers, Japanese corner brackets and angular shapes. The owner approved version 3 on 2026-12-07, after version 1, version 2 and three concept explorations. The four additions the owner asked for after the approval are built on it, and the display face of the live readouts, Oxanium, is the one the owner chose. [design-direction.md](design-direction.md) explains every decision, including the measured visual-comfort targets that came out of the earlier versions.

## Contents

| Path | What it is |
| --- | --- |
| `design-direction.md` | The design document: concept, colour, type, shape, motion, visual comfort, components, layout, open questions |
| `tokens.json` | The theme as data, grouped by meaning |
| `src/` | Hand-written component styles and the icon set; they read only generated variables |
| `mockups/` | Static pages (main window, detached piano roll, component manager, mixer) and the generated `kit.css` and `kit.data.js`; open a page with `?lang=en`, `?lang=ja` or `?lang=zh` |
| `fonts/` | Oxanium 2.000, the display face of the live readouts, unchanged from its release, with its licence (SIL Open Font License 1.1) and font log |
| `shots/` | The 24 page screenshots (four pages, three languages, 1600x1000 and 1280x800) and `manifest.json` with the hashes of every screenshot |
| `tools/` | Generators and checks: Python scripts on the standard library only, and one page probe in JavaScript (`comfort_probe.js`) |
| `contrast.json`, `comfort.json` | Measured contrast pairs and comfort-lint results, written by the tools |
| `index.html` | Links to the pages and the screenshots |

Not kept in the repository: the state screenshots (`shots/states/`), which the tools regenerate, and the record of the display-face candidates (the candidate sheet with its crops, the list of the candidates with their releases, files and hashes, and the candidate font files), which is kept outside the repository; `tools/font_sheet.py` needs that record and can not run without it. `tools/shoot.py` renders the pages and states with headless Microsoft Edge; its browser profile and working folder exist only while it runs.

## Status and limits

- Apart from the readout face, the mockups use system fonts as stand-ins for the faces proposed for bundling. Type, contrast and comfort numbers have to be measured again with the bundled faces.
- One sample project drives every page; the sample names, hardware and sources in it are placeholders.
- The Japanese and Chinese strings have not been reviewed by a native speaker yet.

## Licences

The code of this folder is application code, licensed GPL-3.0-or-later (ADR-0017, item 1): the tools (`tools/*.py` and `tools/comfort_probe.js`), the pages (`index.html` and `mockups/*.html`), the scripts (`mockups/*.js`) and the style sheets (`src/*.css` and the generated `mockups/kit.css`). The licence of the other files of this folder (the documents, the tokens, the icon set, the measured results, the screenshots and their manifest) is open: ADR-0017 leaves the licence of non-code assets to an open question. Whether the interface strings in three languages inside the pages count as translations, which that open question covers, is not settled. The Oxanium font files keep their own licence, the SIL Open Font License 1.1 (`fonts/Oxanium-OFL.txt`). Where the mockups show a licence for the theme or the interface languages, it is sample data (design-direction.md, "About the sample data").
