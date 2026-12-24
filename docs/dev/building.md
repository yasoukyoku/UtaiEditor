# Building

This document describes how to build UtaiEditor from a clone of this repository on Windows 10 or 11 (x64). So far the repository holds a skeleton: Rust crates that compile to empty libraries and programs, and a UI package (React with Vite, ADR-0023) whose window shows nothing yet, together with its lint rules and their controls. The pinning rules themselves are owned by ADR-0019; where build outputs go is set by ADR-0018 item 3.

[guardian.md](guardian.md) describes launch plans, process supervision and the test child.
[report-window.md](report-window.md) describes the window with which the guardian's program speaks to the user.
[core.md](core.md) describes the core process, document commands, export tasks and stand-in audio.
[crash-capture.md](crash-capture.md) describes what a crash leaves behind and the formats that crash capture shares.
[storage.md](storage.md) describes how files are read and written, and what that promises on which file system.

## Toolchains

| Tool | Pin | Pinned in |
| --- | --- | --- |
| Rust | 1.100.1 (stable), components rustfmt and clippy, target `x86_64-pc-windows-msvc` | `rust-toolchain.toml` |
| Node.js (UI build) | 26.14.0 | `.node-version` and `engines` in `ui/package.json` |
| MSVC linker and Windows SDK | Needed for linking. Not pinned (ADR-0024): `python -I -B tools/ci/check_toolchain.py` prints the versions it detects, and CI prints them in the log of every run, including runs that build a release. | - |

Install the Rust toolchain with rustup:

```
rustup toolchain install 1.100.1 --profile minimal --component rustfmt --component clippy --target x86_64-pc-windows-msvc
```

## Selecting Rust 1.100.1

rustup takes the toolchain from `rust-toolchain.toml` in the current working directory or one of its parents. It does not look at the folder given with `--manifest-path`.

- With the repository root (or any folder inside the working tree) as the working directory, plain `cargo` uses 1.100.1, unless something with higher precedence overrides the file: a `+toolchain` argument, the `RUSTUP_TOOLCHAIN` variable, or a directory override set with `rustup override set` on the repository root or a folder inside it. Keep these unset for the repository.
- With a working directory outside the repository, plain `cargo` uses whatever rustup selects for that folder (another `rust-toolchain.toml` in its parents, a directory override, or the default toolchain), which may be another version. Select the pin explicitly, for example `cargo +1.100.1 build --locked --manifest-path <repository>/Cargo.toml`, or set `RUSTUP_TOOLCHAIN=1.100.1` for that one process. CI asserts that `RUSTUP_TOOLCHAIN` and `RUSTC_BOOTSTRAP` are unset (ADR-0019 item 3), so the variable is for local use only. Even then `.cargo/config.toml` is not read from the repository (rule 1 below), so prefer the repository root as the working directory.

Check the result with `rustc -V` from the same working directory and environment; it must print `rustc 1.100.1`.

## Build outputs stay outside the working tree

The Cargo target folder, `node_modules` and all other build outputs live outside the working tree, so that editor file watchers do not exhaust memory (ADR-0018 item 3).

- Set `CARGO_TARGET_DIR` in the environment of the shell or script that runs cargo, pointing to a folder outside the working tree. Never set it in tracked configuration such as `.cargo/config.toml`, and never write a local path for it into any tracked file, because tracked files contain no local paths (ADR-0018 item 23). A tracked script may only derive it from an environment variable, such as the temporary folder of a CI runner.
  - PowerShell: `$env:CARGO_TARGET_DIR = "<folder outside the working tree>\target"`
  - Command Prompt: `set CARGO_TARGET_DIR=<folder outside the working tree>\target`
  - Git Bash: `export CARGO_TARGET_DIR="<folder outside the working tree>/target"`
- Without the variable, cargo writes `target/` into the repository root. The entries in `.gitignore` (`/target/`, `/build/`, `/dist/`, `/out/`, `node_modules/`) are only a safety net.
- Outputs that later work adds (UI bundles, packaged application folders, `*.tsbuildinfo` files, download caches, the output of trial `cargo vendor` runs) also go outside the working tree. Where vendored sources finally live is an open question in ADR-0019. This document will say for each how it is pointed there, using only relative paths or environment variables.

## Three rules for cargo

