# ADR-0024: MSVC toolset and Windows SDK versions are reported, not pinned

- Status: Accepted; item 2 superseded by ADR-0025
- Date: 2026-12-11

## Context

ADR-0019 item 1 allows nothing in the product or its build whose version can change without our action, and its item 6 says that the MSVC toolset and Windows SDK versions of the build machines are recorded and asserted in CI, like the Rust version. ADR-0019 left open which versions are pinned.

CI, including release builds, runs on GitHub-hosted Windows runners (ADR-0018 items 8a and 25). On 2026-12-10 the `windows-2025` label resolved to an image with Visual Studio 2026 18.12, MSVC toolset 14.52.37025 and Windows SDK 10.0.26100.0. A developer's machine can have a different toolset from the runner's. GitHub rebuilds these images every week. On 2026-11-20 it announced that its Windows Server 2025 images had been upgraded to what it then called Visual Studio 2027, and that the version-specific Visual Studio 2026 labels would begin deprecation on 2026-12-01; on 2026-12-03 it explained that this was version 18.12 of Visual Studio 2026, whose rename to 2027 Microsoft had paused. An asserted MSVC version would turn CI red on an image update that no commit caused. Keeping one fixed would need one of three things: a side-by-side toolset that the image happens to carry (the image of 2026-12-10 also had the MSVC 14.44 and 14.29 toolsets), which GitHub can drop in any weekly update; a toolset installed through the Visual Studio installer on every run, for as long as the installer still offers that version; or a runner whose image the project controls.

People who build from source after a release use whatever Visual Studio they have, not our runners. A build that fails because its toolset differs from ours helps nobody; a build that records the toolset it used can be traced. For this reason the owner decided on 2026-12-11 that the MSVC toolset and Windows SDK are reported in the logs and not pinned.

## Decision

1. Supersedes ADR-0019 item 1. The implementation language is not fixed by this rule. Nothing nightly, pre-release or self-updating is used, in the product or in its build, except as ADR-0019 item 2 allows, and nothing whose version can change without our action, except the MSVC toolset and Windows SDK of the build machine (ADR-0025 item 1). Every other dependency is pinned to an exact version and, where its package system allows, to a hash.
2. Supersedes ADR-0019 item 6. The MSVC toolset and Windows SDK are not pinned (owner decision, 2026-12-11). Every CI run, including a run that builds a release (ADR-0018 item 8a), prints in its log the versions that the toolchain check detects on the build machine (`tools/ci/check_toolchain.py`). A pin can only be introduced by a new ADR. The VC++ runtime ships app-local, or Rust binaries link with `+crt-static`. Processes that load ORT need the VC++ runtime DLLs app-local in any case (inferred; ORT imports MSVCP140). The system VC++ runtime version is probed and logged at start (ADR-0019 item 11). The row for the MSVC toolset and Windows SDK in the build toolchain table of ADR-0019 item 14 records the plan of ADR-0019 item 6 as of 2026-12-06; as item 14 says, its tables record that date. (superseded by ADR-0025)

## Consequences

Easier:
- The toolchain check does not fail when GitHub changes the MSVC toolset or Windows SDK on the runner image.
- Anyone can build with a current Visual Studio and compare the reported versions with ours.
- No installer step in CI.

Harder:
- Two builds of the same commit can differ in native code. The Rust compiler is pinned, but the linker, the SDK and the C compiler used for vendored C code (QuickJS-NG, the libopus fallback, and WORLD if the resampler takes that route; ADR-0019 Consequences) come from the build machine. Checks that compare outputs across builds, such as golden hashes, have to take the reported toolset into account. Golden outputs of native code (ADR-0008, reproducibility risk) can change with a runner image update that no commit caused; which runners count as the fixed CI runners stays open in ADR-0018.
- A bug that depends on the toolset needs the reported versions to be reproduced.

Risks:
- A toolset regression can reach CI without any commit. The reported versions make it traceable, and a new ADR can introduce a pin if that happens.

## Alternatives considered

- Asserting exact versions on the hosted runners, as ADR-0019 item 6 said. Not chosen: CI would fail on image updates that no commit caused.
- Selecting a side-by-side toolset that the hosted image carries. Not chosen: GitHub can remove it in any image update, and it does nothing for people who build from source.
- Installing a fixed side-by-side toolset in every CI run. Not chosen: slow, it depends on the installer still offering that version, and it does nothing for people who build from source.
- A self-hosted runner with an image the project controls. Not chosen: the hosted runners were chosen for cost and to keep CI load off the maintainer's machine (ADR-0018 item 8a), and it does nothing for people who build from source either.

## Open questions

- Where the app-local VC++ runtime of a release comes from, now that the toolset that builds the release is not pinned. Item 1 still requires the runtime to be pinned to an exact version, and Microsoft requires it to be at least as new as the build tools (ADR-0019 Context), so an image update can leave a pinned runtime older than the toolset. Copying the runtime from the Visual Studio installation that built the release is one candidate; it would let the runtime's version follow the build machine, which item 1 allows only for the toolset and SDK, so choosing it needs a new ADR. ADR-0019 keeps open which binaries ship the runtime app-local.
- Where the versions that built a release are kept once GitHub deletes the log of that run (workflow logs of a public repository are kept for at most 90 days), so that people who build from source later can compare their versions with the release's.
