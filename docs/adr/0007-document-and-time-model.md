# ADR-0007: Document and time model

- Status: Accepted
- Owner review: 2026-12-07, items 16, 19, 23-29 and 31 confirmed; item 30 amended by the owner
- Date: 2026-12-06

## Context

UtaiEditor edits a document of tracks, parts, notes, lyrics, parameter curves, effect chains and per-track engine settings. Several backends turn it into audio (UTAU first, AI chains later). The document must survive a UI crash and a core restart (ADR-0002). Scripts must be able to change it (ADR-0006). It must exchange data with UTAU, OpenUtau and MIDI tools.

Lessons from UTAI (v1):

- Identity was positional. Selected notes were addressed by part index and note index. After a drag re-sorted the notes, later mouse moves acted on a different note.
- Undo took a deep copy of the whole project on every mouse move of a drag. One gesture could flush the 50-step history.
- Effects and per-track engine settings lived outside the undo snapshot, in maps keyed by track index. Deleting or reordering a track made settings jump to a neighbouring track. Undoing a track deletion left the effects shifted.
- Playback and export used different mixers, and export honoured only the first tempo.

Lessons from UtaiSynthesizer (v2):

- The front-end store was the only document model. The native side did file I/O without knowing the schema.
- Undo used snapshots (depth 200). A string signature of the whole project was rebuilt on every change outside a gesture transaction.
- Autosave wrote a JSON envelope every 1.5 s on the UI thread: 17.5 MB for an eight-lane project and a long task of about 200 ms. The native write did no fsync, and failures were swallowed.
- The project format wrote a version number that nothing read. A semantic change to one field silently altered old projects.
- Waveform peaks were stored inline in the document and bloated every autosave pass.
- Time was 480 ticks per quarter note with one global tempo and one meter. UST, USTX and MIDI imports dropped every tempo and meter change after the first. v2 had ruled out tempo maps for good; this project reverses that.
- The audio engine ran at the output device's mix rate. The engine rate therefore changed from machine to machine and was not a property of the project.
- Track type was inferred from content: a track with notes was treated as a vocal track. Adding a second note-track kind forced extra scan gates in many places.
- With several panels visible at once, undo and delete had to be routed by the focused pane instead of by which component was mounted.

External formats (as of 2026-12):

- UTAU (UST), OpenUtau (USTX) and common MIDI files use 480 ticks per quarter note.
- MIDI carries tempo and meter as Set Tempo and Time Signature meta events.
- USTX has had a tempo list and a time-signature list since version 0.6. Meter changes are recorded per bar. The newest USTX version is 0.10 (set 2026-09-26). OpenUtau refuses files with a newer version (ADR-0009).
- UST has no time-signature field. A tempo can only be attached to a note (`Tempo=`). One UST file holds one track.
- OpenUtau's documentation says that the lyric `+` extends the previous lyric over the following note. No source was found on whether classic UTAU accepts `+`.

## Decision

### Identity and state

1. Tracks, parts, notes, effects and plugin instances have stable UUIDs. Identity never comes from position or array index. Sort order is a view concern.
2. All document state lives in one model owned by core (ADR-0002). This includes effect chains and per-track engine settings.
3. UI processes hold only view state. After a UI restart they pull document state from core again.
4. Waveform peaks and render caches are not part of the document. They live in the cache under the data root (ADR-0014).

### Commands and undo

5. Document changes go through the core command system. This covers edits from the UI and from scripts (ADR-0006), so undo, autosave and validation apply to both.
6. Undo is command-based. A continuous gesture is merged into one undo entry: one drag is one entry.
7. Undo is scoped by focus, as learned in v2: Undo and Redo act on the scope of the focused panel.

### Autosave and recovery

