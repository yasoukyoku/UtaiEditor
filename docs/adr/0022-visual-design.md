# ADR-0022: Visual design

- Status: Accepted
- Date: 2026-12-08

## Context

ADR-0016 set up the design system: themes as data, typed tokens, the control kit, the rules for type and icons, the lint and the definition of done for UI. Several points of the look stayed open there: the accent hues, how far the cut corners and the monospace reach, the title bar and the font families. The hues and the reach of the monospace were to be settled with design mock-ups.

The design went through several rounds. A first look was striking but tiring to look at for long. A second answered a measured diagnosis of the first and was comfortable, but lost much of the look that had been liked. Three concepts for a third version followed: a refined form of the first look, a lacquerware look and a stage look. The owner chose a synthesis of them: the lacquerware look as the base, the keyboard and the touch controls of the refined concept with the pitch labels left of the keys, and the follow spot of the stage concept, which lights the phrase of the selected note. The design was reviewed and revised before the owner approved this third version on 2026-12-07, apart from a few points that had been set aside to be looked at later.

After the approval the owner asked for four additions:

- Ghost notes, the notes of other tracks shown as a reference in the piano roll, should show their lyrics and be light and translucent as a whole. A clear outline would make them compete with the track being edited.
- Users should choose whether ghost notes are shown and of which tracks. A track without note content, such as an audio track whose notes have not been extracted, should not be offered.
- The column titled "GPU lane" also lists the CPU, so its title should name hardware in general.
- Wherever the interface shows hardware, it should show how much of that hardware is in use, so that users know how much capacity is left.

The owner also found that the row of live numbers at the top of the main window did not match the rest of the design. The live readings were set in a programmers' monospace. Five faces whose licence allows bundling with the application were compared on a sheet drawn with the design kit, and the owner chose Oxanium on 2026-12-07 after comparing them. Its figures are squared and their corners are cut at 45 degrees, the chamfer the design uses for the primary button, the active tab and the icon set.

The approved design was added to the product repository under `docs/design/`. ADR-0016 still set live readouts in the monospace and listed only Latin, Japanese and Simplified Chinese fonts for bundling, and ADR-0018 item 1 did not list the design among the contents of the repository.

External facts:

- Oxanium 2.000 (copyright 2019 The Oxanium Project Authors) is licensed under the SIL Open Font License 1.1 and reserves no font name. The design uses two of its files, the Medium and the SemiBold cut, 57,788 bytes together.
- The SIL Open Font License 1.1 allows the fonts to be bundled and redistributed with any software, provided each copy contains the copyright notice and the licence. The fonts may not be sold by themselves, and they stay under that licence. The restriction on renaming modified versions applies only to reserved font names.

## Decision

The approved design:

1. `docs/design/` holds the approved visual design: the design document (`design-direction.md`), the design tokens (`tokens.json`), the mockups with their sources and screenshots, and the tools that generate and check them, with the results they record. It is the reference for the look of the product: colours, type, shapes, motion, the visual-comfort targets, the components and the layout of the windows. `tokens.json` is the machine-readable source of its values. Points that the design document lists as open are not settled by it (see Open questions).
2. Ghost notes, the notes of other tracks shown as a reference in the piano roll, carry their lyrics. They are light and translucent as a whole, with at most a faint edge and no outline that stands out against the notes of the track being edited.
3. Whether ghost notes are shown, and of which tracks, is the user's choice. Only tracks with note content are offered; an audio track whose notes have not been extracted from its audio is not listed.
4. The column of the component list that was titled "GPU lane" is a hardware column, because it also lists the CPU. Its values stay the lanes (ADR-0010), and its wording in the three languages is the design's. It says what a component can run on and shows no usage.
5. Beside the places that show the hardware of this computer, the interface shows how much of it is in use: in the hardware panel of the component manager and in the status bars of the main window and of a detached piano roll. The design sets what is shown for each device and how.
6. Every live number on a dark display is set in the display face Oxanium 2.000 (SIL Open Font License 1.1, no reserved font name; owner decision, 2026-12-07). In the approved design these are the transport readout, the position readout of a detached panel, the readings of the mixer strips and of the master, and the usage numbers of the hardware panel. The face never sets words, captions, units (the percent sign alone stays with its number), or Japanese or Chinese text. In the approved design no number typed into a field is set in it; whether positions and times in a field follow the display face is open in ADR-0016. Usage numbers in a status bar or a tooltip are not on a display and use the interface face. The font files are bundled (item 10).
7. The monospace is used only where the approved design keeps it: positions and times in a field, file hashes, and the small numerals of rulers, scales and key names, with the tempo and meter marks of a ruler. Tags, units, versions, sizes, labels, the wordmark and every other number that is not a live reading use the interface face.