1. **Run cargo with the repository root as the working directory.** Cargo reads `.cargo/config.toml` from the working directory and its parents, not from the folder given with `--manifest-path`, and rustup finds `rust-toolchain.toml` the same way. A build started from outside the repository with `--manifest-path` silently uses other settings: for example, it would miss a source replacement for vendored crates or a path remapping, and a check such as "the offline build passes" would then test the wrong configuration. In scripts, set the working directory of the child process (for example `cwd=` in Python's `subprocess`) instead of changing directory in the calling shell. The repository has no `.cargo/config.toml` yet.
2. **Give each copy of the repository its own `CARGO_TARGET_DIR`.** Copies that share a target folder can reuse each other's build results, so paths compiled into binaries, such as `env!("CARGO_MANIFEST_DIR")`, can point at another copy.
3. **Do not keep modification times when you copy changed source files into a build tree.** Cargo decides what to rebuild from modification times, so a copied file that keeps an older time can be skipped. PowerShell `Copy-Item` and `cp -p` keep the time; use `cp` without `-p`, or write the bytes. Then check that the build output shows a `Compiling` line for each changed crate.

## Rust commands

Run these from the repository root, with `CARGO_TARGET_DIR` set:

```
cargo build --locked --workspace
cargo test --locked --workspace
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
```

Every build uses `--locked`, so a build never changes `Cargo.lock` (ADR-0019 item 3). Clippy warnings fail the check (`-D warnings`). After changing a dependency in a `Cargo.toml`, update the lock with `cargo update --workspace`, which leaves the existing entries alone, and commit `Cargo.lock`.

## How the programs link the C runtime

A clean Windows 10 or 11 has the Universal CRT (`ucrtbase.dll`), which is a part of Windows, but not the Visual C++ runtime (`vcruntime140.dll` and the other DLLs of the Visual C++ Redistributable). A Rust program for `x86_64-pc-windows-msvc` imports `vcruntime140.dll` unless told otherwise, and on a clean Windows it does not start (0xC0000135: a DLL was not found). So the shipped programs link the C startup files and the VC runtime statically and the Universal CRT dynamically, the hybrid CRT (ADR-0025):

- The guardian, core and the audio engine each have a build script (`build.rs` in `crates/utai-guardian`, `crates/utai-core` and `crates/utai-audio-engine`) that calls `static_vcruntime::metabuild()`. That crate is a build dependency of each of them, pinned in `[workspace.dependencies]` of the root `Cargo.toml`. It gives the linker arguments to the programs and tests of its package, and returns at once for a target other than MSVC.
- `crates/utai-crash` has the same build script and build dependency for its tests only, so that they meet the C runtime of the shipped programs ([crash-capture.md](crash-capture.md)). Cargo gives the linker arguments to no program that uses the crate; core, the audio engine and shell A, which start crash capture first in `main`, get them from their own build scripts, above and below.
- `workers/test-child` has them too, although none of its three programs ships. `test-child` crashes in the C runtime of the shipped programs and also runs on a clean Windows, as `test-third-party` does. `test-missing-dll` has to lack only the DLL that it names: a missing `vcruntime140.dll` would end it with the same code. CI checks all three like the shipped programs, as file arguments.
- `tools/drill-kit` has them for its programs `slice-e2e`, whose crash matrix also runs on a clean Windows, and `shell-screen`, which runs in test machines ([drill-kit.md](drill-kit.md)). It is a workspace of its own, so it pins the crate itself, at the version of the root. CI checks both programs in the `drill-kit` job.
- Shell A gets the same from `tauri_build::build()`, which calls `static_vcruntime::metabuild()` unless something sets `build.windows.staticVCRuntime` to `false` (the default is `true`): `tauri.conf.json`, a platform file such as `tauri.windows.conf.json`, or the variable `TAURI_CONFIG`, which the Tauri command line sets for `--config`. The deprecated variable `STATIC_VCRUNTIME`, when it is set, decides instead, and only `false` turns the call off. Set none of them. tauri-build does not run again when `STATIC_VCRUNTIME` changes, so after changing it run `cargo clean -p utai-shell-tauri` before the next build.
- Shell B is Electron's own program, renamed, which imports and delay-loads no Visual C++ runtime DLL, with our Node-API module beside it as `resources/utai-pipe.node`, a DLL of ours (below). CI checks the assembled program and the assembled module in the `ui` job ([ci.md](ci.md)); Electron's other DLLs beside the program are not checked.
- Every other binary that ships follows ADR-0025 item 1: it ships the Visual C++ runtime DLLs that it imports app-local, or imports none. A new Rust program that imports none gets the same build script and build dependency; name it in `tools/dev/app_root.py`, as `GUARDIAN`, `CORE`, `AUDIO` and `SHELL` are, and add the name of that variable to `PROGRAMS` in `tools/ci/check_crt_imports.py`, so that the check below covers it.
- A DLL of ours, such as shell B's Node-API module `utai_pipe_node.dll` (`crates/utai-pipe-node`), is checked by passing it to `check_crt_imports.py` as a file argument, not through `PROGRAMS` or `tools/dev/app_root.py`, which name the programs of an app root. CI passes the assembled copy, `resources/utai-pipe.node` of shell B, in the `ui` job.
- The workspace does not set `-C target-feature=+crt-static`, in `.cargo/config.toml` or in `RUSTFLAGS`: it would link the Universal CRT statically too, it would change how `cc` compiles every C dependency of the workspace, and a `RUSTFLAGS` in the environment replaces the `rustflags` of a configuration file, so the setting could silently go missing.
- Rust links the release libraries of the C runtime in the debug profile too, so a debug build imports the same runtime DLLs as a release build.

To see what a build imports, build the programs and run the check that CI runs ([ci.md](ci.md)):

```
cargo build --locked -p utai-shell-tauri
cargo build --locked -p utai-guardian -p utai-core -p utai-audio-engine
python -I -B tools/ci/check_crt_imports.py --programs <CARGO_TARGET_DIR>/debug
cargo build --locked -p utai-pipe-node
python -I -B tools/ci/check_crt_imports.py <CARGO_TARGET_DIR>/debug/utai_pipe_node.dll
```

It prints the DLLs that each program imports and delay-loads, and fails on a DLL of the Visual C++ runtime. It also fails if the guardian has a library of its report window in its import table: the build script of `crates/utai-guardian` makes the linker load those late and embeds the manifest of the window ([report-window.md](report-window.md#libraries)).

## Application drill workspace

`tools/drill-kit` has its own Cargo workspace, lock and cargo-deny policy. Run
Cargo from that folder; it inherits the repository's pinned toolchain. Use the
same external `CARGO_HOME`, `CARGO_TARGET_DIR`, `TMP` and `TEMP` as the product.
This is the exception to the repository-root working directory in rule 1:
always use the root of the workspace being checked as Cargo's working directory.

```sh
cargo build --release --locked --offline
cargo test --locked --offline
cargo clippy --locked --offline --all-targets --features diag-programs,machine -- -D warnings
```

From the repository root, `python -I -B tools/ci/run_drill_kit.py --work WORK`
also builds the diagnostic programs needed by integration tests before running
them. It does not run tests that need a desktop or sound device. See
[drill-kit.md](drill-kit.md) for the boundary between pure and machine checks,
and for what to do when the target folder is too deep for the run folders.

## UI (Node.js)

- Check the Node.js version with `node --version`; it must print `v26.14.0`. npm treats `engines` as advisory unless `engine-strict` is set, so a mismatch only prints an `EBADENGINE` warning and does not stop `npm ci`.
- Install with `npm ci` only, so that `ui/package-lock.json` is used exactly as committed (ADR-0019 item 4). To change dependencies, write exact versions into `ui/package.json` (no `^`, `~`, `>=`, `*`, `x` or `latest`), run `npm install --package-lock-only --ignore-scripts` in a copy of `ui/` outside the working tree (see the next item), and copy `package.json` and `package-lock.json` back.
- `node_modules` and the UI bundle go outside the working tree. `python -I -B tools/ci/run_ui.py --work <folder outside the working tree>` does this for you: it copies the tracked files of `ui/` (and the few files beside it that the UI checks read) into `<folder>/tree`, runs `npm ci --ignore-scripts` there, and builds into `<folder>/dist`; [ci.md](ci.md) lists everything it checks. It refuses a folder inside the repository, and a folder that is not empty unless an earlier run marked it. Run it again after the files in `ui/` change; it keeps the installed packages while the lock file and the Node.js version stay the same.
- By hand, the same layout works: copy `ui/` to a folder outside the working tree, run `npm ci --ignore-scripts` there, and build with `npm run build -- --outDir <folder outside the working tree> --emptyOutDir`. Vite's default output folder, `ui/dist`, would be inside the working tree in a plain checkout.
- A directory junction from `ui/node_modules` to a folder outside the working tree is not used. Git follows the junction and lists `ui/node_modules/` as an ignored folder, so the tree no longer passes the check below, and other tools that walk the working tree may follow it as well.
- No package of the current lock needs an install script on Windows (the only one, `fsevents`, is macOS-only and optional), so installs run with `--ignore-scripts`. A new dependency that needs one is a reviewed change.
- The type check runs `tsc` with `noEmit`, so it writes no `*.tsbuildinfo` file.
- `run_ui.py` runs the build and the lint controls with `node` directly (`node node_modules/vite/bin/vite.js build ...`), not through `npm run`, because npm's `.cmd` launcher passes its arguments through `cmd.exe`, which rewrites characters such as `&` and `%` in a path.
- The development server (`npm run dev` in the copy) gives the `<style>` elements it injects a fresh nonce and adds that nonce to `style-src` in the page's Content Security Policy; without it the page's `style-src 'self'` would block the CSS. Built pages keep their policy unchanged, and the configuration inlines no asset as a `data:` URL.
- npm keeps its cache per user, outside the working tree.

## Shell B (Electron)

- `shell/electron` has a lock of its own and is installed and checked like `ui/`: `python -I -B tools/ci/run_shell_electron.py --work <folder outside the working tree> --programs <CARGO_TARGET_DIR>/debug --electron <zip>` copies it, with the files of `ui/` and `protocol/` that it uses, into `<folder>/tree` and installs there ([ci.md](ci.md)). Its pipe tests start programs of a debug build, so build them first with `cargo build --locked -p utai-guardian -p utai-core -p utai-stand-in-core -p utai-pipe-node` (the last is shell B's Node-API module, which Cargo writes as `<CARGO_TARGET_DIR>/debug/utai_pipe_node.dll`); the zip is Electron's release archive, as for `electron_package.py` below, and the run also bundles, assembles and starts the program in `<folder>`. Give it a folder of its own: a run clears the packages that `run_ui.py` installed in its folder, and the other way round.
- In `<folder>/tree/shell/electron`, `node node_modules/vite/bin/vite.js build --outDir <folder outside the working tree> --emptyOutDir` bundles the two scripts, `main.cjs` and `preload.cjs`.
- `python -I -B tools/dev/electron_package.py --electron <zip> --package <folder>/tree/shell/electron --build <scripts> --module <CARGO_TARGET_DIR>/debug/utai_pipe_node.dll --out <new folder>` assembles the program. It downloads nothing: the zip is Electron's release archive `electron-v<version>-win32-x64.zip` of the locked version, and the script refuses it unless its SHA-256 is the one in the installed package's `checksums.json`. The module goes to `resources/utai-pipe.node` beside the archive, and its SHA-256 into the archive as `native.json`; without it the script refuses to start. `tools/dev/app_root.py --shell electron --runtime <that folder>` lays it into an app root, and [shell-electron.md](shell-electron.md) describes the rest.

## Starting a build

`tools/dev/app_root.py` assembles an app root outside the working tree from the programs, a web engine and the pages ([shell.md](shell.md#running-it), [shell-electron.md](shell-electron.md#running-it)). `UtaiEditor.exe` in that folder starts everything, with a double-click or from a command line, and needs no arguments: the script writes `app/current.json`, which names the version to start ([guardian.md](guardian.md)). The harness and the drill kit write launch plans of their own and pass them with `--plan`.

## Checking that the working tree stays clean

A build adds nothing to the output of `git status --porcelain` (on a clean checkout it prints nothing), and `git status --porcelain --ignored` lists no build outputs (`target/`, `build/`, `dist/`, `out/`, `node_modules/`, `*.tsbuildinfo`, bundles). The design tools render `docs/design/shots/states/` and `docs/design/fonts/candidates/` on demand; these and `__pycache__/` folders are allowed in that list. Plain `git status` does not show ignored files, so always check with `--ignored`.
