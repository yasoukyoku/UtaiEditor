# ADR-0017: Licensing

- Status: Accepted; item 3 superseded by ADR-0037
- Date: 2026-12-06

## Context

The licence has to fit three facts. UtaiEditor is open source and will become public. It must be able to offer singing-voice backends whose upstream code is copyleft, above all so-vits-svc (AGPL-3.0). And third parties should be able to write components and scripts without being forced into one licence.

Lessons from the earlier projects:

- In UtaiSynthesizer (v2) the whole repository was AGPL-3.0-only. so-vits-svc code was vendored into the training and converter code, and the Rust inference described itself as a faithful port of so-vits-svc. One vendored dependency decided the licence of everything.
- No vendored file in v2 carried an AGPL notice or an SPDX header. In the scanned vendored directories, only one file kept an upstream licence header at all (MIT). Upstream MIT copyright notices (for example those of RVC) were not reproduced.
- The v2 third-party notice was written by hand, still had a placeholder, did not cover the Rust and npm dependencies, and did not ship in the installer.
- v2's SoundFont sampler linked oxisynth, which is LGPL-2.1 and has a single release. v2's release script refused to build a release until the LGPL notice and licence text shipped.
- UTAI (v1) had no licence file.

External facts as of 2026-12 (research, not legal advice):

- The GPL FAQ says pipes, sockets and command-line arguments normally separate two programs. Dynamic linking, or exchanging complex internal data structures, makes one combined program; shared memory with complex data structures is treated as close to dynamic linking. The FSF calls the line "a legal question, which ultimately judges will decide".
- The GPL FAQ also says that an interpreted program which uses the host's bindings is effectively linked to the facilities it uses.
- US law lists a translation as a derivative work. No case law was found on ports of ML inference code. A clean-room rewrite by people who have read the original is weak evidence of independence.
- Upstream licences: so-vits-svc is AGPL-3.0, archived on 2023-11-11, and its README adds academic-only terms. RVC and VITS are MIT. DiffSinger (openvpi fork) is Apache-2.0. SingingVocoders and OpenUtau are MIT. The openvpi/vocoders code is AGPL-3.0, and its NSF-HiFiGAN weights are CC BY-NC-SA 4.0, that is non-commercial.
- The FSF lists Apache-2.0 as compatible with GPLv3 (not with GPLv2) and MIT as GPL-compatible.
- MPL-2.0 code is compatible with GPL-3.0 unless it carries the MPL 'Incompatible With Secondary Licenses' notice. The audio_thread_priority sources carry no such notice (audio_thread_priority is not used; ADR-0020). Symphonia, the planned audio decoder, is MPL-2.0 and was assessed as compatible with the GPL-3.0-or-later application code; a file-by-file check for the notice is not recorded (unverified).
- All MP3 encoders found are LGPL. LGPL code is compatible with the GPL-3.0-or-later application code, but it brings its own notice and source-offer obligations.
- Since 2025-10-15 the ASIO SDK is dual licensed under GPLv3 or a proprietary licence, so only a GPL-compatible application can use it under the free option. The GPLv3 option has no 'or later' clause, so a binary that includes ASIO can be distributed only under GPLv3. The SDK archive also mixes licences: its licence file covers only the files that refer to it, two host helper files carry a 3-clause BSD licence, and some Microsoft files say only 'All Rights Reserved', with no licence grant. cpal's ASIO binding, the asio-sys crate, compiles every source file in the SDK's host and common folders except one, so those Microsoft files go into its library. By default it downloads the SDK from an unpinned redirect address and checks no hash. cpal is not used on Windows and its asio feature is never enabled (ADR-0020); these facts explain item 10 and the ASIO build rules of ADR-0020 item 6.
- CLAP is MIT, and the VST3 SDK is MIT since version 3.8 (2025-10).

