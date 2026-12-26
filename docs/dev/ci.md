# Baseline checks

These checks use Python 3.12 or newer and its standard library. Rust checks use
the channel in `rust-toolchain.toml`. Run commands from the repository root and
set `CARGO_TARGET_DIR`, `CARGO_HOME`, `TMP` and `TEMP` to writable folders outside
the repository. See [building.md](building.md) for the build environment.
No check updates a lock file, and only `run_ui.py` and `run_shell_electron.py` install packages: from the lock, into
their work folders outside the repository. Set `PYTHONDONTWRITEBYTECODE=1`
or use `python -I -B` to avoid Python cache files. Each executable script derives
its default root from its own location and accepts `--root DIR` for another tree.

Run the complete baseline with:

```sh
python -I -B tools/ci/run_all.py --notices-out ../notices
```

Add `--range BASE..HEAD` to check commit messages, author and committer
identities, and annotated tagger identities for that range; CI passes
`--range HEAD`, which checks the whole history. A source archive has
no Git history. For such an archive, `--commit-files MESSAGE...` checks supplied
complete messages instead; it does not claim to verify absent Git metadata.
Without that option the unavailable history check is NOT RUN, and the complete
baseline exits nonzero. To check all messages in a checkout, the default is
`commit_msg.py --all`.

Every finding is `path:line: CODE message`, followed by a summary. Exit 0 means
clean, 1 means policy findings, and 2 means the check could not run. Missing
tools, unreadable files and invalid input documents are never passes. The build
id command prints only the id on success, so callers can capture it directly.
Cargo-deny uses its own diagnostic codes and a nonzero bitmask on findings;
`run_all.py` maps those to FAIL. The final table has PASS, FAIL and NOT RUN, and
only all PASS succeeds. External tool warnings do not become policy findings.

The shared file list uses `git ls-files -z` in a checkout. In a source archive it
walks files while skipping `.git`, `target`, `node_modules`, `__pycache__` and
directory patterns from `.gitignore`. Only tracked development-tool folders
are rejected in a checkout; an ignored local editor folder is not a tracked leak.

## Checks and their decisions

| Command after `python -I -B tools/ci/` | Enforced rule | Authority |
| --- | --- | --- |
| `check_han_kana.py` | Han and kana are absent from the listed source extensions, including comments; test and fixture folders and language catalogues are exempt; exact allowances must still have hits | ADR-0023 item 3; ADR-0018 item 4 |
| `check_locks.py` | npm dependency maps use exact versions, package locks match all four maps and both root versions, Cargo metadata accepts the locked offline resolution, Python projects have uv locks, unapproved prereleases, npm updater packages and the audio and media packages of `ui/lint/audio-packages.json` (also as transitive entries) fail | ADR-0019 items 4, 7, 8; UI audio lint rules 6, 7 and 14 |
| `check_workspaces.py` | Workspace discovery equals the shared list; each workspace has a lock and deny policy, matching package metadata and parsed licence/source rules; registry locks agree with the root; independent workspaces use only their permitted direct dependencies; root members cannot reach another workspace on any dependency edge | ADR-0019; the drill workspace is test-only |
| `check_crate_graph.py` | Shell, core and guardian cannot reach audio crates or ONNX Runtime bindings; Windows cannot reach cpal; guardian dependencies need review; permissive workspace crates cannot reach copyleft or unlicensed normal or build dependencies; no workspace member, copyleft programs included, reaches `utai-harness` through normal or build dependencies (`GRAPH_HARNESS`); no workspace member has `diag`, `leak-samples` or `unmuted-control` enabled by default or through any member's dependency, development dependencies included (`GRAPH_DEFAULT_DIAGNOSTICS`) | UI audio lint rule 13; ADR-0002 (core loads no ML runtime); ADR-0017 item 2a; the harness and diagnostic features are never part of a release |
| `gen_notices.py --out DIR` | Generate Rust dependency notices offline outside the repository; a destination inside it is refused | ADR-0017 items 1, 6; ADR-0018 item 3 |
| `check_toolchain.py` | Rust compiler and Cargo equal the file's channel; override variables are absent; native versions are reported and compared when pinned | ADR-0019 item 3; ADR-0025 item 1 |
| `check_version.py` | Every workspace member inherits its version; UI, shell and Tauri JSON copies equal `workspace.package.version` | ADR-0018 items 9, 10 |
| `build_id.py [--label LABEL]` | Use the single version plus an optional public label, rejecting a run of seven hex characters | ADR-0018 items 9, 10 |
| `commit_msg.py FILE` | Conventional English subjects, length and body separation, no internal identifiers or session links | ADR-0018 items 7, 8, 11 |
| `check_privacy.py` | Local paths, private words and roots, contact addresses, token shapes, internal identifiers in documentation and Markdown/TOML, tracked tool configuration, and optional Git identities | ADR-0018 items 23, 24, 24a, 26 |
| `check_fluent.py` | Every catalogue exists in all three languages with matching messages, attributes and per-field variable sets | ADR-0016 item 15 |
| `gen_error_codes.py --check` | The checked-in TypeScript catalogue equals the two error tables | ADR-0013 items 14-16; ADR-0016 item 15 |
| `gen_report_texts.py --check` | The checked-in texts of the launcher's report window equal its catalogue, `report.ftl`, and the messages of `errors.ftl` that it can show (`REPORT_TEXTS_STALE`); each of them exists in all three languages (`REPORT_TEXT_MISSING`) and is one line of text with plain variables, without a selector or another expression (`REPORT_TEXT_FORM`) | ADR-0013 item 14a; ADR-0016 item 15 |
| `check_realtime.py` | List-based tripwire for listed logs, panics, locks, allocation and I/O in audio `src/rt/`; rejects renamed/glob imports (after any attribute), extern crates, owning/locking aliases, path/include escapes (also through `cfg_attr`) and workspace paths that do not enter `rt` directly below a crate root (self/super resolved per file) except per-crate plain data; lexes literals, precise captures and qualified calls; requires engine/device root modules when their crates exist and fails if no real-time file exists | ADR-0008 item 7 |
| `check_process_end.py` | The code that drives real processes from outside (the folders and files in its `SCOPE`) ends a process only through a handle it holds: calls that end one stand only in the files of `allow/process-end.txt`, ways that name a process by number or name and job handles stand nowhere, comments included, and `OpenProcess` gets its rights by name at the call, none of which can end a process. Two files are exceptions. The one of `allow/process-job.txt` may create a job for a process that it starts, so that this process ends with it; opening or ending a job and putting a running process into one are findings there too. The other is the one file of `allow/process-crash.txt`, which crashes a process from outside: only there may a call start a thread in another process (`CreateRemoteThread`, `CreateRemoteThreadEx`, `NtCreateThreadEx`, `ZwCreateThreadEx`, `RtlCreateUserThread`) and may `OpenProcess` also ask for `PROCESS_CREATE_THREAD`, `PROCESS_VM_OPERATION` and `PROCESS_VM_WRITE`. The names of these calls are searched as well as the rights, because a handle with query rights can be enough for them. It reads text, so it does not see a call that is put together at run time | A pid can belong to another program by the time it is used |
| `run_tests.py` | Every workspace package has attributable Rust results; zero executed tests need review; every Python test file has tests, and they pass | Baseline test requirement |
| `check_reserved_names.py` | Every listed path segment is a portable Windows name | ADR-0014 item 14 |
| `gen_protocol.py --check` | Protocol source validation, numeric-array and binary-layout audits, English candidate notes, positive controls and generated-output drift | ADR-0003 items 1, 7a, 7b, 10 |
| `gen_protocol.py --list-candidates` | Print pending protocol choices and the evidence needed to settle them; informational | Protocol contract 0.18 |
| `gen_ui_tokens.py --check` | `ui/src/generated/tokens.css` equals the output of the design kit's own variable generator for the current tokens | ADR-0016 item 2; ADR-0023 item 3 |
| `check_test_fixture.py [--tree DIR]` | The test fixture of the shell gates, a page that makes a sound on purpose, stays out of the product: no file outside `docs/`, `tools/ci/` and `tools/drill-kit/` names it, no file below `ui/`, `shell/` or `crates/` names the drill kit (its document `drill-kit.md` excepted), and the drill kit has no second page. With `--tree`, no file of a built UI or an app root holds the marker `utai-test-fixture`, as UTF-8 or UTF-16, or the window title of a shell that does not mute its windows (`FIXTURE_UNMUTED`), and none has the name of the fixture; compressed files are not unpacked. `run_ui.py` runs `--tree` on the built UI. Nothing in the repository makes a release yet; what does must run `--tree` on the finished app root before it packs it. `--control DIR` must find the marker in the page and in a script of the fixture's own build | ADR-0015 item 11 gate 11; ADR-0023 item 3 |
| `check_ui_csp.py [--tree DIR]` | Every UI and shell page outside their top-level `tests` folders and every page of the drill kit, or every page of a build output, carries the Content Security Policy of UI lint rule 9 as a direct child of `<head>`, before anything that ends the head and before any script, style or link, with only the directives of that policy; a page that the parser cannot read as browsers do (tags in svg or math content, CDATA) fails | UI audio lint rule 9; ADR-0015 items 12, 13 |
| `check_ui_tripwire.py` | The first statement of every module entry of a UI page and of every worker imports the tripwire module, and no entry uses `import.meta`; classic scripts, worker paths that do not resolve to exactly one file, and pages that the parser cannot read as browsers do fail here. Other ways of starting a worker are rejected by `utai/worker-form` in `run_ui.py` | UI audio lint rule 11 |
| `check_crt_imports.py --programs DIR [FILE...]` | The shipped Rust programs of a cargo build, named as in `tools/dev/app_root.py`, and any named file import and delay-load no DLL of the Visual C++ runtime (`CRT_IMPORT`, `CRT_DELAY_IMPORT`), and the guardian loads the libraries of its report window late (`WINDOW_IMPORT`). It needs built programs, so `run_all.py` does not run it and CI runs it in a step of its own (see "C runtime imports" below) | ADR-0025 |
| `check_outside_writes.py --inside DIR -- COMMAND ...` | The command writes nothing outside the given folders: no file, folder or registry key of the user is new, gone or changed (`OUTSIDE_WRITE`), apart from the noise of the machine and the reviewed list. It runs a program, so `run_all.py` does not run it (see "Writes outside the app root" below) | ADR-0014 items 5, 18a, 19, 19a |

