# ADR-0023: UI framework and build tool

- Status: Accepted
- Date: 2026-12-11

## Context

The web UI is shared by both shell candidates (ADR-0015). No ADR recorded which UI framework and build tool it uses, although the rule set that ADR-0016 item 14 listed included eslint-plugin-react's `react/forbid-elements`, rule 4 of `docs/dev/ui-audio-lint.md` applied it to TSX, and rule 10 named a Vite build check. ADR-0015 listed the choice as an open question.

Four candidates were compared at exact versions: React 19.3.1, Vue 3.5.47, Svelte 5.60.2 and Solid 1.9.20. The same minimal test page specification was implemented once with each, using Vite 8.4.2, TypeScript 6.0.3, ESLint 10.16.0 and typescript-eslint 8.75.0, also at exact versions. The page had a lyric box with IME composition, a canvas with 5,000 rectangles under 50 DOM labels, 2,000 keyed rows, one typed request through the shell bridge stub, and a strict Content Security Policy without `unsafe-inline` or `unsafe-eval` and with `connect-src 'none'`. It ran in headless Edge 158, the major version of the pinned WebView2 runtime; the Chromium 156 of the Electron candidate was not tested. A separate check repeated the page measurements of all four candidates under one set of conditions; the figures below are from that check. Results:

- All four installed with `npm ci --offline` from exact pins, using only npm's cache (the network was not cut at the system level), and then linted, type-checked and built without errors. All four ran with no CSP violation, and their bundles held no URL that is fetched at run time. Composition tests with synthetic events passed in all four; no real input method was used.
- The rules of `docs/dev/ui-audio-lint.md` that apply to UI source and its build (1 to 7, 10 and 15 to 17) were configured in each candidate, as written or by an equivalent check, with a positive control for each configured rule. The exceptions were rule 10 in Solid, which was not configured and which a separate check found feasible, and the parts that no candidate configured: the CI denylists of rules 6 and 7 and the Stylelint part of rule 10. Rules 8, 9 and 11 to 14 concern the shell, the HTML entry pages, the runtime tripwire, CI or the Rust workspace and were not configured on the test page.
- eslint-plugin-react 7.37.5, its latest release, declares a peer dependency on ESLint up to ^9.7. With ESLint 10.16.0, npm refuses to install it (ERESOLVE). `react/forbid-elements` is therefore unavailable with ESLint 10, whichever framework is chosen. In the React and Solid candidates, ESLint's own `no-restricted-syntax` with a JSX element selector rejected an `<audio>` element. In Vue and Svelte, whose templates are not JSX, the `no-restricted-html-elements` rules of eslint-plugin-vue and eslint-plugin-svelte rejected it.
- Main bundle, raw and gzip level 9: React 229 KB and 71 KB, Vue 77 KB and 30 KB, Svelte 55 KB and 21 KB, Solid 27 KB and 10 KB. Canvas and label timings were 0.1 to 0.4 ms for all four, within a few steps of the timer's 0.1 ms resolution, so they do not rank the frameworks. The test pages differed in row markup and timing boundaries, so row timings do not rank them either.
- React's versioning policy (https://react.dev/community/versioning-policy) states that security fixes are backported to every affected major version; it gives no end-of-life dates. React's synthetic keyboard event has no `isComposing`; handlers read the native event's. facebook/react issue 3926 (onChange firing during IME composition) has been open since 2015.
- Vue's release page gives no support period. By npm registry history, no older minor was patched after the next minor shipped (the last 3.4.x preceded 3.5.0), and 3.6 was a release candidate on 2026-12-10, so the pinned 3.5 line most likely stops receiving fixes when 3.6 ships (inferred). Type checking needs vue-tsc.
- Svelte publishes no support policy and released 78 stable versions in the year to 2026-12-10. Its compiler derives CSS scope hashes from file paths relative to the build's working directory, so reproducible builds need a fixed working directory or an explicit `rootDir` or `cssHash`. Type checking needs svelte-check. dockview has no official Svelte binding.
- Solid 2.0.0 was released on 2026-11-17 and removed several 1.x APIs; the comparison measured 1.9.20. Its 1.x build chain brings a pre-release package (gensync 1.0.0-beta.2) into the lockfile. dockview has no official Solid binding.
- dockview 8.11.1 has official bindings for React and Vue (dockview-react, dockview-vue).
- A bundle check in Vite's `generateBundle` hook does not see files copied unchanged from Vite's `public/` folder (shown for the React and Vue configurations), and a check of output file names alone misses small assets inlined as `data:` URLs (shown for React). The Svelte configuration caught both: it scanned emitted chunks for `data:audio/` and `data:video/`, and after the build it scanned the file names of the complete output folder.

The comparison and its recommendation were reported to the owner, who accepted them on 2026-12-11.

## Decision