The owner decided on 2026-12-06, following the research recommendation, with one change: the SDK licence is a dual licence instead of MIT alone. The licence rules for a possible ASIO build (item 10) were set on 2026-12-06 from later research into native audio; the owner may supersede them.

## Decision

1. The application code is licensed GPL-3.0-or-later. Application code means all source code in the product repository except the SDK, the protocol definitions and the examples (item 2) and the AGPL component (item 4). The owner decision calls this part the core; it is wider than the core process of ADR-0002, so this ADR says application code. Non-code assets (user documentation, release notes, translations, themes, icons, fonts, first-party model weights) are not covered by this item until the Open question on them is settled.
1a. The plugin host is under this licence with an additional permission for nonfree plugins (ADR-0037). (settled on 2026-12-25)
2. The SDK, the protocol definitions and the examples are licensed MIT OR Apache-2.0, at the recipient's choice. Reasons:
   - Apache-2.0 carries an explicit patent grant, which plugin authors (and we) can choose when they want that protection.
   - Both licences are compatible with the GPL-3.0-or-later application code.
   - The dual licence is common practice in the Rust ecosystem.
2a. The protocol schema (`protocol/schema/`), the crate generated from it (`utai-protocol`) and the crate that frames and carries protocol messages (`utai-ipc`) fall under item 2. So do the error codes that the protocol layer itself reports, such as a version mismatch, an oversized message, a timeout or a malformed frame: they are defined with the protocol, and the application's error code table (ADR-0013 item 14) includes them. A crate under MIT OR Apache-2.0 never depends on a crate under GPL-3.0-or-later, and CI checks this. Every other crate, worker and shell, and the UI, is application code under item 1 (owner decision, 2026-12-10). (settled on 2026-12-10)
3. Third-party components that connect across a process boundary (ADR-0002, ADR-0003) and scripts that use the script API (ADR-0006) may use any licence. Per the accepted licensing option, the SDK states this as a plugin exception. The exact wording goes to legal review. (superseded by ADR-0037)
4. SoVITS support is a separately distributed AGPL-3.0 component. It runs out of process and exchanges only files and plain arrays with the rest of UtaiEditor; it does not share complex internal data structures, in shared memory or otherwise. The application code contains no code derived from so-vits-svc.
5. Every file derived from upstream code carries an SPDX licence identifier and a provenance header (upstream repository, commit, original file). Upstream copyright and licence notices are reproduced, MIT notices included.
6. Third-party licences and notices are generated in CI from the lock files into `third_party/` and ship with every release (ADR-0018).
7. Model packages record their licence in three parts (code, weights and voice) as ADR-0005 item 4 defines.
8. Model weights under non-commercial licences are linked, not bundled, under the rule that ADR-0004 item 8 owns.
9. A lawyer should review the separation design before it ships.
10. ASIO is not offered before recording exists (ADR-0020). If an ASIO build is ever made, these licence rules apply:
    - A binary that includes ASIO can be distributed only under GPLv3, because the SDK's GPLv3 option has no 'or later' clause. It can therefore only be a separate build; the regular release stays GPL-3.0-or-later.
    - Only SDK files with a usable licence grant are compiled.
    - A legal review covers that build and its file allow-list. This adds ASIO to the review of item 9, which on its own covers only the separation design.

    The ASIO build rules (vendored, hash-checked SDK, file allow-list, no network, where drivers run) are set in ADR-0020 item 6.

## Consequences

Easier:

- No one can ship a closed fork of the application. Improvements to the application code stay open.
- If ASIO is ever wanted, its SDK can be used under the GPLv3 option, in a separate GPLv3-only build (item 10).
- MIT, BSD, Apache-2.0 and MPL-2.0 libraries can be linked into the application, MPL-2.0 libraries only when they carry no 'Incompatible With Secondary Licenses' notice.
- Plugin authors can copy SDK code and examples into a project under any licence, and can pick Apache-2.0 for its patent grant.
- An optional AGPL backend no longer decides the licence of the whole application, as it did in v2.
- An OSI licence keeps the free SignPath Foundation route open if code signing is added later (ADR-0018).

