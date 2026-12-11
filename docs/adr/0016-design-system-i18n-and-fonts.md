# ADR-0016: Design system, i18n and fonts

- Status: Accepted; items 4, 6 and 18 superseded by ADR-0022; item 14 superseded by ADR-0023
- Date: 2026-12-06

## Context

UtaiEditor should look like an instrument with the character of Japanese singing-synth editors. It must read correctly in Japanese, English and Simplified Chinese, and it must stay consistent while many screens and components are added. UtaiSynthesizer (v2) had the character but not a system that kept it.

What gave v2 its character:

- a dark navy ground with three accents in fixed roles: teal for selection and active state, purple for secondary items and part bounds, pink for the playhead and unsaved marks;
- cut corners on confirm dialogs;
- letter-spaced mono brand text, bracket-letter badges such as `[R]` and `[S]`, and hardware-style numeric readouts;
- pixel-style icons and kana lyrics inside piano-roll notes.

What weakened it:

- No Japanese typography. The font stack was a Latin face followed by a Simplified Chinese face, and the page language was fixed to Simplified Chinese. Kana and kanji most likely rendered with Chinese glyph forms (inferred).
- 20 native drop-downs, although native controls were banned.
- Four icon styles side by side, a text "X" as close button, and reds that did not match each other.
- 13 font sizes, labels down to 7 to 9 px, and mono type used almost everywhere.
- Two title bars: the OS caption and a second bar drawn by the app.

The token file did not hold. 16 tokens were defined and never used, 9 were used and never defined, more than a hundred colour literals sat in CSS and TS, and canvases got colours in three different ways (copied constants, a style read on every frame, and a separate table).

Interaction defects in v2: Shift+wheel scrolled vertically in the track view and horizontally in the piano roll. Tooltips advertised tool keys 1 to 4 that had no handler. The static canvas cache of the track view was keyed by scroll position, so every scroll frame redrew it.

i18n in v2 ran three and a half systems in parallel: a JSON catalogue, a private table in the settings page, inline trilingual objects, and scattered ternaries. Only the catalogue had a parity test. 153 shipped runtime strings outside these tables contained Chinese. A converter showed its raw Chinese stderr to users, a training worker sent Chinese progress text through its protocol, and some Rust panic messages were Chinese. One part worked well: Rust returned stable error codes, the UI mapped them to three languages, and a parity test checked keys, placeholders and code closure.

UI rules set by the owner during v2, still in force: a retro, angular look with radii of 0 to 2 px and no pill buttons; no native controls, scrollbars and sliders included; no colour emoji, while stylised monochrome icons are fine; UI design is part of the definition of done of every feature. Everything that is not a log line goes through i18n. Logs and hard-coded text are English.

Owner decisions of 2026-12-06:

- The default UI language follows the OS. Any OS language other than Japanese, Chinese or English falls back to English.
- Latin, Japanese and Simplified Chinese fonts ship with the app (about 10 to 20 MB).
- The icon from UtaiSynthesizer (v2) may serve as a colour reference; it need not be copied exactly. Colours sampled from it are a green-tinted charcoal ground (`#1D2422`), a deep jade ring (`#287057`), a bright mint accent arc (`#52FFC0`) and white notes (`#FFFFFF`). They are a reference for design work, not a constraint.
- Nothing the product depends on may change its version by itself (ADR-0019). In v2 all audio ran inside the web view, whose engine updated itself under the app. The implementation adopted with this decision, which the owner may still overrule: all audio is native, UI code uses no browser audio or media-decoding APIs, and a check rule enforces this (ADR-0008).

External facts:

- Fluent Syntax 1.0 was released in 2019 and has been frozen since. It has a Rust implementation (fluent-bundle 0.16.0, Apache-2.0 OR MIT). None of the five Fluent packages we pin had a release in the 365 days to 2026-12-06.
- Unicode MessageFormat 2.0 became stable in CLDR 47 (2025-03). At first only :string, :number and :integer were stable. Intl.MessageFormat, the browser API for it, is a TC39 Stage 1 proposal with no shipping engine. Rust support for MessageFormat 2 through ICU4X is unverified, and a crates.io search found no mature MessageFormat 2 crate.
- Japanese and Chinese have a single plural category, so plural rules do not decide between the two formats; one catalogue shared by Rust, components and UI does.
- Canvas `lang` works in Chrome 136 and Firefox 151; in WebKit the fix is listed as preview.
- ESLint's no-restricted-globals rule can also catch access through `window`, `self` and `globalThis` (its checkGlobalObject option). The CSP directive `media-src` governs audio and video elements but not Web Audio, so a policy alone does not stop sound from UI code.

## Decision

Themes and tokens:

1. A theme is data only: JSON colour, font and size tokens, validated against a schema. A theme cannot contain CSS.
2. Tokens have one typed source. It generates the CSS variables and the canvas palette. The palette is resolved once when the theme changes; renderers never read styles per frame.
3. Tokens are grouped by meaning: surface levels, text, accent, status, track and parameter-lane colours, shape (radii, cut corners, border weights), elevation and layering, and motion. Every component uses them. A light or high-contrast theme is then one more data file.
4. The v2 motifs stay and are applied systematically: accents with fixed roles, cut corners, bracket-letter badges, mono numeric readouts, letter-spaced brand text, kana lyrics in notes. Cut corners, border weights and elevation are tokens that every component uses. The exact hues are open (see Open questions); the icon colours above are a reference. (superseded by ADR-0022)

Controls, type and icons:

5. The control kit comes before any screen: drop-down, number field with drag-to-adjust, checkbox, toggle, slider, fader, scrollbar, tabs, popover, context menu, tooltip, dialog and floating panel. Native form controls are not used. Scrollbars and sliders are drawn by the app.
6. About six type sizes, the smallest 10 to 11 px. As the starting rule, mono type is used only for numbers, readouts and badges, plus the brand text kept from v2 (see Open questions). (superseded by ADR-0022)
7. One angular SVG icon set, drawn in the style of the snap-toggle icons the owner approved in v2. No colour emoji.
8. Radii 0 to 2 px. No pill buttons.
9. One title bar.

9a. On Windows the one title bar is a custom bar drawn by the app in place of the OS caption. It holds the brand mark and the wordmark, the menu, the document name and the window controls. A detached panel window has a slim bar of the same kind without a menu. This is the form that the approved visual design of ADR-0022 draws. Drawing it on Windows 10 and 11 depends on the shell that the bake-off of ADR-0015 item 11 chooses. (settled on 2026-12-08)

Input:

10. One input map is shared by all timeline views. Wheel and modifier keys mean the same in every view, and users can rebind them.
11. One command registry holds every shortcut. Tooltips and menus show bindings generated from it. A test checks that every displayed binding has a handler.

Canvas:

12. Static content is cached in tiles in world coordinates. Scrolling only translates existing bitmaps.
13. The piano roll draws in layers: grid, notes, pitch, overlay. Moving the playhead does not redraw notes.

Lint, enforced in CI from the first commit:

14. CI rejects colour literals outside the token source, undefined CSS variables, native form controls outside the control kit, and Han or kana characters in source strings outside tests and language data. The Han and kana check covers TS, Rust and Python, including panic and assert messages. CI also rejects browser audio, media and speech APIs in UI code. This implements the rule of ADR-0008 that the UI makes no sound and all audio is native. The rule set is listed in `docs/dev/ui-audio-lint.md`. It includes: no-restricted-globals with checkGlobalObject; member and createElement selectors; react/forbid-elements; string-literal media tags; import and package denylists; worker sources; the HTML and CSP checks; and bundle asset checks. A runtime tripwire in every window and worker (`docs/dev/ui-audio-lint.md` rule 11) and the shell's muting and audio-state guard (ADR-0015 item 12, ADR-0013 item 4b) back these rules for code that lint cannot see. The same document lists the related UI checks for the audio clock source, window pop-outs, browser storage and IME-safe Enter (ADR-0008, ADR-0015), and dependency checks owned by ADR-0019 (rules 7 and 14) and ADR-0020 (rule 13). (superseded by ADR-0023)

i18n:

15. Core, components, scripts and UI share one message catalogue, in Fluent (Rust: fluent-bundle and fluent; UI: @fluent/bundle, @fluent/syntax and @fluent/langneg), pinned exactly as recorded in ADR-0019. Keys are typed. CI checks that ja, en and zh have the same keys, the same placeholders and a text for every error code (ADR-0013).
16. Processes pass user-facing messages only as `{code, params, englishDetail}`, the wire format of ADR-0003. Codes come from the error-code table of ADR-0013. Raw third-party stderr goes to the logs, never to the user (ADR-0013). Data identifiers never use translated strings.
17. The default UI language follows the OS, with English as the fallback outside ja, zh and en.

Fonts:

18. Latin, Japanese and Simplified Chinese fonts are bundled, under licences such as OFL, about 10 to 20 MB in total. They are never fetched from the network. (superseded by ADR-0022)
19. The UI selects its font stack with `:lang()` from the UI language, and the document `lang` follows the UI language.
20. Lyrics use the glyphs of their own language, per note, independent of the UI language, in the DOM and on the canvas.

Definition of done for UI:

21. A screen is done only after screenshots in all three languages are checked: all information present, no broken wrapping or truncation, and a sound appearance. A native control, an emoji, a colour that bypasses the tokens or a radius above the limit means the screen is not done. The check is a checklist plus a screenshot comparison script, not memory.

