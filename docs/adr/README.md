# Architecture decision records

Each file records one architecture decision: its context, the decision, its consequences and the alternatives considered. [ADR-0021](0021-record-architecture-decisions-revised.md) describes the format and the statuses; it replaced [ADR-0001](0001-record-architecture-decisions.md). A later ADR may replace a whole ADR or only some of its items. In the second case the status of the older ADR names the items and the ADR that replaced them, and each replaced item ends with "(superseded by ADR-NNNN)".

An Accepted ADR may carry a "Status note" naming items that still await the owner's review. Those items are marked "(proposed, awaiting owner review)" in the text. Once the owner has answered, the markers are removed, the note goes when no item still waits, and an "Owner review" line under the status gives the date of the review and the items confirmed or amended.

| ADR | Title | Status |
| --- | --- | --- |
| [0001](0001-record-architecture-decisions.md) | Record architecture decisions | Superseded by ADR-0021 |
| [0002](0002-supervised-multi-process-architecture.md) | Supervised multi-process architecture | Accepted; item 2 superseded by ADR-0030; item 3b superseded by ADR-0038 |
| [0003](0003-ipc-protocol.md) | IPC protocol | Accepted |
| [0004](0004-component-model-and-extension-tiers.md) | Component model and extension tiers | Accepted; item 6 superseded by ADR-0036 |
| [0005](0005-voice-pipeline-stage-chain.md) | Voice pipeline as a typed stage chain | Accepted |
| [0006](0006-script-plugins.md) | Script plugins | Accepted |
| [0007](0007-document-and-time-model.md) | Document and time model | Accepted |
| [0008](0008-native-audio-engine.md) | Native audio engine | Accepted |
| [0009](0009-utau-support.md) | UTAU support | Accepted |
| [0010](0010-gpu-lanes-and-device-registry.md) | GPU lanes and device registry | Accepted |
| [0011](0011-python-runtime.md) | Python runtime | Accepted; item 13 superseded by ADR-0027 |
| [0012](0012-safe-model-import.md) | Safe model import | Accepted |
| [0013](0013-crashes-errors-and-logging.md) | Crashes, errors and logging | Accepted; items 5 and 7 superseded by ADR-0027; items 9, 12 and 26 superseded by ADR-0028; item 28 superseded by ADR-0029; item 25 superseded by ADR-0033 |
| [0014](0014-storage-and-portability.md) | Storage and portability | Accepted; item 18 superseded by ADR-0027 |
| [0015](0015-ui-shell-and-windowing.md) | UI shell and windowing | Accepted |
| [0016](0016-design-system-i18n-and-fonts.md) | Design system, i18n and fonts | Accepted; items 4, 6 and 18 superseded by ADR-0022; item 14 superseded by ADR-0023 |
| [0017](0017-licensing.md) | Licensing | Accepted; item 3 superseded by ADR-0037 |
| [0018](0018-repository-releases-and-privacy.md) | Repository, releases and privacy | Accepted; item 1 superseded by ADR-0022 |
| [0019](0019-pinned-dependencies.md) | Pinned dependencies: nothing nightly or self-updating | Accepted; items 1 and 6 superseded by ADR-0024; item 14 superseded by ADR-0026 |
| [0020](0020-audio-device-layer.md) | Audio device layer | Accepted |
| [0021](0021-record-architecture-decisions-revised.md) | Record architecture decisions (revised) | Accepted |
| [0022](0022-visual-design.md) | Visual design | Accepted |
| [0023](0023-ui-framework-and-build-tool.md) | UI framework and build tool | Accepted |
| [0024](0024-msvc-toolset-and-sdk-versions.md) | MSVC toolset and Windows SDK versions are reported, not pinned | Accepted; item 2 superseded by ADR-0025 |
| [0025](0025-hybrid-c-runtime.md) | Hybrid C runtime for the guardian, core and audio engine | Accepted |
| [0026](0026-crash-capture-crates.md) | The crates of crash capture | Accepted |
| [0027](0027-no-windows-error-reports.md) | Our crashes do not go to Windows Error Reporting | Accepted |
| [0028](0028-process-ends-without-a-crash-and-hung-workers.md) | Process ends without a crash, and hung workers | Accepted; item 3 superseded by ADR-0039 |
| [0029](0029-instance-that-never-becomes-ready.md) | An instance that never becomes ready is not started again without end | Accepted; item 1 superseded by ADR-0030 |
| [0030](0030-the-interface-starts-again.md) | The interface starts again, and its report window is a process | Accepted; item 2 superseded by ADR-0039 |
| [0033](0033-exports-without-their-audio-process.md) | An export whose audio process died ends as failed or lost | Accepted |
| [0036](0036-programs-and-plugins-the-user-already-has.md) | Programs and plugins that the user already has are used in place | Accepted |
| [0037](0037-licence-of-the-plugin-host.md) | The plugin host may load plugins under any licence | Accepted |
| [0038](0038-a-stop-that-no-audio-process-took.md) | Core hears of a Stop that no audio process took | Accepted |
| [0039](0039-processes-that-wait-for-the-disk.md) | A process that waits for the disk does not hang, and giving up is not for ever | Accepted |

Related technical documents are in [docs/dev](../dev/), and the approved visual design is in [docs/design](../design/).
