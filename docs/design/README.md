# Visual design: Hisui Nuri

The visual design of UtaiEditor: a jade lacquerware look with ivory touch controls, dark displays with jade ink for live numbers, Japanese corner brackets and angular shapes. The owner approved it on 2026-12-07 after three earlier versions; [design-direction.md](design-direction.md) explains every decision, including the measured visual-comfort targets that came out of the earlier versions.

## Contents

| Path | What it is |
| --- | --- |
| `design-direction.md` | The design document: concept, colour, type, shape, motion, visual comfort, components, layout, open questions |
| `tokens.json` | The theme as data, grouped by meaning |
| `src/` | Hand-written component styles and the icon set; they read only generated variables |
| `mockups/` | Static pages (main window, detached piano roll, component manager, mixer) and the generated `kit.css` and `kit.data.js`; open a page with `?lang=en`, `?lang=ja` or `?lang=zh` |
| `fonts/` | Oxanium 2.000, the display face of the live readouts, unchanged from its release, with its licence (SIL Open Font License 1.1) and font log |
| `shots/` | The 24 page screenshots (four pages, three languages, 1600x1000 and 1280x800) and `manifest.json` with the hashes of every screenshot |
| `tools/` | Generators and checks, Python standard library only |
| `contrast.json`, `comfort.json` | Measured contrast pairs and comfort-lint results, written by the tools |
| `index.html` | Links to the pages and the screenshots |

Not kept in the repository, because the tools regenerate them: the state screenshots (`shots/states/`) and the font candidate sheet. `tools/shoot.py` renders the pages and states with headless Microsoft Edge; its browser profile and working folder exist only while it runs.

## Status and limits

- Apart from the readout face, the mockups use system fonts as stand-ins for the faces proposed for bundling. Type, contrast and comfort numbers have to be measured again with the bundled faces.
- One sample project drives every page; the sample names, hardware and sources in it are placeholders.
- The Japanese and Chinese strings have not been reviewed by a native speaker yet.

## Licences

The design files follow the licence of this repository. The Oxanium font files are under the SIL Open Font License 1.1 (`fonts/Oxanium-OFL.txt`).