8. Autosave is a command journal that core appends to. No process serialises the whole project on a UI thread.
9. If core dies, a new core replays the journal and recovers the document up to the last recorded command (ADR-0002).
10. A failed journal write is reported to the user. It is never swallowed (ADR-0013).
10a. A command is recorded when it is written to the journal and the journal is flushed to durable storage. Commands that wait for a flush share the next one. A command that cannot be recorded is not applied, and its sender gets a coded error. (settled on 2026-12-23)
10b. The journal is a file of lines, each with a checksum. Its first line names the format version, the document and its revision. Then come the commands that make the document as it was when the journal was started, then one record for each flush. Commands are recorded with the ids and defaults that core filled in. A record is written only after the one before it is durable. (settled on 2026-12-23)
10c. What follows the last whole record without a line end is an append that never finished. It was never confirmed; it is cut off, and core goes on in the same file. Any other record that cannot be read or replayed is damage: the file is kept under another name, the document is restored up to that record, and the user is told. If the damage lies in the part that makes the document as it was when the journal was started, nothing is restored and the file stays as it is. (settled on 2026-12-23)
10d. The journal lies in `recovery/` in the data root (ADR-0014), and one core at a time holds it. It is started anew, atomically, when it has grown by more than a set size and by more than the document it began with. Until projects can be saved, UtaiEditor opens with the document of the journal. If the journal is held, unreadable, damaged at its beginning or of a newer format when core opens it, there is no document, and the error says why. Core never leaves out a recorded command and never puts an empty document in the place of the journal by itself; the user can choose an empty document, and the old file is kept. If a running core finds that the file has less of its document than it has recorded, or is damaged, it keeps that file under another name and goes on in a new one with the document that it has. (settled on 2026-12-23)
10e. If a running core finds another document in the place of the journal, or more of its own than it has recorded, it goes on with what the file has. Before that it writes the document that it had to a file of its own beside the journal, and the user is told where. As long as it cannot, it keeps its document and refuses the changes. It writes such a file too when the journal is of a newer format, or has less of its document and cannot be written again. (settled on 2026-12-23)
10f. If the last two openings of the journal in one run of UtaiEditor ended core, during the replay or shortly after it, core does not open it a third time by itself. There is no document then, the error says why, and the user chooses: open it again, open the document without the record at which core ended and all that follow, or begin an empty document. If core ended after the replay, the last record is the one that is left out. With the last two choices the old file is kept under another name. Openings in earlier runs do not count, because a user or a power loss can have ended them. (settled on 2026-12-23)

### Project file format

11. The project file carries a format version, and load checks it.
12. Migrations form an ordered chain. An older file is upgraded one step at a time.
13. A file written by a newer format version is refused with a clear error. It is never opened in a degraded way.
14. The load boundary treats the file as untrusted input.
15. UtaiSynthesizer (v2) project files are not imported for now. Asset migration may be revisited later.

### Time

16. Document time is measured in ticks. The internal resolution is 480 ticks per quarter note.
17. Ticks convert to seconds through the tempo map. Seconds convert to sample frames at the project sample rate, which is stored in the document. The device rate never enters the time path; ADR-0008 owns the engine side of this rule. The whole path uses exactly one rounding rule. Playback, export, rendering, UTAU note planning (ADR-0009) and file exchange all use that one conversion. Everything that produces or places sample frames uses that one rate.
18. The tempo map and the meter map are part of the data model from the first version. Imports keep every tempo change and every meter change.
19. Meter changes may only fall on bar lines. Tempo changes may fall at any tick.

### Track kinds and reserved slots

20. Track kinds are capability descriptors registered in core (ADR-0004). Core never infers a track's kind from its content, for example from whether it holds notes.
21. The first built-in kinds are vocal and audio. Instrument is reserved.
22. These data slots are reserved from the first version: note velocity; a polyphony flag per track kind; generic controller and automation lanes; chord, key and section tracks. Instrument tracks and arrangement backends attach to them later without changes to core.

### Export policy

23. Because the internal resolution is 480 ticks per quarter note, positions need no rescaling or rounding when exchanged with UST, USTX or 480-tick MIDI.
24. MIDI: Set Tempo and Time Signature meta events are written as they are. Tempo and meter are lossless.
25. USTX: written at version 0.10. The tempo list and the time-signature list are written as they are. Tempo and meter are lossless.
26. UST: one file per track. A multi-track project exports to several files.
27. UST: the meter is dropped. This changes only the bar display in other tools, not when notes sound.
28. UST, tempo change at a note start: attached to that note. Exact.
29. UST, tempo change inside a rest: the rest is split at the change point, and the tempo is attached to the second part. Exact.
30. UST, tempo change inside a sung note: two options, each with a cost.
    - Option A (default): split the note at the change point. The second part is written with the extension lyric `+`, which continues the previous lyric; no new lyric is written. Timing stays exact. The split point may still get a slight re-attack; `+` may make it lighter, which has not been verified.
    - Option A and classic UTAU: OpenUtau accepts `+` according to its documentation (see Context); whether classic UTAU accepts `+` is settled by a recorded test on a sandbox copy of classic UTAU before the UST exporter is implemented. If classic UTAU does not accept `+`, an export aimed at classic UTAU writes a vowel-continuation lyric chosen by voicebank type instead, and the export report says so (item 31).
    - Option B (as OpenUtau does): move the tempo change to the note start and do not split. The note sounds unchanged, but everything after it is offset by a fixed duration. The offset is computed and stated in the export report.
    - The user can change the default from A to B.
31. Every export lists all lossy points, for example which tempo changes were split or moved (with the offset for option B) and that the meter was dropped. The user reviews the list and confirms. No loss happens silently.

## Consequences

Easier:

