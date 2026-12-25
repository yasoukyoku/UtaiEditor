# ADR-0004: Component model and extension tiers

- Status: Accepted; item 6 superseded by ADR-0036
- Date: 2026-12-06

## Context

UtaiEditor has to grow in many directions: voice backends, the models those backends run, mixing effects, user scripts, themes and languages, and later instrument tracks and arrangement. Both earlier projects show what happens when extension points are not designed in from the start.

- UTAI (v1) was extensible in name only. Adding a workflow node meant editing about five places by hand. Effect definitions existed twice, once in TypeScript and once in Python. Native libraries (torch/CUDA, a VST host that loaded third-party DLLs, pyworld, faiss) shared one unsupervised process, so one native crash ended the backend and the application closed with it.
- UtaiSynthesizer (v2) hard-coded its backend list in six places. The backend type was a closed two-value enum, and the score render existed as two near-copies, one per backend. The content model and the auto-pitch model were built in and found by fixed file name. The asset catalogue was compiled into the executable. Training lived on one global page. Everything ran in one process.

The owner asked for the following this time:

- UI to manage components and backends, plugins (including user-written script plugins with a clear interface), and mixing plugins with mixer channels.
- Content models and auto-pitch models that can coexist, be imported and be chosen per use, the same way vocoders can.
- Training that belongs to each backend instead of one global page.
- Room for instrument tracks and AI arrangement later, where arrangement and instrument rendering are separate backends.

External facts as of 2026-12:

- Systems that run extension code inside their main process give no crash containment. OpenUtau loads plugin DLLs and runs JavaScript phonemizers in process. Synthesizer V's Lua scripts have file and process access. ComfyUI imports custom nodes in process; it had a series of incidents from 2024 to 2026 (a credential-stealing node, a compromised dependency release, a 2026 botnet that abused code-executing nodes) and said in 2025-06 that it aims to move node execution out of the main process.
- VS Code is the counter-example: a separate extension-host process, a declared engine version range per extension, signed packages and automatic restart. Its extension host still has the editor's full permissions: it isolates crashes, not capabilities.
- Bitwig, REAPER and Carla host audio plugins out of process. CLAP is MIT; the VST3 SDK has been MIT since 3.8 (2025-10).
- The GPL FAQ says pipes, sockets and command-line arguments normally keep programs separate, while shared memory with complex data structures is close to dynamic linking. The FSF says the line is finally for judges to decide.
- Pickle model files cannot be made safe in process (ADR-0012). Native code also arrives through less obvious channels: UTAU resampler executables, DLLs inside OpenUtau dependency packages (.oudep), and ONNX Runtime custom-operator libraries.

Terms: 'host' has the meaning defined in ADR-0002, the application's own trusted processes (the guardian and core), as opposed to components. 'Data root' is defined in ADR-0014.

## Decision

1. Everything that can be installed is a component. Each component carries a manifest with:
   - id, version and kind;
   - the version ranges it requires, on the axes that item 2 names for its kind;
   - licence;
   - every file with its hash;
   - signature;
   - dependencies;
   - the capabilities it provides (for example a pipeline stage type or a track kind);
   - a settings schema;
   - UI contributions;
   - user-visible strings in Japanese, English and Chinese;
   - optionally, a training recipe.
2. Version axes. Three versions are kept apart, and each has its own number:
   - the protocol version (ADR-0003): the wire contract between processes, negotiated when a connection opens;
   - the host API version: what the host offers to installed components, such as capability descriptors, settings schemas, UI contributions and the calls a component may make;
   - the script API version (ADR-0006): the API that script plugins call.

   A script plugin's manifest declares the range of script API versions it requires. If it carries a settings schema or UI contributions, it also declares the range of host API versions it requires. A manifest of every other kind declares the range of host API versions it requires. A component that runs as a process also negotiates the protocol version when it connects (ADR-0003); its manifest range does not replace that check. The host does not load a component if a range it declares excludes the running version on that axis. The component manager shows the reason.
