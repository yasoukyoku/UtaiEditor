The web frontend that the UI shell loads (ADR-0015): pages, the shell bridge and the clock reader, shared by the shell candidates. It uses React with Vite and TypeScript (ADR-0023); the window shows nothing yet.

- `index.html`: the window page, with its Content Security Policy (UI audio lint rule 9).
- `src/main.tsx`: the window entry. Its first statement imports the runtime tripwire, `src/tripwire/` (rule 11).
- `src/bridge/`: the parts of the shell bridge that both shells share: the reader of the engine's clock record (ADR-0003 item 7b), the mapping from `performance.now()` to the system counter, and the JSON-RPC client of the window (ADR-0015 item 7), which `shellBridge.ts` puts together; and `logFollower.ts`, which reads the log files through core for a page. `webView2Port.ts` is the message port of the Tauri shell, and `webView2Clock.ts` takes and releases the shared buffer with its clock record. `src/playhead/` holds the playhead position that follows from the clock record and the system counter (ADR-0008 item 19). Modules that Node tests load import each other with the `.ts` extension, because Node does not resolve any other.
- `src/lyric/commitsLyric.ts`: which key press commits the text of a lyric field, safe for input methods (rule 17).
- `src/generated/`: generated files; do not edit them. `tokens.css` comes from `tools/ci/gen_ui_tokens.py`, the protocol and error code files from their generators in `tools/ci/`.
- `src/kit/`: the control kit, the only place for native form controls (ADR-0016 item 5); not started.
- `lint/`: the rule lists and local rules of the UI lint (docs/dev/ui-audio-lint.md, ADR-0023 item 3).
- `tests/lint-controls/`: positive controls of the lint, run by `scripts/check-lint-controls.js`.
- `tests/bridge/`: tests of the bridge; those of the clock record use the shared vectors in `protocol/vectors/`.
- `tests/tripwire/`: tests of the tripwire.
- `test-pages/slice/`: a page for tests (docs/dev/shell.md) with the first setting, the language of the interface, with what the user has to know and can choose when core has no document or has kept a file of it, and with a notice when a Play was not taken (docs/dev/core.md). `texts.ts` reads the simple part of Fluent that `locales/` uses today; the product will use `@fluent/bundle` (ADR-0016 item 15). `tests/slice/` tests both without a browser.
- `test-pages/log/`: a page for tests that lists the log files and shows, follows and pages back through one chain of them, read through core (docs/dev/logs.md). Its logic is `src/bridge/logFollower.ts`, which `tests/bridge/logFollower.test.ts` runs against a fake core.
- `test-pages/clock/`: a page for tests that shows how the clock record reaches a window (docs/dev/shell.md). `probe.ts` is what it knows and does, and `pattern.ts` the records that a test writes on purpose; `tests/clock/` runs both without a browser.
- `test-pages/lyric/`: a page for tests of input methods (docs/dev/shell.md). `mountLyric.tsx` takes the key handler as an argument; the page passes `src/lyric/commitsLyric.ts`. `tests/lyric/` tests the handler and the page's logic without a browser.

Build outputs and `node_modules` stay outside the working tree. Run the UI checks that need Node.js with `python -I -B tools/ci/run_ui.py --work <folder outside the repository>` from the repository root; the Python checks of the UI (tokens, Content Security Policy, tripwire imports) run in `tools/ci/run_all.py`. See docs/dev/building.md and docs/dev/ci.md.