Items of earlier ADRs, restated as they now stand. Each supersedes the item it names:

8. Supersedes ADR-0016 item 4. The v2 motifs stay and are applied systematically, in the form the approved design gives them: accents with fixed roles, cut corners, tags between corner brackets, live numeric readouts in the display face (item 6), letter-spaced brand text, kana lyrics in notes. Mute and solo are icons of the icon set, not letters. Cut corners, border weights and elevation are tokens that every component uses. The accent hues and the reach of the cut corners are settled in ADR-0016 items 22 and 23.
9. Supersedes ADR-0016 item 6. Six type sizes, as the approved design sets them: the smallest is 11 px, and Japanese and Chinese text is 13 px or more. Three faces: the display face for live readings (item 6), the monospace only where item 7 allows it, and the interface face for everything else.
10. Supersedes ADR-0016 item 18. Latin, Japanese and Simplified Chinese fonts and the display face of item 6 are bundled, under licences such as OFL, about 10 to 20 MB in total. They are never fetched from the network.
11. Supersedes ADR-0018 item 1. The product repository holds only product code, product tests, user documentation (ja, en, zh), release notes (ja, en, zh), English technical documentation (`docs/dev/`), ADRs (`docs/adr/`, ADR-0021), the approved visual design (`docs/design/`: the design document, the design tokens, the mockups with their sources and screenshots, the tools that generate and check them with the results they record, and the files of the bundled readout font as released, with its licence), licence files, README and SECURITY files, issue forms, and the build, CI and hook configuration (including lock files and the pinned toolchain file) needed to build and check the product. Development notes, design-process notes other than the approved design, work logs, agent configuration and test ledgers are kept outside it. The split holds from the first commit.

## Consequences

Easier:

- The look has one reference. Implementers and reviewers compare a screen with the design document and the mockups, which show every window in three languages, instead of rebuilding the look from rules.
- The values of the theme already exist as data in `tokens.json`, grouped by meaning as ADR-0016 asks.
- The live readings match the rest of the look. The display face adds one or two small files (see Open questions on its cuts), and because it reserves no font name, its files may be subset or converted for the product without a change of name.
- The rule on the contents of the product repository and the repository itself agree again.

Harder:

- Two faces for figures stand side by side: the same tempo or position can appear in the display face in a readout and in the monospace on a ruler or in a field (see Open questions).
- The bundle carries one more font family, whose licence goes into the third-party notices (ADR-0017).
- `docs/design/` is part of the public repository, so the privacy rule of ADR-0018 applies to every file in it, including what its tools write.

Risks and how we watch them:

- The design was drawn and measured in a browser on Windows at a UI scale of 100%, with system fonts standing in for every face except the display face. Type, contrast and comfort numbers have to be measured again with the bundled faces, in the chosen UI toolkit and at the other UI scales; the design document lists these checks as open.
- Whether the display face stays comfortable over long sessions can only be judged in use.

## Alternatives considered

- **Keep the live readouts in the monospace, as ADR-0016 had them.** The readout row, set in a programmers' monospace, was the part of the main window least in its style, and the owner found that the readouts did not match the design. The monospace proposed for bundling is a programmers' face as well.
- **Other display faces.** A condensed grotesque was clear but read as narrow interface text rather than as a display. Monospaces with display character kept the programmers' look, set the colon and the point in full cells, or lacked a semibold cut. A seven-segment face was a novelty that tires the eye and lacked signs. A squared condensed face had no figures of equal width, so a readout would shift when a figure changes. Four more faces were looked up but not compared, because no release could be found for them at the time; not comparing them is not a rejection.
- **Record the approved design only in `docs/design/`.** ADR-0016 and ADR-0018 would keep contradicting it, and the ADRs are where contributors look for the current rule (ADR-0021).
- **Replace ADR-0016 as a whole.** Most of its items (themes, controls, input, canvas, lint, i18n) are unchanged. Superseding single items (ADR-0021 item 15) keeps them where they are.

## Open questions

- The points that the design document keeps open are listed there (`docs/design/design-direction.md`, sections 16, 17 and 19).
- Which cuts of the display face are bundled (item 10): the Medium and the SemiBold, as the approved design uses them, or the SemiBold alone.
- The font families of the interface and of the monospace, whether positions in fields or the marks of a ruler follow the display face, the title bar on macOS, the icon style and the themes are open in ADR-0016.
- Extracting notes from audio, which makes an audio track eligible as a reference (item 3), is open in ADR-0004. How a track keeps notes extracted from its audio, and where the choice of reference tracks is stored, are open in ADR-0007.
- Which process samples the hardware usage of item 5, and where the numbers come from, is open in ADR-0010.