3. Component kinds:

   | Kind | Examples | Runs as | Managed in |
   | --- | --- | --- | --- |
   | Runtime | ONNX Runtime lanes, Python lanes | infrastructure for worker processes | component management |
   | Voice backend (engine) | UTAU, RVC, SoVITS; later DiffSinger and DDSP-SVC | worker process | backend management; each backend's own panel manages its models or voicebanks, concatenation engines and training |
   | Pipeline stage model | phonemizer/G2P, timing (duration), auto-pitch, expression (reserved), content model (such as S2CV), decoder, vocoder, separator | data-only package (ONNX or safetensors plus manifest), executed by a runtime | as for vocoders: several installed, importable, chosen per track |
   | Mix effect | built-in DSP (EQ, compressor, limiter, reverb, loudness meter); third-party CLAP/VST3 through a plugin-host component | audio process; plugin-host process | mix plugin management; mixer channels, inserts, sends, buses |
   | Script plugin | user tools and batch edits | script-host sandbox with a versioned API (ADR-0006) | plugin management (trust and permissions) |
   | Theme, language pack | colour tokens, fonts; extra languages | data only | settings |
   | Track kind | vocal, audio; instrument (reserved) | capability descriptor registered with core | - |
   | Reserved | arranger backend, instrument-renderer backend | worker process | - |

   Pipeline stage models, including decoder and vocoder models, are data. Code that a model family needs, such as a decoder's feed adapter, belongs to the voice backend component that runs that family (ADR-0005).

4. Training belongs to the backend component. There is no global training page. A backend's manifest may carry a training recipe, and training is started and watched from that backend's panel. Training runs in Python worker processes (ADR-0011).
5. Extension tiers. Each tier runs more powerful code than the one before and gets stronger isolation:
   - A, data only: models and voicebanks, themes, language packs. No third-party code runs when the package is used. Converting a legacy checkpoint with the user's per-file consent may execute pickle code; that happens only inside the one-shot import sandbox (ADR-0012). Packages carry a hash for every file. The manifest has a signature field. Signatures are checked once the signed catalogue exists, which is deferred (item 7). Until then, integrity rests on hashes alone. This is the default path for extending models.
   - B, sandboxed scripts: user plugins (ADR-0006). They can call only the API the host exposes. They have no file or network access unless the user grants it.
   - C, out-of-process components: all Python, all torch, all AGPL code and all third-party native code (for example CLAP/VST3 plugins and external UTAU resamplers). They run in processes inside the guardian's job (ADR-0002). Worker processes talk over the protocol (ADR-0003); the UTAU worker runs external resamplers through its bridge with a fixed command line (ADR-0009).
   - D, third-party native code inside our processes: not accepted. No native code from a third-party extension is loaded into the guardian, core, audio or UI processes. ASIO drivers would be third-party native code; where they would run is set in ADR-0020.
6. Native code enters only through the plugin trust flow. The plugin trust flow is the one path by which a component that carries third-party code (tier C) is installed:
   - only the component manager installs it (item 10);
   - every file is checked against its pinned hash before installation (item 7);
   - the signature state of every installed component is recorded;
   - its code runs only out of process (tier C).

   What the user confirms before a native executable is installed, and whether unsigned components are accepted, belong to the trust policy (see Open questions). Importing a model or a voicebank never installs or runs native code: resampler executables, DLLs inside .oudep packages and ONNX Runtime custom-operator libraries are refused on that path (ADR-0012). (superseded by ADR-0036)
7. Integrity:
   - Every file named in a manifest is checked against its hash before installation.
   - Downloads come only over https and must match a pinned SHA-256. Release builds ignore environment-variable overrides of download sources. A third-party entry without a hash is never processed automatically.
   - The signed catalogue with several mirrors is agreed but deferred until real distribution is near (owner decision, 2026-12-06; ADR-0018). Authenticode signing is not done for now.
   - Component and model versions are pinned with hashes. The pinning rules, including how a dependency that exists only as a nightly or pre-release build is handled, are owned by ADR-0019.