- Undo, autosave and validation behave the same for UI edits and script edits, because both use one command path.
- A UI crash loses no document state. A core crash loses at most the commands that were not yet journaled.
- UST, USTX and MIDI imports keep tempo and meter changes. Adding a tempo-editing UI later does not touch the time model.
- New track kinds (instrument, arrangement) fit into the descriptor and the reserved slots without scan gates.
- Under the export policy, exports are honest: the user sees each loss before confirming.
- The time path does not depend on the output device: each tick maps to the same frame index on every machine.

Harder:

- Every edit must be a command with a defined inverse. Gestures need explicit begin and end so that they merge.
- The command set and the format version become a compatibility surface. Each format change needs a migration step and tests.
- Journal replay must be deterministic. Commands must not depend on the wall clock or on UI state.
- Tick-to-frame conversion runs on hot paths (rendering, UTAU pitch sampling every 5 ticks, export). The single conversion must be fast and well tested.
- Under the export policy, UST option A adds notes to the exported file. If classic UTAU does not accept `+`, an export aimed at classic UTAU also depends on the voicebank type for its vowel-continuation lyric.

Risks and how we watch them:

- Rounding drift between subsystems. Test that playback, export and UTAU note planning map the same tick to the same frame, whatever the device rate.
- Migration bugs. Keep a sample file for every format version and test that each one loads.
- Silent loss on export. Under the export policy, test that every lossy transformation appears in the export report.
- Journal growth. Measure journal size on long sessions; item 10d says when it is started anew.

## Alternatives considered

- Snapshot undo (v1 and v2). Cost grows with project size, one drag flooded the history in v1, and v2 rebuilt a whole-project signature on every change.
- Periodic whole-document autosave (v2). It caused large writes and long tasks on the UI thread, and its failures were swallowed.
- One global tempo and meter (v2). Imports lose data. Adding a tempo map later would mean reworking the whole time model; adding it now is cheap.
- Meter changes at any tick. Not chosen: USTX records meter changes per bar, so such changes could not be exported losslessly.
- A different internal tick resolution. Not chosen: every UST, USTX and common MIDI exchange would need rescaling and rounding.
- Track kind inferred from content (v2). It needed scan gates everywhere once a second note-track kind existed.
- Converting to frames at the output device's rate (v2). The engine rate changed with the machine, so frame positions, calibration and test fixtures were rate-specific.
- UST export with option B only. Not chosen: everything after the change point is shifted by a fixed duration. Option A keeps timing exact; option B stays available for users who prefer an unchanged sound.
- Lossy export without a report. Not chosen: losses would pass silently, and the project does not allow silent degradation.

## Open questions

- The exact rounding rule, and where on the tick-to-frame path rounding happens.
- The default sample rate for new projects. ADR-0008 owns this question.
- Gradual tempo ramps are not covered. The lossless claims for MIDI and USTX assume step changes.
- MIDI files with another resolution (for example 960 ticks per quarter note) need rescaling on import. The rule, and how its losses are reported, is not settled.
- MIDI import: how a Time Signature event that does not fall on a bar line is handled (snap, insert a partial bar, or refuse), and how this appears in the import report.
- Project container: a single archive, a folder, or a container that can be read in place by offset.
- Command journal: its relation to the saved project file.
- Undo scopes: which scopes exist, and which actions are undoable. v2 treated a render as a commit and kept viewport and playhead out of undo.
- The fields of a track-kind descriptor. The research lists content schema, editor, renderer, validation, polyphony policy, clipboard and split rules, controller lane kinds and default mix routing as candidates.
- UST option A, if classic UTAU does not accept `+` (item 30): how an export is aimed at classic UTAU rather than OpenUtau (for example a target choice in the export dialog), the vowel-continuation rule for each voicebank type (CV, VCV, CVVC, VCCV), and what happens when no suitable alias exists.
- UST text encoding on export (Shift_JIS, or UTF-8 with a `Charset=` declaration).
- The full list of lossy fields per format beyond tempo and meter, for example parameters that MIDI or USTX cannot express.
- When the UI for editing tempo changes ships. The research suggested it can follow the data model later.
- Where a lyric's language is stored: per part, per note, or a part default with a per-note override. The design in `docs/design` shows one lyric language for the part being edited; the glyph rule of ADR-0016 item 20 holds whichever is chosen.
- Notes on audio tracks and the reference selection. An audio track whose notes are extracted from its audio is eligible as a reference track in the piano roll (ADR-0022 item 3; the extraction itself is open in ADR-0004), and the approved design (`docs/design`) keeps each editor's choice of reference tracks in the project. Open: how an audio track holds such notes and how its track kind declares that it may hold them, since core never infers a track's kind from whether it holds notes (item 20; see the question on descriptor fields above), and which view state the project file keeps, given that layouts, including detached windows, are user configuration (ADR-0015 item 4).