The dependency configuration is checked separately:

```sh
cargo deny --locked --offline check bans licenses sources
```

It targets cargo-deny 0.20.2. The licence allow-list is MIT, Apache-2.0,
BSD-2-Clause, BSD-3-Clause, MPL-2.0, Unicode-3.0 and Zlib. Unicode-3.0 was added for
unicode-ident, which serde's derive macros reach through proc-macro2; it is a
permissive licence and that crate runs only at compile time. Zlib was added for
foldhash, which Tauri reaches; it is permissive and compatible with
GPL-3.0. target-lexicon alone may use Apache-2.0 WITH LLVM-exception: GTK's build
scripts reach it on Linux, so the lock file lists it, and no Windows build compiles it. `[licenses.private] ignore = true` skips
workspace packages with `publish = false`; it does not approve GPL for arbitrary
third-party packages. Adding any licence is a reviewed change. Unknown Git
sources and registries are denied. The crates.io registry remains the recognized
default. The advisories check is added with CI, when its database can be fetched;
it is deliberately absent from this offline command.

Cargo-deny matches individual crate names rather than prefix patterns here.
`deny.toml` enumerates known Symphonia core, metadata, utility, codec, format and
bundle crates. Review that list on every Symphonia upgrade. The Python binary
boundary check rejects every `symphonia-*` name, including new ones. Wrappers
restrict direct dependents; the Python check independently covers transitive
reachability. All tree and metadata commands are locked and offline, with the
repository as their working directory, and normal binary trees use all targets.
Licence traversal includes normal and build edges, excluding dev-only edges.
The harness rule follows the same edges. Metadata is requested without feature
options; the features it reports are unified over the normal, build and
development dependencies of all members, so the diagnostic rule also refuses
`diag`, `leak-samples` or `unmuted-control` that only a development dependency
enables.

`about.toml` accepts the same licences, ignores private first-party crates and
covers the dependencies of the Windows build only, which is what ships.
`about.hbs` renders dependency notices with their licence texts. The generator
uses cargo-about 0.9.2 with `--locked --offline --workspace --fail`. Failure to
obtain a licence offline is NOT RUN. No network fallback is attempted. Fonts and
other assets absent from Cargo locks still need reviewed notices of their own
before a release; the generator cannot infer them from a Rust dependency graph.

## UI checks

The UI lint of ADR-0023 item 3 and [ui-audio-lint.md](ui-audio-lint.md) needs
Node.js 26.14.0 (the version in `.node-version`) and the packages of
`ui/package-lock.json`. One command runs the checks that need Node.js, outside the working tree:

```sh
python -I -B tools/ci/run_ui.py --work <folder outside the repository>
```

It copies the tracked files of `ui/`, `locales/` and `tools/drill-kit/pages/gates/`, the clock and pattern vectors of
`protocol/vectors/`, `docs/design/mockups/kit.css`, `docs/dev/ui-audio-lint.md` and `.node-version` into `<folder>/tree`, installs
with `npm ci --ignore-scripts` (add `--offline` to use only the npm cache), and
then runs, continuing after a failure so that one run lists every problem:

1. ESLint over the package: rules 1 to 8, 11 (frames and the worker forms)
   and 15 to 17 of the UI audio lint; native form controls outside
   `ui/src/kit/`; colour literals in script strings outside `ui/src/generated/`
   (a colour function anywhere in a string; a string that is a hexadecimal
   colour, except as the first argument of `querySelector`,
   `querySelectorAll`, `closest`, `matches` or `getElementById`, as an `href`,
   `id`, `htmlFor` or `xlinkHref` object key or JSX attribute, or as a
   fragment compared with, switched on or assigned to `.hash`, assigned to
   `.href`, or passed to `history.pushState`, `replaceState`,
   `location.assign` or `replace` (elsewhere, `setAttribute` and `.id`
   included, it is reported); in a colour position, a hexadecimal colour
   anywhere in the value, a named colour in a colour-bearing or custom
   property, and a system colour in a colour-bearing property or a `--c-`
   token. A colour position is a style object (the `style` prop or a `style`
   property, an object annotated, asserted or satisfying `CSSProperties` or a
   union or intersection that contains it, or a later argument of
   `Object.assign(element.style, ...)`; the values of a
   `Record<string, CSSProperties>` map, an object returned by a function typed
   `CSSProperties` and the result of `useMemo<CSSProperties>` are not read),
   an element style or its `cssText`, a canvas colour, a gradient stop or an
   SVG colour attribute); and every `var(--name)` in a script string defined by a style sheet
   under `ui/src/` or in the same file (a name built at run time fails). For
   HTML, through html-eslint: rule 9's tags and attributes, frames, declarative
   shadow roots, the form controls outside the control kit, colour literals in
   colour attributes and `style` and in a `content` attribute that is a colour,
   and repeated attributes;
2. Stylelint over every style sheet of the package and the design kit: colour
   literals only in custom property definitions of a generated token source
   (a file listed in `stylelint.config.js` whose first comment is the generator
   header), system colours in colour properties and `--c-` tokens, every
   `var(--name)` defined, no media files in `url()` (rule 10);
3. the type check of the sources, the build configuration and the Node tests;
4. the production build into `<folder>/dist`, whose last step scans the whole
   output folder for media files and audio or video `data:` URLs (rule 10);
5. `check_ui_csp.py --tree` and `check_test_fixture.py --tree` on the built pages;
6. the build of the slice test page (`ui/test-pages/slice`) into `<folder>/slice-page`, and
   `check_ui_csp.py --tree` on it;
7. the build of the log test page (`ui/test-pages/log`) into `<folder>/log-page`, and
   `check_ui_csp.py --tree` on it;
8. the build of the clock test page (`ui/test-pages/clock`) into `<folder>/clock-page`, and
   `check_ui_csp.py --tree` on it;
9. the build of the lyric test page (`ui/test-pages/lyric`) into `<folder>/lyric-page`, and
   `check_ui_csp.py --tree` on it;
