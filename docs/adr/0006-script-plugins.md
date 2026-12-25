# ADR-0006: Script plugins

- Status: Accepted
- Date: 2026-12-06

## Context

Users want to write their own tools and batch edits: transform notes, fill lyrics, adjust parameters across a selection, reorganise tracks. The owner asked for plugin management that includes user-written script plugins with a clear interface; the research maps this to a plugin manager with trust and permission controls. The first mixing scope pairs the built-in effects with an effects and scripting API (owner decision, 2026-12-06). Many scripts will be written with the help of AI coding agents as well as by hand, so an API that tools can check matters as much as one people can read.

Lessons from the earlier projects about state that bypasses one owner:

- UTAI (v1) saved a full project snapshot on every mouse move, so one drag could fill the 50-step history. Effect chains and per-track render settings lived outside undo and were keyed by track index; deleting a track moved its settings to the neighbouring track.
- UtaiSynthesizer (v2) serialised the whole project on the UI thread for autosave (17.5 MB every 1.5 s), and failures were swallowed.

A script API that writes document state directly would bring back exactly this class of bug.

Terms: 'host' has the meaning defined in ADR-0002, the application's own trusted processes (the guardian and core), as opposed to components. The script host is the worker process that runs scripts.

External facts as of 2026-12:

- Luau (through mlua), QuickJS (through rquickjs), Rhai and Wasmtime can all be sandboxed. CPython cannot: PEP 578 records that every attempt to sandbox it has failed.
- A sandboxed VM is still native code in the process that embeds it. The mlua README says it does not provide absolute safety and contains much unsafe code. A VM bug can take down that process.
- The original QuickJS is MIT-licensed; its latest release (2026-06-04) supports almost all of ES2025, and a hello-world binary is about 367 KiB of x86 code. The rquickjs binding is at 0.15.0 (2026-11-27, MIT). The QuickJS-NG fork released v0.18.0 in 2026-11. rquickjs binds QuickJS-NG and builds it from C sources it bundles; which QuickJS-NG version it bundles is unverified, and engine fixes reach rquickjs users only through rquickjs releases.
- Wasmtime with WIT gives typed, semver-versioned contracts and multi-language authoring, but it is the heaviest option (about 19 MB with the compiler and 2.1 MB without, on Linux, per its 2024-12 documentation).
- String models differ: JavaScript strings are UTF-16, Lua strings are bytes, Rhai counts characters. Japanese and Chinese lyrics make this visible.
- Precedents in singing editors: Synthesizer V offers JavaScript and Lua over one shared API; a community guide reports that its Lua scripts can access any file while its JavaScript cannot touch files. OpenUtau runs JavaScript phonemizers in process through Jint; its plugin API is marked experimental and has no versioning.
- ComfyUI runs custom node code in its main process. That design led to incidents from 2024 to 2026, including a credential-stealing node and a 2026 botnet that abused nodes which execute code. In 2025-06 ComfyUI said it aims to move node execution out of the main process.
- VS Code runs extensions in a separate extension-host process, checks a declared engine version range, verifies signed packages and restarts crashed remote extension hosts (up to 3 crashes in 5 minutes). Its extension host has the editor's full permissions, so it isolates crashes but not capabilities.

## Decision

1. Script plugins are tier B components (ADR-0004). Each carries a component manifest, including the version ranges it requires (ADR-0004 item 2) and its strings in Japanese, English and Chinese.
2. Scripts are written in TypeScript or JavaScript and executed by QuickJS. There is one script language. Lua is not added alongside it unless a need appears. The engine is QuickJS-NG through the rquickjs binding; its pin is recorded in ADR-0019.
3. Scripts run only in the script-host process, which the guardian supervises like any other worker (ADR-0002). They never run in the core, UI, audio or inference processes, and never in a webview, so script code never reaches the bundled web engine (ADR-0015 item 13; the update policy that rests on it is ADR-0018 item 27). A script crash or hang ends at most the script host, and the guardian reports it (ADR-0013).
4. The API is typed. Its TypeScript declarations (.d.ts) ship in the SDK together with examples, so editors can complete and check scripts. The SDK is licensed MIT OR Apache-2.0 (ADR-0017).
5. The API is first of all the document command system. Reading and writing notes, lyrics, parameters and tracks goes through the core's command system (ADR-0007), so undo, autosave and validation apply to scripted edits automatically. No API call changes document state by any other route. Calls reach the core over the protocol (ADR-0003).
6. A script gets only the capabilities the host exposes through the API. It has no file access and no network access unless the user grants it. Grants are shown and managed in plugin management (trust and permissions).
7. Scripts cannot load native code and cannot install anything. Only the host's component manager installs software (ADR-0004, ADR-0011).
8. The API is versioned on its own axis, the script API version, one of the three version axes that ADR-0004 item 2 defines. The host does not run a script whose declared range excludes the current script API version, and it says why.
9. Scripts report errors through the shared error-code table and show text through the shared message catalogue (ADR-0013, ADR-0016).
10. The script API is part of the first mixing scope, together with the built-in effects (owner decision, 2026-12-06; ADR-0004 item 13). When that scope ships is open (ADR-0008, Open questions).