8. Necessary components with non-commercial licences (for example some vocoders) are linked, not bundled (owner decision, 2026-12-06). The program does not ship them. Their entry gives the original download address and states the licence and availability clearly, so users do not have to search and responsibility is clear. Downloaded bytes are still checked against the pinned hash. This includes the non-commercial S2CV and autotune_a1 weights (ADR-0005). This ADR owns this rule; other ADRs point here.
9. SoVITS is a separately distributed AGPL component. It runs out of process and exchanges only files and arrays with the rest of the program (owner decision, 2026-12-06; ADR-0017).
10. Only the host's component manager installs software on the user's machine. Components and scripts never run pip or any other installer themselves (ADR-0011).
11. Runtimes, backends and installed plugins are stored content-addressed in the data root's components folder (ADR-0014); plugins that are used in place stay where they are (ADR-0036). Models and voicebanks follow the storage layout of ADR-0014; voicebanks may stay at any user path. An installation counts as done only when its marker file is written; this commit-point pattern is kept from v2.
12. Components and scripts use the shared error-code table and the shared message catalogue (ADR-0013, ADR-0016). Raw third-party error text goes to the log only.
13. Scope and timing (owner decisions, 2026-12-06):
    - Mixing starts with built-in effects plus an effects and scripting API. The mixer has insert slots, sends and buses from the first day. Third-party CLAP/VST3 hosting comes in the later mixing and extensions phase as an optional out-of-process component, CLAP first, then VST3. Instrument plugins wait for the instrument-track phase. Recording and low-latency monitoring get interfaces only.
    - Source separation (MSST/VR) and audio cover conversion are optional components in the node workflow. There is no yt-dlp download tool. Video input and output, if added later, would be an optional component because it needs an external dependency such as ffmpeg.
    - MP3 encoding is an optional component.
    - Zero-shot singing models come later; the interface stays open for them.
14. Component UI contributions are bound by the rule that the UI makes no sound and all audio is native (ADR-0008), backed by the lint of ADR-0023 item 3 and the webview muting of ADR-0015.

## Consequences

- New backends, models, effects and scripts are added without editing the core. The hard-coded lists and duplicated per-backend code of v1 and v2 have no place to grow back.
- A crash in a component becomes a failed task with a diagnosis, not the end of the application (ADR-0002, ADR-0013).
- Verification can follow component boundaries: each component gets contract tests with real assets, sized to the change, instead of whole-application checks after every edit.
- Licence boundaries follow process boundaries, except inside the plugin host (ADR-0037). AGPL code and the non-commercial weights covered by item 8, including S2CV and autotune_a1, stay outside the program package.
- Harder: the manifest schema becomes a public contract. It must be versioned and kept compatible, because third parties will write against it.
- Harder: tier A cannot add a new model architecture. A new architecture needs a backend component with code, which goes through the plugin trust flow (ADR-0036 item 1).
- Harder: more processes and more IPC. Each process boundary needs supervision, and the per-call overhead must stay acceptable.
- Harder: linked non-commercial components depend on upstream addresses staying alive. The availability label has to be honest and kept current.
- Risk: until the signed catalogue exists, integrity rests on hashes alone. We watch this by refusing any unpinned download and by recording the signature state of every installed component.
- Risk: in v2, antivirus software often made files unreadable, and unsigned executables in components are likely to be blocked or quarantined too (inferred). Component errors must tell blocked or unreadable files apart from corrupt ones and carry the OS error code.
- Risk: the separation argument for the AGPL component is a legal judgment. Counsel should review it before public release (ADR-0017).
- Risk: a public component registry would face the same supply-chain attacks as ComfyUI. Review and revocation paths are needed before one opens.

## Alternatives considered

