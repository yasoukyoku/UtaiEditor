The web frontend that the UI shell loads (ADR-0015): pages, the shell bridge and the clock reader, shared by the shell candidates. It uses React with Vite and TypeScript (ADR-0023); the window shows nothing yet.

- `index.html`: the window page, with its Content Security Policy (UI audio lint rule 9).
- `src/main.tsx`: the window entry. Its first statement imports the runtime tripwire, `src/tripwire/` (rule 11).
- `src/generated/`: generated files; do not edit them. `tokens.css` comes from `tools/ci/gen_ui_tokens.py`, the protocol and error code files from their generators in `tools/ci/`.
- `src/kit/`: the control kit, the only place for native form controls (ADR-0016 item 5); not started.
- `lint/`: the rule lists and local rules of the UI lint (docs/dev/ui-audio-lint.md, ADR-0023 item 3).
- `tests/lint-controls/`: positive controls of the lint, run by `scripts/check-lint-controls.js`.
- `tests/tripwire/`: tests of the tripwire.

Build outputs and `node_modules` stay outside the working tree. Run the UI checks that need Node.js with `python -I -B tools/ci/run_ui.py --work <folder outside the repository>` from the repository root; the Python checks of the UI (tokens, Content Security Policy, tripwire imports) run in `tools/ci/run_all.py`. See docs/dev/building.md and docs/dev/ci.md.
