# ADR-0009: UTAU support

- Status: Accepted
- Owner review: 2026-12-07, item 17 confirmed
- Date: 2026-12-06

## Context

UTAU is the first complete backend. The project order is UTAU first, then RVC and SoVITS. DiffSinger comes later as one more optional backend. The first complete vertical slice of the product goes from note and lyric editing through auto pitch and the UTAU engine to mixing and export.

UTAU rendering rests on contracts that are older than this project (facts as of 2026-12):

- Voicebanks: oto.ini lines are `wav=alias,offset,consonant,cutoff,preutter,overlap`. Text files default to CP932. oto.ini can declare its own encoding with `#Charset:`, and OpenUtau's character.yaml has `text_file_encoding`. prefix.map and subbanks map pitch and voice colour to alias prefixes and suffixes.
- Resampler call: exactly 13 positional arguments in a fixed order, `in.wav out.wav tone velocity flags offset length consonant cutoff volume modulation !tempo pitchbend`. Three independent implementations agree on the order.
- Pitch: integer cents relative to the note's tone, one point every 5 ticks, each point a 12-bit value written as two base64 characters, with `#n#` run-length compression for repeats.
- The wavtool has its own argument list, including an envelope.
- Classic rendering starts at least one process per note. On a test machine a trivial process took about 15 ms to start sequentially and about 3.7 ms per start when 8 ran in parallel, before any resampler work.
- Many resamplers write feature caches next to the sample wavs (.frq, .llsm, .sc.npz and others). OpenUtau also copies feature files back into the voicebank folder.
- OpenUtau ships a built-in resampler (worldline). That shows basic UTAU rendering needs no third-party executable. Third-party executables serve users who want the engines they know.
- OpenUtau ignores resampler exit codes and treats any existing output file as success. When an external wavtool produces no output, OpenUtau returns empty audio and reports no error.
- On OpenUtau's external-wavtool path, UST flags reach a batch file, so a `Flags=` value from a downloaded file is a command-injection vector. OpenUtau's escaping does not cover every metacharacter.
- Quirks: OpenUtau multiplies the `t` flag by 10 unless the UST's `Tool2` names one of four tools (resampler, doppeltler, f2resamp, moresampler), and drops any flags written after `t`. Invalid note names in prefix.map are silently ignored. USTX 0.10 was set on 2026-09-26, and OpenUtau refuses files with a newer version.
- Resamplers that decode their arguments in the ANSI code page fail on non-ASCII paths (OpenUtau issue #1392; the cause is inferred).
- Smart App Control can now be turned back on without reinstalling Windows. It may block unsigned resamplers (inferred, not tested). Antivirus interference with file access is common in the field.

Licences of candidates for bundling:

- MIT or BSD: straycat-rs, ESPER-Utau, OpenUtau (MIT, including worldline; the third-party sources bundled with worldline were not checked), WORLD.
- Apache-2.0: hifisampler, which uses an ONNX model by default.
- MPL-2.0: kuresampler. Only its own files must be published.
- GPL-3.0: macres, world4utau, and the tn_fnds forks. No licence was found for the original tn_fnds.
- Most other popular resamplers (for example moresampler and TIPS) are closed freeware with no redistribution permission.

Lessons from UTAI (v1): its shipped UI had no UTAU rendering and parsed UST files with a YAML parser. Its training script read oto.ini as JIS Shift_JIS with errors ignored, which silently corrupts CP932-only characters.

Lessons from UtaiSynthesizer (v2): its UST import kept only lyric, note number, length and the first tempo. It ignored UST 2.0 `Delta` and `Duration` and most per-note fields. Its USTX import kept the first tempo and meter, the notes, pitch points, vibrato and the pitd curve. It dropped expressions, phoneme overrides, other curves, singer and renderer settings, and every tempo and meter after the first. It wrote USTX 0.6, relying on OpenUtau's upgrade path. v2 also measured that 31% of X-SAMPA aliases and 38% of VCCV aliases are ordinary English dictionary words, so alias resolution must never fall back to a dictionary.

## Decision

### Scope of the first release

1. The first release has both a built-in resampler and a bridge to external resamplers.
2. The built-in resampler works out of the box, is licence-clean and aims at a clean first-party sound. It follows the WORLD family, straycat-rs or hifisampler route; the choice is open.
3. The built-in resampler and the built-in wavtool run in the `utau` worker process (ADR-0002).
4. The external bridge lets users keep their own resamplers and wavtools, such as moresampler or TIPS.
5. No voicebank is bundled for now. The project has none it may redistribute; this is revisited when one exists.

### External bridge

6. Each external resampler or wavtool runs as its own process, one per note, inside the guardian's Job Object (ADR-0002).
7. Each such process has a timeout.
8. Every failure is reported: spawn failure, non-zero exit code, timeout, and a missing or unreadable output file. Spawn failures carry the OS error code, so a block by antivirus or Smart App Control can be told apart from a crash (ADR-0013).
9. A failed job never becomes silence and is never cached as a success. This differs on purpose from OpenUtau.
10. Resamplers are called with the fixed 13-argument list. Pitch is sent as 12-bit cents in base64 with `#n#` run-length compression, one point every 5 ticks.
11. External resamplers and wavtools only ever receive staged copies of their inputs, under `staging-ascii` in the data root (ADR-0014). They never receive a path inside a voicebank folder, because many of them write feature files next to their input. Feature files they produce are kept in our cache and are never copied back into the voicebank folder.

### Files and caches

12. Feature caches are never written into voicebank folders. All of them live in our own cache (ADR-0014).
13. Cache keys hash every input that affects the output, as ADR-0005 requires. For UTAU this includes the resampler and the source sample, not only their paths. OpenUtau keys on names and paths, so a replaced binary or an edited sample gives stale audio (inferred from its hash inputs; its 7-day cache cleanup limits this but does not prevent it).
14. Native resampler and wavtool binaries never arrive through voicebank import (ADR-0012). They enter only through the plugin trust flow (ADR-0036 item 1).
14a. An external resampler or wavtool that the user already has is used in place. ADR-0036 says when the user is asked, how the file is checked, and what a score or a project that names it can do. (settled on 2026-12-25)

### Score files

15. UtaiEditor reads UST and USTX.
16. It writes USTX no newer than 0.10, so that OpenUtau can open the files. It also writes UST, under the export policy of ADR-0007.
17. Imports keep all tempo and meter changes (ADR-0007). UST and USTX export of tempo and meter changes follows the export policy of ADR-0007.
18. Known quirks are handled explicitly and never silently:
    - `#Charset:` in oto.ini is honoured.
    - On import, the unit of the `t` flag is resolved per resampler (mechanism open, see Open questions), and the chosen unit is shown to the user. It is never assumed silently. Flags written after `t` are not dropped silently.
    - Invalid note names in prefix.map are reported, not ignored.

### Pipeline adaptation

19. The pitch curve is sampled every 5 ticks, as in OpenUtau's classic renderer (ADR-0005).
20. Pitch is defined in the pre-utterance region too.
21. Regions that oto marks as aperiodic consonant are not pitch-shifted.

### Bundling

22. Bundled resampler code must be licence-clean. Cleared now: MIT or BSD code (straycat-rs, ESPER-Utau, OpenUtau, WORLD) and Apache-2.0 code (hifisampler). MPL-2.0 and GPL-3.0 are open (see Open questions). Model weights are judged separately. Non-commercial weights are linked, not bundled (ADR-0004 item 8).
23. Closed freeware without a redistribution permission is never bundled. Users bring their own copy.

## Consequences

Easier:

- UTAU works out of the box with no third-party executable, on every OS. A community macOS port gets the built-in engine for free.
- The built-in path starts no process per note, so it avoids the per-note spawn cost and the antivirus and Smart App Control exposure of external executables.
- Users who rely on moresampler, TIPS or similar keep their sound through the bridge.
- Failures are visible. A crashed or blocked resampler shows up as a typed error on one note, not as a silent gap.
- Voicebank folders stay untouched, which matters on read-only and antivirus-protected locations.
- The auto-pitch stage feeds UTAU and AI backends with the same curve, so the same track can be compared across backends.

Harder:

- The built-in resampler will not match UTAU-era resamplers byte for byte. Users who tuned flags for one engine will hear differences.
- External executables need staging copies of samples, which costs disk space and copy time.
- Per-note processes on Windows cost about 15 ms each before any work. Caching and parallelism must keep renders usable.
- Flag semantics differ between resamplers, so imports need per-resampler knowledge.
- Writing USTX 0.10, as the export policy of ADR-0007 does, ties our exporter to OpenUtau's format, which keeps changing; each new version needs a review.

Risks and how we watch them:

- Licences: a resampler linked into our code, or redistributed freeware, would breach its terms. The release check lists every bundled resampler with its licence (ADR-0017).
- Stale or wrong audio from external tools: validate output files, check exit codes, and test with a deliberately crashing and a deliberately silent fake resampler.
- Encoding: test oto.ini, prefix.map and UST files in CP932, UTF-8 and with `#Charset:` declarations, including CP932-only characters.

## Alternatives considered

- Built-in resampler only. UTAU users rely on moresampler, TIPS and others; dropping them would cut the community off.
- External resamplers only, as classic UTAU does. Spawn cost, antivirus and Smart App Control risk, no redistribution rights for most binaries, and mostly Windows-only. Nothing would work out of the box.
- Running the built-in resampler inside core or the UI process, as OpenUtau runs worldline in its main process. A native fault would end the application (ADR-0002).
- Copying OpenUtau's failure handling. Ignored exit codes and silent empty output break the rule that nothing may vanish silently.
- Writing feature caches into voicebank folders, as UTAU and OpenUtau do. The owner ruled this out.
- Writing an older USTX version, as v2 did with 0.6. That relies on OpenUtau's upgrade path. A version newer than 0.10 would be refused. Not chosen in the export policy of ADR-0007.
- Delegating rendering to OpenUtau through a USTX round trip. That is not UTAU support inside the editor, and the round trip loses data.

## Open questions

- The route for the built-in resampler: WORLD family, straycat-rs or hifisampler. hifisampler's code is Apache-2.0, but the licence of its default model weights was not verified, and the openvpi PC-NSF-HiFiGAN weights are CC BY-NC-SA 4.0 (non-commercial). This must be checked before that route is chosen. If an ONNX-based resampler such as hifisampler is chosen, it either runs in an `infer-<lane>` worker (ADR-0002, ADR-0010), or the `utau` worker follows the lane rules of ADR-0010: one lane per process (item 10), DLL search restricted to the lane's private directories and System32 (item 9), a device mask set from the device registry (item 3) and capability verdicts (item 4).
- Pitch values outside the 12-bit range (-2048 to 2047 cents relative to the tone) wrap around in OpenUtau. Whether we clamp them or report them is not decided.
- Whether the bridge starts executables directly with an argument list and no batch file. The UTAU research recommends this; it removes the flag-injection and code-page problems.
- Per-resampler manifests for flag semantics (including the unit of the `t` flag), declared feature files and expressions, and whether to stay compatible with OpenUtau's resampler manifest.
- Which UST and USTX fields are imported, for example UST 2.0 `Delta` and `Duration`, PreUtterance, VoiceOverlap, Flags, envelopes, pitch modes and USTX expressions.
- Default parallelism and timeout values for external processes (OpenUtau defaults to 2 render threads).
- An opt-in persistent server mode for neural resamplers, so a model loads once instead of once per note.
- Whether a failed external resampler may fall back to the built-in engine, and if so how that fallback is shown.
- Whether GPL-3.0 resamplers (macres, world4utau, the tn_fnds forks) may be bundled with the GPL-3.0-or-later application code (ADR-0017), and how to ship kuresampler (MPL-2.0). For each GPL-3.0 resampler, whether its licence is GPL-3.0-only or GPL-3.0-or-later is not recorded and must be checked: a binary that includes GPL-3.0-only code can be distributed only under GPL-3.0, as ADR-0017 item 10 shows for ASIO. Also open: whether shipping them as separate executables, started through the bridge, keeps the release GPL-3.0-or-later; the research suggested a separate optional download with source.
- What the user confirms before an external resampler or wavtool is installed as a component. It is part of the trust policy, which ADR-0004 owns; for one that is used in place, item 14a holds.
- If external resamplers and wavtools get a nested job of their own (open in ADR-0002), whether that job sets JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION. ADR-0027 owns the error mode and the job limits that concern crashes, and keeps this open.
- Voicebank archive extraction: path traversal checks and the code page of file names in zip archives (ADR-0012, ADR-0014).
- Lyric-to-alias rules for CV, VCV, CVVC and VCCV banks (ADR-0005).
- A Wine bridge for Windows resamplers in a community macOS port.