Settled with the approved visual design (ADR-0022):

22. The accent hues are derived from the icon reference: jade for structure and mint for the live signal. Pink marks the playhead, as in v2, and violet marks ranges and part boundaries. The exact hues and all their roles are those of the approved visual design. (settled on 2026-12-08)
23. Cut corners mark rank and stay rare: the one primary action of a window, the active tab, notices, stage slots, and dialogs and floating panels. Their sizes are those of the approved visual design. (settled on 2026-12-08)

## Consequences

Easier:

- A new theme costs only data. User themes cannot break the layout or make network requests, because they contain no CSS.
- Drift is caught by lint, not by reviewers remembering rules.
- Translators work in one catalogue. A missing translation fails CI instead of shipping.
- A Japanese UI on a Chinese OS, and the reverse, shows the right glyph forms, because the fonts ship with the app.
- Every binding shown in the UI is a binding that works.

Harder:

- Building the control kit first delays the first visible screens.
- The Han and kana lint needs an allow-list for tests and language data (phoneme tables, dictionaries, sample lyrics). The list must stay narrow, or the check loses its value.
- Every user-visible failure needs an error code up front, in components and Python workers as well (ADR-0013).
- The fonts add about 10 to 20 MB, and their licences go into the third-party notices (ADR-0017).
- Three-language screenshot checks add work to every screen.

Risks and how we watch them:

- Per-language Han glyphs on a canvas depend on engine support for canvas `lang`. Chromium has it; WebKit lists it as preview. The bake-off gate in ADR-0015 checks it on Windows; a Mac port must check it again.
- Text length differs between languages and can break dense layouts such as track headers. The screenshot criterion is there to catch this.
- A narrow theme schema may not cover what users want to change. See Open questions.
- None of the five Fluent packages we pin has had a release in the last 365 days. This is a maintenance risk, not a stability risk: Fluent Syntax 1.0 itself is frozen. A defect in a library would have to be fixed by us or upstream.
- Lint cannot see dynamic API access, component-contributed web UI (if it is ever allowed; open in ADR-0004, see ADR-0015 item 13) or the shell's own beeps. The tripwire of `docs/dev/ui-audio-lint.md` rule 11 covers dynamic API access. The shell rules of ADR-0015 item 12 (muting, the audio-state guard, silent notifications and handled Alt keys) cover component web UI and the shell's own beeps. The UI-silence bake-off gate of ADR-0015 checks them.

## Alternatives considered

- **Themes as raw CSS.** Flexible, but a theme could break the layout and fetch resources.
- **Keeping a hand-written CSS token file as in v2.** It drifted: unused tokens, undefined tokens, literals in code, three colour paths for canvases.
- **System fonts only.** A Japanese UI on a Chinese OS would show Chinese glyph forms, and the Japanese style would not hold. The owner chose bundled fonts.
- **A fixed default language** (Chinese as in v2, or Japanese to match the style). The owner chose to follow the OS.
- **Several i18n mechanisms, or a catalogue only the frontend can read.** v2 showed that parallel mechanisms escape the parity test. Core, components and scripts need the same catalogue as the UI.
- **MessageFormat 2 instead of Fluent.** Intl.MessageFormat is a TC39 Stage 1 proposal with no shipping engine, and no mature Rust MessageFormat 2 implementation was found. The Rust side would need young or self-written code, against the rule that dependencies are stable and pinnable (ADR-0019).
- **Input handling per view.** v2 showed the same gesture doing opposite things in two editors.
- **Styling native controls where the engine allows it.** The owner bans native controls, and in v2 WebView2 could not style the thumb of a range input.
- **Mono type everywhere for a hardware look.** Hard to read, and it reads as a developer tool rather than an instrument.

## Open questions

- Icon look: pixel-like or smooth vector. Both are delivered as SVG.
- Whether light or high-contrast themes ship, and when.
- The default wheel direction in timeline views (horizontal or vertical).
- Title bar on macOS. The approved design follows the Windows form of item 9a and does not draw the Mac layout (window controls on the left, the system menu bar).
- What user themes may change: colours only, or also fonts, sizes and radii, and whether the radius limit binds user themes.
- Which font families are bundled for Latin, Japanese and Simplified Chinese text, and which family sets the monospace. The approved design proposes the IBM Plex families, with Noto Sans JP and SC and a Latin companion as the alternative, and draws its mockups with system fonts as stand-ins. The display face of the live readouts is settled in ADR-0022, and which of its cuts are bundled is open there.
- Whether positions and times in fields, or the marks of a ruler at a size where the display face holds, move from the monospace to the display face. The rest of the reach of the monospace and of the display face is settled in ADR-0022.
- Whether a Traditional Chinese OS locale maps to the Simplified Chinese UI or falls back to English.