- Built-in backends and hard-coded model lists, as in v2. Rejected: every new backend touched many files, fixes had to be made twice, and the content model and the auto-pitch model could not be replaced without a release.
- In-process native plugins (DLLs through a C or Rust ABI), as in OpenUtau. Rejected: no crash containment, full user privileges, and under the GPL FAQ a shared address space almost surely makes one combined program.
- Python plugins inside the application's main process, as in ComfyUI. Rejected: CPython cannot be sandboxed (PEP 578), and this model produced the incidents listed above.
- One mechanism for everything, with every extension as an out-of-process component. Rejected: models would then have to bring code, which reopens the code-execution path that data-only packages close. Data-only packages are also lighter to install and check.
- Declared permissions without enforcement, as in VS Code (and in Blender, per search snippets, unverified). Rejected: a declaration stops nothing on its own. Enforcement comes only from the script sandbox (tier B). Tier C gives crash containment, not capability limits: tier C code runs with the user's full rights, so it is trusted code, and third-party tier C code enters only through the plugin trust flow (ADR-0036 item 1). In this design the only OS-sandboxed worker is the one-shot import converter (ADR-0012).
- One global training page, as in v2. Rejected: recipes, parameters and outputs differ per backend, and the requirement is that each backend owns its training.
- Bundling necessary non-commercial weights in the program. Rejected by the owner decision of 2026-12-06: such terms must not travel inside the program package.

## Open questions

- Manifest serialisation (TOML or JSON), schema identifiers, and whether all kinds share one schema with per-kind sections.
- The form of UI contributions, which this ADR owns: declarative descriptions rendered by our UI, or component-supplied UI in a sandbox. The research did not settle this. Either form is bound by item 14. The web-engine security update policy (ADR-0018 item 27) rests on the rule of ADR-0015 item 13 that the UI shows only the application's own bundled local content, with no remote pages. That rule favours declarative descriptions; component-supplied web UI would need the rule to be reviewed.
- Trust policy, which this ADR owns for installed components, model packages and scripts; ADR-0036 owns it for programs and plugins that are used in place. It must settle what the user confirms before a component with a native executable or other tier C code is installed (the trust prompt); whether unsigned components, unsigned community model packages and unsigned scripts are accepted with a visible state or refused; and what review and revocation a public registry would need.
- Linked non-commercial components: whether a mirror may be used before the signed catalogue exists, whether a manual download plus import is also offered, and what the entry shows when the original address disappears. v2 did not bundle its non-commercial finetuned vocoder weights (mirrored with a licence notice) or the non-commercial weights of one other model (downloaded against a pinned hash, with a mirror). Its shipped default vocoder was probably non-commercial (inferred; ADR-0005). The owner decision keeps not bundling and adds the original download address and a clear statement of licence and availability (item 8).
- The weights of S2CV and of the auto-pitch model autotune_a1 are non-commercial, because they were trained mostly on non-commercial corpora, so item 8 applies to them. Open: how the first UTAU slice behaves before autotune_a1 is downloaded, since that slice depends on it (ADR-0005).
- Whether the application provides one reusable training shell, shown by the ui process inside each backend's panel, or each backend supplies its own training UI. The research recommends one reusable shell shown inside each backend's panel. It also lists a training shell per backend among later work, which also allows backend-supplied UI.
- Whether singer datasets are a shared resource referenced by several backends' training runs.
- Whether a component that runs as a process also declares a protocol version range in its manifest, or relies only on the negotiation at connection (item 2, ADR-0003).
- Worker granularity, including whether models of different backends share a lane worker and how third-party plugins are grouped into plugin-host processes, is owned by ADR-0002.
- How content addressing under `components/` (item 11) fits the path budget of ADR-0011 item 11 is open in ADR-0014.
- Note extraction from audio (audio to notes) as a kind of pipeline stage model. The reference tracks of ADR-0022 item 3 need it: an audio track becomes eligible as a reference once its notes are extracted, and the approved design starts the extraction as a command on an audio track (`docs/design`, section 8). How an audio track holds the extracted notes is open in ADR-0007. Which model fills this kind, and how it is distributed, are decided only after a candidate's current licence text and release location are checked.