10. ESLint and the type check over the test fixture of the shell gates (`tools/drill-kit/pages/gates`, see
   [ui-audio-lint.md](ui-audio-lint.md#the-test-fixture-of-the-shell-gates)), its build into `<folder>/gates-page`,
   `check_ui_csp.py --tree` on it, and `check_test_fixture.py --control` on it, which must find the fixture there;
11. the lint controls (`ui/scripts/check-lint-controls.js`);
12. the tripwire tests (`node --test`);
13. the bridge tests (`node --test`), which read the clock vectors of
    `protocol/vectors/`, and test the reading of the log page against a fake core;
14. the tests of the slice test page (`node --test`), which read the texts of
    `locales/`;
15. the tests of the clock test page (`node --test`), which read the pattern vectors
    of `protocol/vectors/`;
16. the tests of the lyric test page and of the key handler that it uses (`node --test`);
17. the lint controls once more with a scratch folder inside the package, which
    they must refuse before writing anything.

A step that does not end within 15 minutes is ended with everything it started and counts as failed.

A step passes only when it exits with status 0, and the steps whose tools can
exit 0 without checking anything must also show what they checked: a build
time, a page count, a case count with no failures, a test count above zero (a
test runner that finds no files exits 0). ESLint, Stylelint and `tsc` fail by
themselves when they find no input, and the controls check that every source
file and page of the package outside `node_modules`, `dist`, `tests` and the
tooling gets the UI rules, failing on one that ESLint ignores. The build and
the controls take a path argument, so they run with `node` directly instead of through
npm's `.cmd` launcher, whose `cmd.exe` would rewrite characters such as `&`
and `%`; a work path holding such a character is refused.

The Python checks of the UI (`gen_ui_tokens.py --check`, `check_ui_csp.py`,
`check_ui_tripwire.py` and `check_test_fixture.py`) need no Node.js and run in
`run_all.py`; `run_ui.py` runs `check_ui_csp.py` and `check_test_fixture.py`
again on the build output.

The lists of the ESLint and Stylelint rules live in `ui/lint/`, one source
each: `media-globals.json` (rule 1, also guarded by the runtime tripwire),
`audio-packages.json` (rule 6, also read by `check_locks.py`),
`named-colours.json` (the CSS named colours, taken from Stylelint's own list),
`system-colours.json` (the system colours and deprecated system colours of CSS
Color 4, read by the colour rules of both linters), `bundle-scan.js` (the media
file extensions of rule 10, shared by the Stylelint rule and the output scan),
and `rules.js` for the rest; `eslint-plugin.js` and `stylelint-plugin.js` hold
the local rules. The package bans of rule 7 are in `check_locks.py` (npm) and
`deny.toml` (Cargo). Each kind of selector check is its
own local rule (`utai/syntax-*`), because a later ESLint configuration object
replaces a rule's options instead of merging them; a group of files can then
switch one kind off without dropping the others. Exemptions of the package are
named lists in `rules.js`, empty until the module they name exists; those for
form controls name the control kit folder and the test pages. The test fixture
of the shell gates, outside the package, has its exemptions in comments and in
its own `eslint.config.js`. Shell rules (rule 8's beep, `setAudioMuted` and
`child_process` bans) apply under any `shell/` folder; the notification rules
of rule 8 apply to all UI code. The Electron shell has a configuration of its
own from the same lists (next section).

The controls are the positive controls of these rules. Each file in
`ui/tests/lint-controls/` is linted under a virtual path named in its
`manifest.json`, and each line that must be reported carries `@expect` and the
rule tags expected there; every other message, including a parse error, fails
the case. Positive files are also linted under paths where a rule must not
apply (outside the clock folders, inside the control kit, inside the generated
folder). The runner further checks that every page and source file of the
package outside `node_modules`, `dist`, `tests` and the tooling gets the UI
rules (one that ESLint ignores fails; the runner keeps its own list of the
tooling files and folders, so a folder exempted only in `eslint.config.js`
fails), that its scratch-folder guard refuses a drive root and the package,
that the generated token sheet and the design kit
fail the colour rule under any other file name, that the rule lists of
`ui-audio-lint.md` equal those of `ui/lint/`, and that real Vite builds with
this package's configuration fail on a media file in `public/` and on an audio
file inlined as a `data:` URL with `?inline` (the configuration itself inlines
no asset, which the Content Security Policy would block), while a clean project
builds. These builds write into a new folder that the runner creates inside
the scratch folder it is given and removes when every case passes; it keeps
the folder of a failed run for inspection, never clears the scratch folder
itself, and refuses one that lies inside the UI package or contains it, and the
root of a drive or network share.

The tripwire module (`ui/src/tripwire/`) is imported by the first statement of
every window entry and worker, which `check_ui_tripwire.py` checks. Its tests
run on fake global objects shaped as a window and as a worker: every guarded
name throws in strict builds and returns `undefined` in release builds, reports
go out in both, accessors cannot be replaced, `play()` rejects unless the
element is muted and marked as the clock slave as the native accessors read
them, the frame accessors and the HTML parsing methods that create shadow roots
trip, and frame elements are reported and removed, inside shadow roots too,
even when an element's own properties disguise it. A global that cannot be
replaced is reported during installation instead of stopping it. Which builds are strict is a small function with its own test.

In the development server, Vite injects the page's CSS as `<style>` elements,
which the page's `style-src 'self'` would block. A plugin of
`ui/vite.config.ts` that runs only in the development server gives those
elements a fresh nonce (Vite's `html.cspNonce`) and adds it to `style-src` in
the page's policy; built pages keep their policy unchanged.

The work folder must lie outside the repository. The script writes a marker
file into it and refuses a folder that is not empty and has no marker, so it
only clears folders that it created. `gen_ui_tokens.py` writes the token sheet;
it imports `build_variables()` from `docs/design/tools/build_kit.py`, so the UI
and the design kit share one generator and no second implementation needs an
equality check.

## Electron shell checks

`shell/electron` is a package of its own with its own lock. One command runs its
checks that need Node.js (the version in `.node-version`), outside the working
tree, on Windows:

```sh
python -I -B tools/ci/run_shell_electron.py --work <folder outside the repository> --programs <target folder>/debug --electron <zip>
```

`--programs` is the folder of a cargo build with `stand-in-core.exe`,
`UtaiEditor.exe`, `utai-core.exe` and shell B's Node-API module
`utai_pipe_node.dll`
(`cargo build --locked -p utai-guardian -p utai-core -p utai-stand-in-core -p utai-pipe-node`), and
`--electron` is Electron's release archive `electron-v<version>-win32-x64.zip` of
the version that the package's lock names. Both are inputs: when one is missing,
the script ends with code 2 before it runs anything.

It works like `run_ui.py` and shares its code: the rules for the work folder, the
install from the lock (also with `--offline`), steps that go on after a failure,
and the time limit of a step. Give each of the two scripts a work folder of its
own, because a run clears the packages that the other one installed. The script
copies the tracked files of `shell/electron/`, and those of `ui/` and `protocol/`,
where the shell's lint lists, generated sources and test vectors are. The assembly
takes shell A's icon from the checkout of `tools/dev/electron_package.py`. Its steps
show what they looked at:

1. ESLint over the package. Every message is a finding at its file and line, and
   a run that looked at no file in `src/` fails.
2. The lint controls (`shell/electron/scripts/check-lint-controls.js`), with
   their number of cases.
3. The type check of the sources and tests, with the lines of TypeScript it read.
4. The unit tests (`node --test`). At least one must run, and one that fails, is
   cancelled, is skipped or is marked as todo fails the step. Node exits 0 for
   the last two, even when the todo test fails, so the script reads the counts.
   Two more things look like a pass to Node and fail the step: a suite, because
   the tests of a skipped one are in no count, and a file without a test or one
   that ends its process, which Node shows as one passed test with the file's name.
5. The files of `tests/controls/`, which hold each of these kinds. Each must show
   in the output, or step 4 could not notice it.
6. The pipe tests (`tests/pipes`, `node --test`), with the folder of the programs in
   the variable `UTAI_TEST_PROGRAMS`; without it every test fails at its start.
   They count as the unit tests do. The link to core and the relay of `src/plain`
   connect over real pipes, which they open through the module `utai_pipe_node.dll`
   of the same folder, first to `stand-in-core` (an answer; a core that ends
   each connection, with a request that was sent; one that ends before it answers a
   Stop, which the next one then gets; a peer that says it is audio, and one of
   another major version; a stop while an answer is awaited), then to the real core,
   which the real guardian starts from a plan that holds only core, in a temporary
   folder: core sends `doc.changed` once by itself, answers `task.list`, refuses
   `device.list` as unknown, and the `link.stats` line that core writes for the
   connection has the methods and message counts of the shell's report, in and out
   swapped. In another test the real guardian starts a Node program with the shell's
   link to the guardian, and its log then has the pin check, the readiness, the
   heartbeats and a clean end. Every process that a test starts ends with the test.
7. The build of `main.cjs` and `preload.cjs` with Vite into `<folder>/build`, with
   Vite's time and the names of the files.
8. The assembly with `tools/dev/electron_package.py` into `<folder>/assembled`,
   with the module of `--programs` as `resources/utai-pipe.node`, which refuses an
   archive of another SHA-256, prints the module's SHA-256 that it writes into the
   archive as `native.json`, and names the scripts and fuses that it packed.
9. The refused starts of `tools/dev/electron_checks.py` in `<folder>/checks`, with
   the same module and their number of cases, one of them with a changed module;
   none of them opens a window.

Steps 8 and 9 need the build and are reported as not run without it. They run the
scripts of `tools/dev` of the tree that `--root` names, with paths as arguments,
so not through npm.

The lint configuration applies the rules of [ui-audio-lint.md](ui-audio-lint.md)
that cover shell code (1, 2 and 5 to 8) to everything in `src/`, from the lists
and local rules of `ui/lint/`; rule 16 comes with these lists. In `src/plain/`,
in the unit tests and in the pipe tests, which run in plain Node.js, an import
of `electron`, of `src/main/` or of `src/preload.ts` is an error as well: there
it would download the program of Electron. Native code (`dlopen` of `process` or
of any other object, `createRequire`, also by a computed name, `require()` of a
`.node` file, the free `require` and `module` of CommonJS) is an error in
`src/`, in the unit tests and in the pipe tests, except in its two loaders,
`src/main/native.ts` and `tests/pipes/native.ts`. The controls are the files of
`ui/tests/lint-controls/` for these rules and seven files of the shell's own:
one for `src/plain/`, one for the tests, linted as a unit test and as a pipe
test, one with the paths two folders up, linted as a pipe test, one with native
loads, linted in `src/main/`, in `src/plain/`, at `src/preload.ts`, as a unit
test and as a pipe test, one with the free `require` and `module` and a computed
`createRequire`, linted at the same five places, and one for each loader, linted
at its path, where the native loads pass and one other line is refused. The
shared files are linted as if they lay in `src/main/`, in `src/plain/` and at
`src/preload.ts`, except that the one for rule 8 imports `electron` and leaves
out `src/plain/`. Every line must be reported exactly as its `@expect` says.

## C runtime imports

A clean Windows 10 or 11 has no Visual C++ runtime, so the shipped Rust programs
link it statically ([building.md](building.md), ADR-0025). After a build, one
command checks that they do:

```sh
python -I -B tools/ci/check_crt_imports.py --programs <target folder>/debug [FILE...]
```

`--programs` is the folder of a cargo build with the guardian, core, the audio
engine and shell A. The check takes their file names from `GUARDIAN`, `CORE`,
`AUDIO` and `SHELL` in `tools/dev/app_root.py` of the tree that `--root` names,
so it keeps no list of programs of its own. Files named after it are checked as
well, and either may be given alone. It reads the import table and the
delay-load import table of each file, PE32 or PE32+, with Python's standard
library, and reports there, in any case, the debug Universal CRT
`ucrtbased.dll` and every DLL of a Visual C++ runtime: a family name
(`vcruntime`, `msvcp`, `msvcr`, `msvcrt`, `msvcm`, `concrt`, `vccorlib`,
`vcamp`, `mfc`, `mfcm`, `mfcmifc` or `atl`) followed by a version and any
suffix, such as `vcruntime140_1.dll` or `msvcp140d.dll`, or `vcomp` followed
by a version and any suffix, and `vcomp.dll` and `vcompd.dll`, which have no
version. DLLs of that form that belong to Windows are not reported: names
ending in `_win` (its own C++ library) or `_clr0400` (the runtimes of the .NET
Framework), and `msvcp60.dll`, `mfc42.dll` and `mfc42u.dll`, as found in
System32 of clean Windows 10 and 11 installations. Older
runtimes that only the 32-bit SysWOW64 folder holds, such as `msvcrt40.dll`,
are reported, because the programs are 64-bit. The code is
`CRT_IMPORT` for the import table and `CRT_DELAY_IMPORT` for the delay-load
table. The Universal CRT itself (`ucrtbase.dll` and the `api-ms-win-crt-*` sets)
is a part of Windows and passes. A missing file, a file that is not a PE image
and one that ends inside its headers, its tables or a DLL name cannot be
checked: that is NOT RUN (exit 2), never a pass. For each file that it read, the
check prints the format and the DLLs of both tables, so the log shows what it
looked at. It reads the tables only: it does not see a DLL that a program loads
by name at run time, nor the DLLs that an imported DLL needs in turn.

The program that `GUARDIAN` names has one more rule, `WINDOW_IMPORT`: no library
of a window (`user32`, `gdi32`, `comctl32`, `shell32`, `dwmapi`, `uxtheme`,
`ole32`, `oleacc`) in its import table. It loads those that it uses at its first
call into them ([report-window.md](report-window.md#libraries)), so the
delay-load table may name them.

The unit tests (`tests/test_crt_imports.py`) build small PE images of both
formats, with and without the tables, damaged ones among them, and need no built
program. One more test reads the running Python on Windows, a program that a
real linker made.

In CI, the `baseline` job builds the programs and runs the check after the tests
of the audio engine. The steps before it have compiled what the four programs
use, so the build mostly compiles and links the programs themselves, in the
debug profile, which links the same release runtime as a release build. Shell A
builds in a command of its own,
`cargo build --locked --offline -p utai-shell-tauri`: with the same package
selected as in its test step, its dependencies get the same features and are
reused, which a build together with the other three programs could change. The
other jobs have not compiled Tauri, so there the check would cost a build of it.
The three programs of the test child, which an earlier step built, are checked as
file arguments.

The `ui` job runs the check on the program of shell B that
`run_shell_electron.py` assembled, Electron's own program, renamed, and on the
Node-API module beside it, `resources/utai-pipe.node`, which `utai-pipe-node`
builds with the build script of the programs above and which the check takes as
a file argument. Electron's DLLs beside the program are not checked.

## Writes outside the app root

The app writes only below its app root and its data root (ADR-0014). One command
runs a program and reports what was written elsewhere:

```sh
python -I -B tools/ci/check_outside_writes.py --inside APP_ROOT [--inside DATA_ROOT] -- COMMAND ...
```

1. **It looks** at `%USERPROFILE%`, `%PROGRAMDATA%`, `%TEMP%`, `%TMP%` and every key
   of `HKEY_CURRENT_USER`, and, without their subfolders, at the folders that hold the
   `--inside` folders and at the root of the system drive. It keeps the size and the
   last write time of each file, and the last write time of each folder and key. What
   cannot be read is tried again twice. It does not enter junctions and symbolic
   links, and prints each one that leads to a place that is not looked at.
2. **It waits 15 seconds** (`--quiet`) and looks again. What moved is the noise of the
   machine: it is printed and not judged. 15 is a first value.
3. **It runs the command**, waits for its end (`--limit`, half an hour) and looks
   again. Everything new, gone or changed is an `OUTSIDE_WRITE` (exit 1), unless it is
   noise or in the reviewed list `outside-writes.txt`. Its own lines have
   `%USERPROFILE%` and the like in place of the names of the user. The output of the
   command goes through as it is and can hold them.
4. **It checks itself in every run**: it writes and deletes a file in the temp folder,
   writes a file into the profile and a key below `HKCU\Software`, looks a last time
   and removes them. The noise and the list count here too, so a list that allows too
   much is noticed. If a program keeps it from removing something for more than a
   second, it says what to remove by hand.

The run proves nothing (exit 2), and its findings are printed all the same, when

- one of the three writes of step 4 was not seen or could not be removed;
- one look could read a folder or a key and another could not;
- the temp folder was noise, or an allowed file is new or gone in it, because then a
  file that came and went there cannot be seen;
- the command failed or did not end in time.

It compares two states and needs no rights, so it has limits:

- It does not know who wrote. Leave the machine alone while it runs.
- A file that came and went shows only as a changed folder, without its name. It does
  not show at all in a folder that is noise, or where something else is new or gone.
- It misses a write that keeps the size and puts the time back, and what a process
  writes after the command has ended.
- For a key it does not say which value changed.
- What no look can read is printed. Of a folder like that only its own time counts,
  and of a key nothing.

It keeps at most two looks at once. On a tree of 60,000 files in 10,000 folders,
with a warm cache, a look took 0.8 to 0.9 seconds, a run without the quiet time 3.6
seconds, and the run needed at most 79 MB more memory. For a million files of that
shape that would be about 15 seconds and 1.1 GB. A cold cache was not measured.

If the noise makes it useless, the next step is the event tracing of Windows, which
names the process of each write but needs an administrator.

| Where | Command | What it covers |
| --- | --- | --- |
| CI, job `baseline`, after the headless smoke | one more ordinary run of `ipc-bytes-smoke` | guardian, core and the audio engine |
| test machines, by hand | the runs of the [drill kit](drill-kit.md) for each shell | the shells and their browser engines |
| a clean virtual machine, for each new component (ADR-0014 item 19) | the smoke test of the component | the component |

In CI the step may fail without failing the job (`continue-on-error`), because the
noise of a runner is not known. After its first ten runs it blocks, or event tracing
replaces it.

The unit tests (`tests/test_outside_writes.py`) set the variables of all the places to
folders of their own and put a registry file of their own in place of
`HKEY_CURRENT_USER`. They look at nothing of the user.

## Version, error code and report text generation

```sh
python -I -B tools/ci/check_version.py --write
python -I -B tools/ci/gen_error_codes.py
python -I -B tools/ci/gen_report_texts.py
```

Version repair changes only JSON copies with two-space indentation, retained key
order and a final newline. Rust manifest inheritance must be fixed explicitly.
Build labels come from `--label` or `UTAI_BUILD_LABEL` and permit ASCII letters,
digits, periods and hyphens. A supplied empty label is invalid.

The error crate's build script calls `table_check.rs`, also used by its unit
tests. It checks both TSV headers, columns, names, statuses, parameters and code
uniqueness, then all error messages and action attributes in en, ja and zh. It
rejects undeclared variables, variable-set differences between languages and
unknown error messages, reporting all problems together. The Fluent subset is
column-zero message assignments, indented attribute assignments and continuation
lines, comments, and brace expressions containing variables. It is not a general
Fluent implementation. The standalone Fluent check additionally compares every
message's and attribute's variable set across every catalogue filename.

The build script emits rerun directives for every input and generates only code
identifiers and table data in `OUT_DIR/codes.rs`; it serializes no machine paths.
Release CI must still apply the source-path remapping of ADR-0018 item 25 to all
Rust debug information and compiler diagnostics. Rust debug builds alone do not
promise path-free debug information.

## Hook and history checks

```sh
git config core.hooksPath tools/hooks
python -I -B tools/ci/commit_msg.py --range BASE..HEAD
python -I -B tools/ci/commit_msg.py --all
python -I -B tools/ci/commit_msg.py --files MESSAGE...
```

The POSIX hook takes its root from `git rev-parse --show-toplevel` and uses
`UTAI_PYTHON` when set, otherwise `python`. Ensure the hook is executable on POSIX
when adding it to Git. The body and trailers are scanned even for merge, revert,
release and fixup subjects. Git comment lines beginning with `#` are removed.
Coauthor credits are allowed. Version strings, ADR references, common sample
formats and the Amazon/AWS storage service name are not internal session ids.
Uppercase gap, risk and checkpoint ids are checked as uppercase identifiers;
ordinary lowercase variables are not those identifiers.

`--extra-patterns FILE` on the commit or privacy check loads private regular
expressions, one per non-comment line. The file must be outside the repository.
Do not publish private pattern files. Git history checks fail operationally when
Git metadata is unavailable; a source archive cannot prove its original identities.

## Privacy allowances

```sh
python -I -B tools/ci/check_privacy.py --private-words WORDS --private-roots ROOTS --extra-patterns PATTERNS --range BASE..HEAD
python -I -B tools/ci/check_privacy.py --no-allow
python -I -B tools/ci/check_han_kana.py --no-allow
```

The private word and folder lists are external files, one entry per line, matched
without case. Environment user and computer names are always included. Words use
word boundaries; folder roots use literal substring matching. Matches are reported
by location and category without printing their values. Binary files have a NUL
byte in their first 8 KiB; other files must be readable UTF-8 text.
Expected author, committer and tagger values are in `project-identity.txt`.
Only the project identity passes metadata checks. Public no-reply addresses are
accepted in text; coauthor trailers accept the explicit AI and GitHub user
no-reply address forms. This is a shape-based secret scanner, not a replacement
for revoking a secret that was exposed.

`allow/privacy.txt` has four tab-separated fields: rule, location, selector and
review reason. It implements two contact-address policies for review:

- `sha256`: an exact repository-relative path and a SHA-256 digest. Only email
  findings in that file are exempt. A missing or changed file fails as a stale
  allowance. The font log currently uses this policy. Updating its contents
  requires reviewing the complete file and updating its digest.
- `glob`: a reviewed location glob with selector `email`. Only email findings
  there are exempt. This avoids digest updates for routine upstream changes,
  but every new matching file and contact address needs location review. No
  standing glob contact exception is enabled now.
- `token`: an exact design-token text in one exact design file. It suppresses
  only that token's email-shaped match, including its representation in this
  allow-list. Every new spelling or location needs another reviewed entry.
- `internal-token`: an exact musical pitch name in one exact design file.
  It suppresses only that legitimate pitch's identifier-shaped match. The
  remaining internal-identifier rules still apply to that file.

No contact allowance suppresses secrets, paths, private words or identities.
These policies implement the alternatives in ADR-0018's open question; choosing
a permanent project-wide third-party contact policy is still a review decision.

## Reviewed lists and native pins

All lists live in `tools/ci/allow/`; blank lines and `#` comments are ignored.
Changes need review of the underlying rule, rather than an attempt to silence a
failure. Keep entries narrow and remove them as their reason stops applying.

| File | Entry and review condition |
| --- | --- |
| `han-kana.txt` | exact relative path, tab, reason; the file must exist and still contain a scanned character |
| `prerelease.txt` | kind (`cargo`, `npm`, `uv`), package, exact version, reason, separated by tabs; ADR-0019 item 2's optional experimental, tested and mirrored requirements still apply |
| `guardian-deps.txt` | one crate name per line; includes every direct and transitive normal dependency, all targets |
| `no-tests.txt` | kept by hand, no tool writes it: one package without tests per line; remove an entry when tests are added |
| `privacy.txt` | the reviewed rules described above |
| `process-end.txt` | exact relative path, tab, reason; the file must lie in the scope of the check and still end a process |
| `process-crash.txt` | the same; the file must still start a thread in another process. It names one file, and a second one needs a reason why the first cannot serve |
| `process-job.txt` | the same; the file must still create a job. It names one file, and a second one needs a reason why the first cannot serve |
| `outside-writes.txt` | pattern, tab, reason; the pattern is matched with the path of a file, folder or registry key as `check_outside_writes.py` prints it, without regard to case, and a `*` also matches separators. Where the tool prints `%USERNAME%`, a pattern may have that or the text itself, for a user whose name is part of a usual folder name. A line needs a run that has shown the write, and the same words in the user documentation (ADR-0014 item 19a) |

`toolchain-pins.toml` records `unpinned` for the MSVC toolset and Windows SDK:
ADR-0024 decides that they are reported, not pinned. The check reports detected
versions and a note; it does not invent a pin. A value here needs a new ADR. A real pin fails on a different
or undetected version. Detection first uses `VCToolsVersion` and
`WindowsSDKVersion`, then vswhere and the toolset default file, or the Installed
Roots registry key and installed SDK include directories. Detection restrictions
are printed explicitly.

## Tests and positive controls

The headless process command is:

```sh
python -I -B tools/ci/run_ipc_smoke.py --work ../ipc-smoke-work
```

It always builds the diagnostic guardian, core and audio with the harness and
test child, builds a separate leaking audio control, builds the `utai-harness`
tests with `diag-programs` under the build limit and then runs them, and
checks both complete real runs. Its work folder must be
outside the repository and carry its own marker. Steps have deadlines and new
output files; timed-out steps are ended through held process objects, without
a pid scan. Step output is printed with placeholders for local paths, and a
`result.json` that holds one of those paths is a finding. The run folders need a
short parent; `--runs` names one if the work folder or the target folder lies
too deep. See `harness.md` for that limit, verdict rules, controls and
limitations. The `baseline` job runs it after the
diagnostic audio tests, preceded by Clippy of the harness with `diag-programs`
and of audio with `diag,leak-samples`, with its work folder in the runner's
temporary folder.

The file tests on other file systems are:

```sh
python -X utf8 -I -B tools/ci/run_storage_volumes.py --work ../storage-volumes-work
```

It makes one virtual disk of 300 MB after the other with `diskpart`, formatted with NTFS, FAT32 and exFAT, and runs the
tests of `utai-storage` on each. The three tests that the crate ignores otherwise follow: two fill the disk, the last one
detaches it. A test that fails, or a run without a test, is a finding. Without administrator rights, or when a disk cannot
be made, the result is NOT RUN with the reason (exit 2). The disk is detached and its image deleted in every case. The
`baseline` job runs it, since the hosted runner has the rights; `run_all.py` does not. `--tests FILE` takes a built test
program instead of building one, for a machine without Rust.

```sh
python -I -B tools/ci/run_tests.py --python
cargo build --locked --offline --workspace
cargo test --locked --offline --workspace
cargo fmt --all --check
cargo clippy --locked --offline --workspace --all-targets -- -D warnings
cargo clippy --locked --offline -p utai-shell-tauri --features diag --all-targets -- -D warnings
cargo test --locked --offline -p utai-shell-tauri --features diag
cargo clippy --locked --offline -p utai-guardian --features diag --all-targets -- -D warnings
cargo build --locked --offline -p utai-test-child
cargo test --locked --offline -p utai-guardian --features diag
cargo clippy --locked --offline -p utai-core --features diag --all-targets -- -D warnings
cargo build --locked --offline -p utai-guardian -p utai-stand-in-audio
cargo test --locked --offline -p utai-core --features diag
cargo clippy --locked --offline -p utai-audio-engine --features diag --all-targets -- -D warnings
cargo test --locked --offline -p utai-audio-engine --features diag
```

The last ten cover the `diag` features of the shell, the guardian and core,
which accept the diagnostic methods of the contract, and of the audio engine,
which admits a test session and records its output to a file. None is ever part
of a release; the workspace commands build all four without the feature. The
guardian's tests start the three programs of the test child from the same target
folder, so they are built first. One test of core starts the guardian with the
stand-in audio process, so both are built before core's tests.

The tests of the harness and of the drill kit refuse to make a run folder if
`<target>/tmp` has more than 70 bytes. In a deep checkout, set
`UTAI_HARNESS_RUNS` to a short existing folder outside the repository, or use a
short `CARGO_TARGET_DIR`. The drill kit's tests leave their run folders in the
folder that you named, see [drill-kit.md](drill-kit.md).

The single workspace list is `WORKSPACES` in `tools/ci/_common.py`. Locked,
offline resolution and cargo-deny run separately for every listed workspace,
with a result line for each. `check_han_kana.py` scans PowerShell `.ps1` files
as well as the other source extensions.

`run_tests.py --workspace tools/drill-kit` runs only that workspace's Rust
tests and keeps the rule against packages with zero executed tests. Each
entry of `no-tests.txt` belongs to the listed workspace containing that package.
Root testing knows the other workspaces' package names, so a kit exception is
not stale at the root. The selected workspace judges its zero-test exception;
the baseline also runs the kit's tests with this option. Unknown names are
stale. `run_tests.py --python` runs only the Python tests, and without an option
the root's Rust tests and then the Python tests run.

`run_drill_kit.py --work WORK` checks the format of and lints the kit (all targets and both
test features), always builds diagnostic guardian/core/audio, test-child and
stand-in-core from the root, builds the exact plain and `programs` test
configurations in separate steps under a 900-second build limit, and
compile-checks `machine` in its own named step before running plain tests
and `programs` under their 600-second
limits, then runs one round of the crash matrix (`slice-e2e crash`, under a 240-second limit) with the
programs that it built, and cargo-deny bans, licences and sources. Cargo runs in the workspace it checks. It shares
the smoke runner's bounded step runner, redaction, folder preparation and
`--runs` option, using its own marker. New `step.<id>.<name>.log` files remain in WORK. A failed
step is a finding; a deadline is NOT RUN. Machine tests are never run here.

`run_tests.py` uses Cargo metadata target names to attribute unit and doc-test
results to packages, including binary targets whose name differs from their
package. Missing results fail separately from zero results. Ignored and filtered
tests are not executed tests.
A test program that fails does not stop the ones after it, so that one run shows every failure.

A Rust test must not fail because the machine is busy. Its limit against a hang is long, 60 seconds or more but well below
the limit of the whole run (`utai_harness::HANG` for the harness and the kit), and a test that goes well never comes near
it. A test that is about a limit of time does not race with the machine: a stand-in says that it is there before the time
begins and holds its answer until it is told, or the test sets the clock. No test asks for an upper bound of the time that
something took, unless nothing else can show what it is about.

The Python tests are the files `test_*.py` in `tools/ci/tests`. Each file runs in a process of its own
(`_test_file.py`), and `TEMP` and `TMP` name a folder of its own there. Programs that its tests started and left behind
end with that process. Four files run at the same time. They mostly wait for the programs that they start, so this also
suits a machine with two processors, and all of them together need less than 1 GB of memory. The output of a file is
shown in one piece, in the order of the names, below a line that starts with `==` and has the file's name, its counts
and its time. The findings name the file:

- `TEST_PYTHON`: a test failed, or the file cannot be loaded. The reason is in the output of the file.
- `TEST_PYTHON_CRASH`: the process of the file ended before its tests were over, or with another exit code than 0.
- `TEST_PYTHON_LIMIT`: the file ran for 600 seconds. It was ended with the programs that it had started.
- `TEST_PYTHON_ZERO`: the file has no tests, or no file ran a test. Skipped tests are counted, and they did not run.

A file whose process cannot be started, for example because memory is short, is NOT RUN with its name, and the report
still has the findings of the others.

Because other files run beside it, a test uses no fixed folder, port or name: it takes a folder from `scratch()` of
`support.py` and a free port from Windows. How fast the machine is may not decide about a test. One that needs a program
to exceed its limit of time uses `popen_until()`, which lets the limit count from the moment the program is ready. One
file alone runs with `python -I -B -m unittest discover -s tools/ci/tests -p test_version.py -v`.

The positive controls are checked-in fixture trees under `tests/fixtures/`,
isolated workspaces with committed offline locks, and temporary external copies
for controls that modify files. `tests/prepare_fixtures.py --root DIR` can
regenerate deterministic fixtures and their offline locks intentionally; normal
test runs do not regenerate tracked inputs. Fixture builds use a `fixtures`
folder inside `CARGO_TARGET_DIR`, or `target-fixtures` beside the repository when
it is unset. Temporary trees go in the configured temporary folder, there in `utai-tests-*`
if `run_tests.py` runs the tests, and are removed
after each test; set `UTAI_KEEP_TEST_TMP=1` to keep them for inspection. Reserved device-name tests exercise injected
listings and actual scratch files and folders, using extended paths on Windows
to make the names literal. `check_reserved_names.py --tree DIR` checks all file and folder names
in a future packaged application, including empty folders, without ignore rules.

## Continuous integration

`.github/workflows/ci.yml` runs three jobs, `baseline`, `ui` and `drill-kit`,
on GitHub's hosted `windows-2025` runner for every push, pull request and manual start. A
pull request checks out its head commit rather than GitHub's merge commit, so
the identity check sees only commits written for the change. The `baseline`
job:

1. checks out the full history without keeping the token;
2. installs Python 3.13.15;
3. sets `CARGO_TARGET_DIR`, `UTAI_NOTICES` and `UTAI_TOOLS` to folders in the
   runner's temporary folder;
4. downloads the cargo-deny 0.20.2 and cargo-about 0.9.2 release archives and
   compares their SHA-256 with the values in the workflow before using them;
5. installs the channel of `rust-toolchain.toml` with rustup;
6. prints runner session facts: whether the process is interactive, its session
   id and whether a desktop shell is running;
7. runs `cargo fetch --locked`, then `run_all.py --range HEAD` (including
   locked, offline resolution, test counts and cargo-deny for every listed
   workspace), format, Clippy, the file tests on small volumes
   (`run_storage_volumes.py`), Clippy and the tests of the shell with its `diag` feature, Clippy of the
   guardian with its `diag` feature, the build of the test child, the tests of
   the guardian with its `diag` feature, Clippy of core with its `diag`
   feature, the build of the guardian and the stand-in audio, the tests of core
   with its `diag` feature, Clippy and the tests of the audio engine with its
   `diag` feature, Clippy of the harness with `diag-programs` and of the audio
   engine with `diag,leak-samples`, the headless smoke and its leaking control
   (`run_ipc_smoke.py`), one more ordinary run of that smoke under
   `check_outside_writes.py`, which does not fail the job yet, the build of the
   shipped programs (shell A, then the
   guardian, core and the audio engine) and the check of their C runtime
   imports and those of the test child, and the advisories check.

The `ui` job checks out the commit, installs Python 3.13.15, the Node.js
version of `.node-version` (without setup-node's package cache) and the channel
of `rust-toolchain.toml`, prints the tool versions and runs `run_ui.py` with its
work folder in the runner's temporary folder. It then runs `cargo fetch --locked`,
builds, in debug, the guardian, core, `stand-in-core` and the pipe module of
shell B (`utai-pipe-node`) into a target folder in the
runner's temporary folder, takes Electron's release archive of the version in
the workflow's `SHELL_ELECTRON_VERSION` from the Actions cache, whose key is the
archive's file name, or downloads it from Electron's release on GitHub when the
cache has none, and runs `run_shell_electron.py` with another work folder, the
folder of the programs and the archive, and then `check_crt_imports.py` on the
assembled program of shell B and its module `resources/utai-pipe.node`. The
workflow keeps no hash of the
archive: `electron_package.py` compares it with the one that the locked npm
package names. `npm ci`
downloads the locked packages from the npm registry and checks them against the
integrity hashes of the lock. Both scripts run with `python -X utf8`, because the
Node tools print non-ASCII symbols; the scripts escape them only on a console
that cannot encode them.

The `drill-kit` job installs the pinned Python and Rust tools and the same
checksum-verified cargo-deny archive as baseline, fetches both Cargo locks,
and runs `run_drill_kit.py` with external build/work folders. It runs pure
judges, real-file watches, diagnostic process rehearsals, including the
PowerShell protocol tests, and the crash matrix. Then it runs
`check_crt_imports.py` on `slice-e2e.exe` and `shell-screen.exe`. It never runs the `machine` target or
drives a real WebView2 page in CI.

Actions are pinned by full commit SHA with the release tag in a comment. A new
action, runner label, Python or tool version is a reviewed change of the SHA or
hash in the workflow. The summary runs with `python -X utf8` because the runner's
legacy code page cannot print every character; the child checks print ASCII.

The advisories check runs only in CI, because it fetches the RustSec database.
Besides checking out the commit and the setup steps that download tools, the
toolchain, the crates and Electron's release archive, it and the package installs of `run_ui.py` and
`run_shell_electron.py` are the only steps that need the network. A new advisory can turn an
unchanged commit red; that is intended.

Hosted images are rebuilt every week and change Visual Studio versions: on
2026-11-20 GitHub announced that its Windows Server 2025 images had been
upgraded to what it then called Visual Studio 2027, and that the
version-specific Visual Studio 2026 labels would begin deprecation on
2026-12-01; on 2026-12-03 it explained that this was version 18.12 of Visual
Studio 2026, whose rename Microsoft had paused. The MSVC toolset and Windows
SDK therefore stay unpinned here, and the toolchain check reports what the
runner has. A real pin needs a side-by-side toolset that the image keeps, a
toolset installed on every run, or a runner whose image the project controls;
ADR-0024 decides against all three.
On 2026-12-10 the label resolved to the Visual Studio 2026 image, with MSVC
toolset 14.52.37025 and Windows SDK 10.0.26100.0. The job ran in an interactive
session with a desktop shell, so windowed shells can probably start there; no
window has been opened yet.

The design tools in `docs/design/tools/` do not run in CI. They render
screenshots with a headless browser, and the generated `docs/design/shots/states/`
folder is not tracked, so `check_sources.py` reports missing screenshots on a
clean checkout. They run by hand when the design changes. The one exception is
the variable generator of `build_kit.py`, which `gen_ui_tokens.py --check` calls.

The real-time lint is a list-based tripwire, not a proof that arbitrary Rust code
cannot allocate or free. The separate sixty-second real-time allocation/free
test is the backstop for allocations and frees. Removing whole crates is outside
the lint's file-based scope; an existing engine or output crate must keep its
real-time root module.

The drill runner prints `rustc -V` from the kit directory and compares it
with the root pin. Intermediate and workspace-local toolchain or Cargo
configuration overrides are refused; the root's pinned rust-toolchain.toml
is the inherited authority. Shared deny tables must equal the root policy
except bans and advisories; graph may be absent or equal. Lock comparisons
include registry, sparse and Git sources, with the source itself in the key.
A direct dependency may not select another registry.

The kit's plain test output is counted by run_tests.py's parser. The programs
target has its own zero-executed rule, even when the package ran other tests.
Ignored and filtered tests never satisfy either rule. Baseline job rows carry
their working directories explicitly, including one cargo-deny row per
workspace. The output table sizes its name column to the longest job name.

Before running either drill test step under its 600-second test limit, the
runner builds that exact Cargo test configuration under the 900-second
build limit: cargo test --locked --offline --no-run, then the same with
--features diag-programs --test programs. A separately named machine-build
compile-checks only the machine target with its machine feature and never
executes it. Cargo features belong to the compilation hash, so a build with
both features does not prepare either test step. Controls require an
identical preceding no-run command for each test command; retained runner
logs must show no Compiling utai-drill-kit inside tests or programs.

Diagnostic rehearsals additionally cover persistent attach/poll driver
lifetimes, missing readings, first-stopped observer duration and whole-start
control judgement. Pure startup and run-sequence controls use made-up log
times and starts, with no wait for a real child. Skipped starts remain exit-4
missing evidence in run.json; a diagnostic-build refusal stops later starts.
