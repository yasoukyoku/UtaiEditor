# ADR-0018: Repository, releases and privacy

- Status: Accepted; item 1 superseded by ADR-0022
- Date: 2026-12-06

## Context

The product repository `UtaiEditor` is private at first and will become public. Everything that enters it (code, commit messages, documents, built files) must be fit for the public on the day it is written. Privacy and the real experience of users come first. The owner also decided on 2026-12-06 that the product depends on nothing whose version moves by itself, such as nightly toolchains (ADR-0019).

Lessons from UtaiSynthesizer (v2):

- The private development work and the public product shared one history. Development-process files became public, among them tool configuration with local absolute paths and hook scripts. Removing them later needed history rewrites, force pushes and re-pointed tags, and forks kept the old copies.
- Commit messages served as a lab notebook. Most subjects were not in English, most carried internal tracking numbers, and some were very long. After a switch to English, most subjects still carried internal numbers.
- Pushing only together with releases left the public branch 119 commits behind for 76 days, and every push needed a growing list of rewrites first.
- 25 releases in 10 weeks were followed by one release of several hundred commits. The layout of release notes changed between releases, one release shipped notes in a single language, and once a whole feature (auto-pitch) was missing from the notes.
- The READMEs kept the same structure in three languages but went stale in all three, because facts were copied into prose by hand.
- v2 commits used a personal identity.
- v2 relied on a single update-signing key with no rotation path, so replacing the key would have broken updates for every install. The mirror list was neither signed nor hashed. The updater followed GitHub's "latest release" and re-ran the installer, which could put the app back on the system drive. That updater was the Tauri updater plugin, a self-update path inside the app (inferred from v2's build configuration).
- v2 had no Authenticode signing step (inferred from its build configuration; the binaries were not checked).

External facts as of 2026-12:

- Code signing no longer buys immediate SmartScreen trust. OV, EV and Microsoft Artifact Signing all build reputation over weeks and hundreds of clean installs; EV has had no special status since 2024.
- The available signing route depends on the identity of the signer, and some routes show a personal name. SignPath Foundation is free for OSI-licensed open source projects and shows "SignPath Foundation" as the signer. Certum's open source certificate shows the name of the individual.
- Smart App Control blocks unsigned programs without reputation. Since 2026 it can be turned back on without reinstalling Windows.
- No existing updater fits a portable app with multi-GB component packs. The Tauri updater only re-runs an NSIS or MSI installer and has no portable mode, no deltas and a single key. Velopack has portable packages and deltas but checks only SHA-256, with no package signature.
- GitHub limits one release asset to 2 GiB. The v2 GPU packs were already 1.77 to 1.84 GB.
- In mainland China, huggingface.co is blocked and GitHub release assets over HTTPS are intermittent.
- The bundled web engine moves fast: Edge has a new Stable major every 2 weeks, and 3 of 21 Windows Stable security releases from 2026-09-02 to 2026-12-03 fixed exploits in the wild (ADR-0015).

## Decision

Repository content:

1. The product repository holds only product code, product tests, user documentation (ja, en, zh), release notes (ja, en, zh), English technical documentation (`docs/dev/`) and ADRs (`docs/adr/`, ADR-0001), licence files, README and SECURITY files, issue forms, and the build, CI and hook configuration (including lock files and the pinned toolchain file) needed to build and check the product. Development notes, design discussions, work logs, agent configuration and test ledgers are kept outside it. The split holds from the first commit. (superseded by ADR-0022)
2. Layout (draft):

```
UtaiEditor/
  crates/          Rust: guardian, core, protocol, audio, storage, device, jobs, utau, ...
                   (split by domain; small files)
  workers/         entry points of worker processes; Python bootstrap scripts
  ui/              frontend
  shell/           UI shell, Tauri or Electron (ADR-0015)
  sdk/             SDK for components and script plugins, type declarations, examples
  docs/adr/                              architecture decision records (ADR-0021)
  docs/dev/                              English technical documentation
  docs/design/                           approved visual design (ADR-0022)
  docs/{en,ja,zh}/                       user documentation, same structure in each language
  release-notes/<version>/{en,ja,zh}.md
  third_party/     third-party licences and notices, generated from lock files in CI
  tools/           build and release scripts
```

3. Build outputs (the Cargo `target` folder, `node_modules`) and large test assets and run outputs live outside the working tree, so that editor file watchers do not exhaust memory.
4. Technical documentation and code comments are in English. The README, the user manual, release notes, issue forms and SECURITY are in English, Japanese and Chinese.
5. Facts that change often, such as the GPU support matrix, live in one data file and are generated into all three languages of the user documentation.
6. The repository commits the pinned Rust toolchain file (`rust-toolchain.toml`) and the lock files of every language (Cargo, npm or equivalent, Python). Release builds use exactly these pins and run in CI (item 25). The pinning rules themselves are owned by ADR-0019: the stable channel only, exact versions, the pre-release ban and its exception list, the self-updater ban, release builds with network access denied, the toolchain and runtime pins, and the archive of every binary we ship. ADR-0024 decides that the MSVC toolset and Windows SDK are reported, not pinned.