1. The web UI is written in TypeScript with React and built with Vite, pinned exactly as ADR-0019 requires. Components are TSX. The versions chosen on 2026-12-11 are react and react-dom 19.3.1, vite 8.4.2 and @vitejs/plugin-react 6.3.1, with TypeScript 6.0.3, ESLint 10.16.0 and typescript-eslint 8.75.0 for type checking and lint. Once they are in `ui/package.json` and `ui/package-lock.json`, those files are the source of truth, and upgrades follow ADR-0019 items 12 and 14.
2. Type checking uses `tsc` of the pinned TypeScript; no framework-specific type checker is added.
3. Supersedes ADR-0016 item 14. CI rejects colour literals outside the token source, undefined CSS variables, native form controls outside the control kit, and Han or kana characters in source strings outside tests and language data. The Han and kana check covers TS, Rust and Python, including panic and assert messages. CI also rejects browser audio, media and speech APIs in UI code. This implements the rule of ADR-0008 that the UI makes no sound and all audio is native. The rule set is listed in `docs/dev/ui-audio-lint.md`. It includes: no-restricted-globals with checkGlobalObject; member and createElement selectors; JSX element selectors in no-restricted-syntax; string-literal media tags; import and package denylists; worker sources; the HTML and CSP checks; and bundle asset checks. A runtime tripwire in every window and worker (`docs/dev/ui-audio-lint.md` rule 11) and the shell's muting and audio-state guard (ADR-0015 item 12, ADR-0013 item 4b) back these rules for code that lint cannot see. The same document lists the related UI checks for the audio clock source, window pop-outs, browser storage and IME-safe Enter (ADR-0008, ADR-0015), and dependency checks owned by ADR-0019 (rules 7 and 14) and ADR-0020 (rule 13).
4. The bundle asset check of `docs/dev/ui-audio-lint.md` rule 10 scans the complete build output folder after the build, including files copied from `public/` and `data:` URLs inside emitted files.

## Consequences

Easier:
- The lint rules were written for React, TSX and Vite. Only rule 2 (selectors for a `createElement` imported under its own name and for the tag argument of `createElementNS`), rule 4 (an ESLint core selector instead of eslint-plugin-react), rule 10 (a scan of the complete build output folder) and rule 17 (`e.nativeEvent.isComposing` in handlers passed through JSX props) change.
- One type checker, the TypeScript compiler, for UI, shell and tests.
- dockview's official React binding can sit behind our layout adapter.
- React states a security backport policy, so a pinned major can receive fixes without a major upgrade.

Harder:
- The largest bundle of the four candidates (71 KB gzip). It loads from the app root, not over a network.
- Row-level DOM updates are coarse-grained. Heavy views, such as the piano roll, draw on a canvas (ADR-0016 items 12 and 13).
- Keyboard handlers passed through JSX props must read `e.nativeEvent.isComposing`, because React's keyboard event has no `isComposing`; listeners added with `addEventListener` receive the native event and read `e.isComposing`. Lint rule 17 requires the matching `isComposing` read and a `keyCode === 229` check before any Enter comparison, and the type check rejects `e.isComposing` on React's event type.
- Vite's React plugin injects an inline script in the development server (read from the plugin source; the development server was not run under the CSP), so a strict CSP in development needs a nonce, set through Vite's `html.cspNonce`, or a hash. The `index.html` of the test build contained no inline script.
- eslint-plugin-react-hooks, which installs with ESLint 10, brings in @babel/core and with it gensync 1.0.0-beta.2, which has no stable release. Adopting it needs an entry on the exception list of ADR-0019 item 7, which must meet ADR-0019 item 2; the comparison measured React without it.

Risks:
- IME behaviour was tested with synthetic events only. A UI test page is tried by hand with a real Japanese and a real Chinese input method, and gate 1 of the shell bake-off (ADR-0015 item 11) checks lyric entry with both.
- eslint-plugin-react may later support ESLint 10. The `no-restricted-syntax` selector stays the rule unless a new ADR changes it.

## Alternatives considered

- Vue 3.5. Smaller bundle and an official dockview binding. Not chosen: by registry history only the latest minor is patched (inferred), 3.6 was a release candidate, and type checking needs vue-tsc.
- Svelte 5. Small bundle and fine-grained updates. Not chosen: no published support policy, a high release rate for pinning, build output that depends on the working directory, a separate type checker and no official dockview binding.
- Solid. The smallest bundle. Not chosen: 2.0 was three weeks old and removed 1.x APIs, the measured 1.x line brings a pre-release package into the lockfile, and there is no official dockview binding.
- Keeping `react/forbid-elements` by pinning ESLint 9. Not chosen: it would hold back the whole lint toolchain for one rule whose purpose ESLint core rules serve. `no-restricted-syntax` catches the JSX elements, and rule 2 catches `createElement` calls, whether called as a member such as `React.createElement` or imported under its own name.