Harder:

- Every library linked into the application must be compatible with GPL-3.0, except the plugins that the plugin host loads (ADR-0037). The generated notices list each licence, so this can be reviewed.
- The AGPL component needs its own distribution, source offer and notices.
- SPDX and provenance headers add work to every derived file.
- so-vits-svc is archived, so the AGPL component gets no upstream fixes; we maintain it.
- Fonts, models and other non-code assets do not appear in lock files, so their licences need their own entries in the notices (inferred).
- LGPL code brings notice and source-offer obligations. MP3 encoding is therefore an optional component with its own LGPL obligations (ADR-0008). Reusing oxisynth, for example for instrument tracks, would bring the same obligations into the release.
- An ASIO build could not be the regular release, because it is GPLv3-only. Its file allow-list has to be maintained and reviewed.

Risks and how we watch them:

- Process separation is a legal judgement, not a technical guarantee. If a later change lets the AGPL component exchange complex internal structures with the rest, for example through shared memory, the separation argument weakens. Changes to the protocol used by the AGPL component need a licence check; legal review comes before the design ships.
- Script plugins that call the script API may count as linked to the application under the GPL FAQ. The plugin exception of ADR-0037 item 6 must address this; its wording is not final until it is reviewed (ADR-0037 item 7).
- Non-commercial weights restrict commercial use regardless of the code licence. The licence fields of model packages make this visible to users.

## Alternatives considered

- **Application code under MIT or Apache-2.0.** Widest adoption, but anyone could ship a closed fork, the GPLv3 option of the ASIO SDK would not be available, and AGPL components would have to be kept strictly separate.
- **Application code under AGPL-3.0, as in v2.** Needed only if the application code itself contains code derived from so-vits-svc. It will not; the AGPL code lives in a separate component.
- **SDK under MIT only.** This was the first recommendation. MIT has no explicit patent grant; the dual licence adds that option at no cost to compatibility.
- **Re-deriving SoVITS inference from permissive lineages** (VITS MIT, RVC MIT, DiffSinger Apache-2.0, SingingVocoders MIT). Not chosen. A rewrite by people who have read the AGPL code is weak evidence of independence.
- **Dropping SoVITS.** Not an option. RVC and SoVITS support follows right after UTAU in the owner's order of work.
- **Bundling non-commercial weights with a licence notice.** The owner decided against it (ADR-0004 item 8).

## Open questions

- The exact wording of the plugin exception for components across process boundaries and for scripts. ADR-0037 items 6 and 7 say when it is reviewed, and by whom.
- Where the source, releases and notices of the AGPL SoVITS component live.
- The licence of user documentation, release notes, translations, themes, icons, first-party fonts, first-party model weights, the English technical documentation (`docs/dev/`, `docs/adr/`) and the files of `docs/design/` other than its code and the readout font (the documents, the tokens, the measured results, the screenshots and their manifest). These are non-code assets in the sense of item 1. The inputs do not settle it. Third-party fonts keep their upstream licences and are listed in the notices (see Consequences).
- Contributor terms (for example DCO or CLA). Not decided.
- The default vocoder is an open question that ADR-0005 owns; the widely used NSF-HiFiGAN weights are non-commercial.
- Whether CI checks that every derived file has an SPDX header.
- Checking every vendored MPL-2.0 file (Symphonia, and kuresampler if it is bundled; ADR-0009) for the 'Incompatible With Secondary Licenses' notice before release.
- Which crates that do not exist yet count as the SDK or as examples under item 2; item 2a settles the protocol crates.
- Whether converting a model under a no-derivatives (ND) licence to another format, for example on import (ADR-0012), counts as an adaptation. This matters once zero-shot models are taken up; one of them is CC-BY-NC-ND-4.0 (ADR-0005).