Commits:

7. Commit messages are English Conventional Commits. The subject has at most 72 characters. The body says what changed, why, and what the user will notice. No part of a commit message (subject, body or trailers) carries work-log numbers, session numbers or links, tracking numbers or other internal identifiers. A Co-Authored-By trailer that credits AI assistance is allowed; trailers that link to an AI session are not.
8. A commit-msg hook and CI enforce these rules, including the ban on session links.
8a. CI, including the release builds of item 25, runs on GitHub Actions with GitHub-hosted runners. The product repository has been public since 2026-12-09, so those runners cost nothing and no CI load falls on the maintainer's machine (owner decision, 2026-12-09). (settled on 2026-12-09)
9. Commits are pushed as development proceeds, so every commit must be publishable when it is made. Releases are tags, not pushes. Tracked tooling and configuration files never store commit hashes of this repository. Provenance records may name upstream commits (ADR-0017 item 5, ADR-0005 item 4). Any automated check for this rule exempts provenance headers and model manifests.

Versions and releases:

10. The version number has exactly one source.
11. A release is a signed tag on a dedicated `chore(release): vX.Y.Z` commit. The tag and its signing key carry the project identity of item 24.
12. There are two channels, stable and beta. Fixes go to beta first and reach stable in batches.
13. Release notes are one file per language with fixed section ids. They are assembled from the change fragments of each pull request, so completeness can be checked. CI blocks a release unless the three languages match, the version equals the tag and no placeholder remains. The app shows the notes in the user's language.

Distribution and updates (target design):

Items 16 and 17 describe the signed catalogue that the owner has agreed to but deferred (item 21); they are built when a release nears.

14. The canonical artefact is a portable zip. It holds a small, stable launcher, which is the guardian (ADR-0002): it supervises the app and starts updates. It also holds versioned program folders `app/<version>/`. An optional thin installer only picks the folder, creates a Start menu entry and writes an uninstall registry entry; ADR-0014 lists both entries among the writes that cannot be redirected. Its default folder is not on the system drive (ADR-0014).
15. Updates use A/B switching, started by the guardian: download the signed catalogue, verify it, fetch only changed files, verify each hash, stage, switch on the next start, keep the previous version, and roll back automatically if the new version fails its start-up self-check. Zip and installer copies update the same way. The update path needs no administrator rights and writes nothing to the registry.

15a. `app/current.json` names the version that the launcher starts. A switch and a rollback replace this file. (settled on 2026-12-24)

16. Our own signed catalogue covers the program, component packs, the plugin index and the mirror list. Signatures are Ed25519 (minisign). One offline root key, encrypted and backed up in two places, signs time-limited online keys. The client pins the root key, accepts key rotation signed by it, and rejects version rollback and expired metadata.
17. Every mirror is untrusted transport; only bytes whose hash matches are accepted. Component packs can be imported offline from a local file with the same checks. Large packs are split into parts of at most about 1.9 GiB.
18. Build order, once Authenticode signing exists: sign executables first, then compute hashes, then sign the catalogue.
19. Every update step is logged. Any failure shows a message in three languages and is never silent. Unsaved work is written to disk before an update is applied. Update checks run at start-up by default; a setting keeps the app fully offline.
20. The Tauri updater and Velopack are not used. No self-updating library is linked in any form (ADR-0019); the guardian's update path (items 14-15) is the only update mechanism.

Deferred by the owner:

21. The signed catalogue with several mirrors (GitHub proxies, hf-mirror, ModelScope, user-defined) is agreed but is not built until a release is near. A mainland China CDN that requires ICP filing is not planned, at least for now.
22. Code signing is out of scope for now; SmartScreen and Smart App Control are not addressed for now. When signing is added, only a route whose signature does not show a personal name is chosen, for example SignPath Foundation.

Privacy:

23. The repository, commit messages and commit metadata, documents and built artefacts contain no local paths, no user or machine names, no personal data and no other sensitive details of a development environment.
24. Commit author and committer fields, tagger fields and the identities of tag-signing keys use a project identity and a no-reply address, never personal data.

24a. The project identity of item 24 is the GitHub account that owns the product repository, with that account's GitHub no-reply address (owner decision, 2026-12-08). The pre-push scan of item 26 accepts this identity in the author, committer and tagger fields. (settled on 2026-12-08)

25. Release builds run in CI with source path prefixes remapped, so no build-machine path ends up in binaries, debug information or panic messages.
26. A pre-push scan rejects absolute local paths, user and machine names, personal e-mail addresses, internal identifiers (including AI session links) and development-tool configuration folders. It checks file contents, commit messages, and the author, committer and tagger fields.

Bundled web engine and archive hosting:

27. The UI shows only our own bundled local content (ADR-0015 item 13). On that basis the bundled web runtime (Fixed Version WebView2 or Electron, ADR-0015) is updated with our regular releases. When a vulnerability that is exploited in the wild affects the parts of the engine we use, a release with a fixed runtime ships within 14 days after the upstream release that fixes it (a WebView2 Fixed Version or Electron release). The maintainers assess whether such a vulnerability affects the parts we use when that upstream release appears, and record the assessment with its date and reason in the repository; a release that ships a fixed runtime names the vulnerability in its release notes. Each runtime upgrade goes through the guardian's A/B update path (item 15) and the automated UI smoke test (the update drill of ADR-0015). This policy is reviewed again when distribution starts (item 21).
28. Where the archive of ADR-0019 item 10 is hosted, and for how long, is decided together with distribution (item 21). Until then the maintainers keep local copies with their hashes.

## Consequences

Easier:

- The repository can be made public at any time without rewriting history.
- The commit log reads as public history, and release notes come from fragments instead of memory.
- Fewer, batched stable releases; quick fixes still reach beta users.
- Updates need no installer and no administrator rights, can roll back, and download only changed files.
- A stolen or lost online key can be replaced through rotation without breaking existing installs.
- The web-engine update duty has a fixed deadline, counted from the upstream fix, and each judgement of whether a vulnerability affects us is recorded, so it can be checked afterwards.

Harder:

- Every user-visible pull request needs a change fragment in three languages.
- Release builds need a CI pipeline whose inputs are either in the repository or fetched with pinned hashes.
- Custody of the offline root key becomes a lasting duty. Losing it, or having it stolen, ends or compromises the update chain.
- Until the signed catalogue exists, development builds need another way to obtain component packs (see Open questions).
- Every clone must commit under the project identity. A commit made under a personal identity has to be rewritten before it is pushed; the pre-push scan stops it.
- Pinned toolchains and committed lock files must be upgraded on purpose; nothing moves by itself (ADR-0019).
- A web-engine vulnerability that is exploited in the wild can force a release within 14 days of the upstream fix (item 27), outside the batched stable cadence of item 12.

Risks and how we watch them:

- Without code signing, users see SmartScreen warnings, and machines with Smart App Control turned on block the app. Unsigned plugin and runtime binaries may also be blocked or quarantined by antivirus software. Reports of blocked starts are recorded as evidence for the signing decision, which stays with the owner to reopen.
- Mirrors and proxies change and can serve wrong bytes. Hash checks against signed metadata make this a download failure, not a security problem.
- A leak of a local path or identifier into the repository cannot be undone once public. The commit-msg hook, the pre-push scan and CI checks are the guard.
- Until distribution starts, the archive of ADR-0019 item 10 exists only as the maintainers' local copies (item 28). A lost copy of a shipped WebView2 runtime may not be downloadable again, because Microsoft promises to host only the latest two majors.

## Alternatives considered

- **One repository for development and product, filtered before publishing (as in v2).** Process files leaked, and every cleanup needed history rewrites.
- **Pushing only with releases (as in v2).** The public branch lagged far behind, and rewrites piled up before each push.
- **A release after every fix (as in v2).** Many small releases, then one huge one; neither suits users.
- **One trilingual notes text per release.** Languages drifted and one release shipped in a single language.
- **The Tauri updater.** It only re-runs an installer, has no portable mode, no deltas and a single key.
- **Velopack.** It has portable packages and deltas but no package signature.
- **An installer as the canonical artefact.** Updates could move the app back to the system drive, and it needs registry entries.
- **Buying a signing certificate now.** It brings no immediate trust, some routes publish a personal name, and the owner has put signing out of scope for now.
- **A mainland China CDN with ICP filing.** Not now, by owner decision.
- **Nightly Rust features or an unpinned toolchain.** Rejected by owner decision: nightly is unstable, and its version cannot be held fixed (ADR-0019).
- **Commits and tags under a personal identity.** It publishes personal data in every commit and tag, against the privacy rule.

## Open questions

- When the guardian's update path is built, relative to the deferred signed catalogue.
- Whether download and verification run in a helper process that the guardian starts.
- How the stable launcher, the guardian, is itself updated.
- The procedure for root key custody: where the backups are kept, and whether releases are signed locally or in CI.
- Which language release notes are written in first, whether machine-translated drafts are acceptable, and who reviews them.
- Whether a web-engine security release under item 27 goes to beta first or straight to stable (item 12).
- Where in the repository the assessments of item 27 are recorded, for example in the SECURITY file or in a log under `docs/dev/`.
- The trust policy for unsigned third-party plugins that are installed as components is open in ADR-0004.
- Where large assets (runtime packs, models) are hosted; the archive of ADR-0019 item 10 is placed at the same time (item 28).
- The signing route and its timing, deferred by the owner.
- How development and test builds obtain component packs before the signed catalogue exists.
- Which key signs the release tags.
- How the pre-push scan of item 26 treats contact addresses inside unmodified third-party licence and notice files, such as the font log of the readout font in `docs/design/fonts/` and the notices in `third_party/`: an allow-list of exact paths and hashes, or an exemption by location checked against a reviewed list. Whether the font log ships with the application is a question of the design document (`docs/design/`).
- Which runners count as the fixed CI runners on which golden outputs are checked (ADR-0008, reproducibility risk), and whether the GitHub-hosted runners of item 8a can serve as such.