## Consequences

- Scripted edits can be undone, are autosaved and are validated exactly like manual edits. A script cannot leave the document in a state that the command system would reject.
- A typed API with declarations lets editors complete and check scripts, which helps people and AI coding agents write correct code.
- A crash or hang in a script, or in QuickJS itself, cannot take down the core or the UI. The process boundary covers the risk that the in-process VM sandbox alone leaves open.
- Scripts written for Synthesizer V or OpenUtau are at least in a familiar language, though their APIs differ from ours.
- Harder: every API call crosses a process boundary. Scripts that make many small calls in a loop will be slower than in-process scripting. We watch this by timing typical batch edits on large projects.
- Harder: the API and its declarations become a public contract. Changes need versioning and a deprecation path, because third-party scripts depend on them.
- Harder: QuickJS runs JavaScript, not TypeScript, so a TypeScript-to-JavaScript step is needed somewhere.
- Harder: JavaScript strings are UTF-16. The API must define how lyric text is counted and indexed, or scripts will split Japanese and Chinese text in different ways.
- Risk: the sandbox is only as narrow as the API. Every capability added to the API widens what scripts can do, so additions go through API versioning and are visible to the user.
- Risk: shared scripts are a supply-chain channel, as ComfyUI's nodes were. The trust policy for third-party scripts (ADR-0004) must be settled before scripts are shared through any registry.
- Risk: the GPL FAQ treats scripts that use an application's bindings as linked to that application. Per the accepted licensing option, the SDK states that scripts may use any licence, as a plugin exception. The exact wording is not final; it is reviewed before the first release (ADR-0037 items 6 and 7).

## Alternatives considered

- Lua or Luau through mlua. Familiar to Synthesizer V and REAPER users, and Luau has a ready sandbox. Not chosen: one script language is enough, and TypeScript declarations give stronger checking for human and AI authors. Lua strings are bytes, which complicates lyric handling, and mlua itself warns that it is not absolutely safe.
- Both JavaScript and Lua, as in Synthesizer V. Not chosen: two runtimes and two API bindings double the surface to secure and keep in step, with no need found for the second.
- Rhai. Sandboxed by design and counts string length in characters. Not chosen: it has no precedent in singing editors, so users would have to learn a new language.
- WebAssembly components on Wasmtime. Typed, semver-versioned contracts and many source languages. Not chosen: the heaviest runtime, and every script author would need a compile toolchain for a non-JavaScript language, while plain JavaScript runs as is and TypeScript can be compiled by the host (see Open questions).
- Other JavaScript engines (Boa, or V8 through deno_core). Not evaluated for size or sandbox properties in the research; QuickJS is small, current and nearly complete for ES2025, and no reason was found to prefer another.
- Embedded CPython. Rejected: it cannot be sandboxed. Python stays in tier C, out of process (ADR-0004, ADR-0011).
- Scripts inside the core or UI process. Rejected: no crash containment. VS Code's extension host and ComfyUI's stated direction both point to a separate process.
- Declared permissions without a sandbox, as in VS Code (and in Blender, per search snippets, unverified). Rejected: a declaration stops nothing on its own.
- No scripting, only data-only components. Rejected: it does not meet the requirement for user-written script plugins.

## Open questions

- Where TypeScript is compiled to JavaScript: by the author's toolchain before packaging, or by the host at install.
- Whether the original QuickJS line is ever reconsidered in place of QuickJS-NG (item 2).
- One script host for all scripts, or one per plugin.
- Time and memory limits for runaway scripts, and how the user stops a running script.
- Undo granularity: whether one script run becomes one undo step, and how that relates to gesture merging (ADR-0007).
- The shape of grants: per folder or per file for file access, per network host name for network access, and whether a grant persists or lasts one run.
- Trust policy for third-party scripts (signed only, user-approved, or unsigned with a visible warning, and what review and revocation a shared registry would need) is part of the trust policy that ADR-0004 owns.
- The scope of the first API version: whether effect and mixer parameters are included from the start, since the first mixing scope names an effects and scripting API.
- Whether scripts run only when the user invokes them, or may also react to events.
- How a script plugin contributes UI is part of the UI-contribution question that ADR-0004 owns.
- How the API counts and indexes characters in lyric text (UTF-16 code units, code points or grapheme clusters).
