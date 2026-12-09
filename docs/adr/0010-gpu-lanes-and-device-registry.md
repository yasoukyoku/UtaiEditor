# ADR-0010: GPU lanes and device registry

- Status: Accepted
- Date: 2026-12-06

## Context

UtaiEditor has to run inference, and for some backends training, on NVIDIA cards from the GTX 10 series to the RTX 50 series, on AMD RX 6000/7000 discrete cards and the better AMD integrated GPUs, and on Intel GPUs. Broad hardware coverage comes first, the CPU is the last resort, and a community Mac port must stay possible. Most inference runs on ONNX Runtime (ORT); training runs on PyTorch in Python workers (ADR-0011).

Lessons from UTAI (v1) and UtaiSynthesizer (v2):

- Unstable device numbers. In v2 the same card appeared in up to five numbering spaces: DXGI, CUDA, nvidia-smi, WMI and HIP. DXGI also lists shadow copies of adapters and a software adapter (the Microsoft Basic Render Driver). On a machine with an AMD iGPU and an AMD dGPU, the HIP order differed from the DXGI order. v2 passed a DXGI ordinal as the device mask, so training ran on the iGPU and failed. The fix was a torch-free HIP enumeration and a mask chosen by gfx architecture. NVIDIA cards were matched by the LUID that the NVIDIA driver API reports.
- Name matching. v1 picked a CUDA build by running nvidia-smi and matching the card name with a regular expression. It sent every AMD and Intel card to the CPU.
- One GPU runtime per process. In v2 one ORT build carried exactly one GPU execution provider (EP), chosen at start. In a headless lab test, registering DirectML on the CUDA build crashed the process with an access violation. Switching needed a restart.
- Policy floors look like hardware limits. v2's floor (compute capability 7.5) was a policy choice aligned with its CUDA 13 training lane, not derived from the kernels in its binaries, yet cards below it were filtered with an "unsupported compute capability" reason. Its ORT 1.24.4 CUDA build also had no sm_61 or sm_70 kernels (sm_75/86/89 plus compute_90 PTX), so Pascal and Volta could not have run CUDA inference in v2 either way.
- Probe failures. v2 treated an undetermined compute capability as unsupported (fail closed). Its driver-version check before a lane download let the download proceed when the version could not be read (fail open).
- External installs. v2 at first asked users to install a CUDA Toolkit. Later, a Toolkit of the wrong major version on CUDA_PATH could make v2 silently skip its own pinned CUDA DLLs. v2 relied on prepending PATH; AddDllDirectory had no measurable effect in its setup.
- DirectML memory. DirectML (DML) built a memory pool per input shape: from +32 MB to +3.1 GB per new shape, and about 3.4 GB of commit for the first shape of a 40 s chunk on one model. v2 suspected that commit exhaustion killed the app; its own later data refuted this for the crash in question, which was a NaN panic (ADR-0013).
- fp16. v2 recorded three mechanisms that produced NaN in fp16: (1) a Clip floor of 1e-12 was clamped to an fp16 subnormal that GPUs flush to zero; (2) an fp16 sum of squares in ReduceL2 overflowed or underflowed; (3) a conversion library routed fp32 constants through an fp16 tensor into Clip, which gives 0/0 at graph level on any EP. Gates on the CPU EP passed because the CPU EP emulates fp16 in fp32. All three escaped the gates for a second reason: real songs do not contain silent or near-zero chunks.
- Pre-release binding. v2 called ORT through a release candidate of the ort crate with its default features on.
- Logs. A v2 log line that listed the Auto fallback order was read as a fault report. Logs must state what happened.

External facts as of 2026-12:

- Windows documents a locally unique identifier (LUID) as unique only until the system next restarts (checked 2026-12-06). An adapter LUID can bridge APIs until the next restart; it cannot key data that must survive a restart. An earlier draft of this design counted the LUID as part of a device's stable identity; item 1 corrects that on this evidence.
- ORT 1.32.0 (2026-11-13) is the latest release. The microsoft/onnxruntime GitHub repository has returned 404 since about 2026-11-17, re-checked on 2026-12-05 while other GitHub repositories returned 200; the cause is unverified. Release notes for 1.28 to 1.32 and the issue tracker cannot be read. PyPI and NuGet still serve binaries.
- From 1.27 the ORT GPU package uses CUDA 13. The Windows CUDA 13 binaries carry native code for sm_75/80/86/89/120 and none for sm_61 (Pascal) or sm_70 (Volta). In 1.32.0, 290 of 329 kernel containers have native sm_120 code; the other 39 rely on PTX JIT.
- Pascal therefore needs a CUDA 12 build of ORT. On PyPI the last CUDA 12 onnxruntime-gpu is 1.26.0. Microsoft's Azure Artifacts feed onnxruntime-cuda-12 (https://aiinfra.pkgs.visualstudio.com/PublicPackages/_packaging/onnxruntime-cuda-12/pypi/simple/onnxruntime-ep-cuda12/) carries two further CUDA 12 options, neither of which is on PyPI or NuGet:
  - the CUDA 12 plugin EP onnxruntime-ep-cuda12, versions 0.1.0 to 0.4.0. The 0.4.0 win_amd64 wheel has sha256 094b3e56ed3ab46148055548342580e14dc5470f154c380c7170c192c7b2a69b; its release date is unverified. Only 184 of its 332 kernel entries cover sm_61, and it needs cuDNN 9.10 or older. Its Windows architecture list has no sm_50/52 (Maxwell) and no sm_70 (Volta);
  - CUDA 12 onnxruntime-gpu builds up to 1.29.0 stable. Whether they cover sm_61 is unverified.

  The same feed also carries .dev builds. Whether real models run end to end on Pascal is not verified.
- Pascal is being dropped everywhere: CUDA 13, cuDNN 9.11 and PyTorch 2.15 removed it, and R580 is its last driver branch. PyTorch 2.15.0's (2026-10-28) CUDA wheels are cu132 and cu134 only; 2.14.1 cu126 is the last build with Pascal, about 2.6 GB. Its Windows build targets compute capability 5.0 to 9.0, so it also covers Maxwell and Volta.
- DirectML is in maintenance mode. Its ORT package stops at 1.24.4, and Windows ML lists it as legacy. The ORT version therefore becomes a process boundary. The DirectML redistributable's latest release is still 1.15.4 (2024-10-28).
- Windows ML plugin EPs (AMD GPU, NvTensorRtRtx, OpenVINO, WebGPU (experimental), MIGraphX (deprecated)) need Windows 11 24H2 (build 26100) or later and are installed system-wide. The AMD GPU EP is distributed only through the Windows ML catalogue. This conflicts with the portable layout (ADR-0014) and with Windows 10 support.
- Windows ML updates catalogue EPs by itself, system-wide and in the background. A process that has loaded an EP keeps that version until it restarts. The APIs that update an EP or demand a minimum version need Windows ML SDK 2.9.42-experimental, a pre-release; the newest stable SDK is Microsoft.Windows.AI.MachineLearning 2.6.93 (2026-12-01). Microsoft documents reading an EP's name and version through ExecutionProvider.PackageId without an experimental-SDK requirement.
- AMD training: AMD's official Windows PyTorch is torch 2.9.1 with ROCm 7.2.1, Python 3.12 only, Windows 11 only, gfx1100/1101/1200/1201 only. AMD's TheRock multi-arch wheels are published per gfx target. Their Windows table marks RDNA1 to RDNA4, including iGPUs such as the 680M (gfx1035) and 780M, as release ready, but TheRock also states that an installable device package does not mean the runtime works. TheRock publishes a stable channel: release therock-10.2 (2026-11-18) has Windows cp312 torch 2.15.0+rocm10.2.0 and per-gfx device wheels, including gfx1030, gfx1035, gfx1100 and gfx1201. Earlier stable releases include therock-10.0 (2026-08-26) and therock-10.1 (2026-10-05); stable releases have come about every 6 to 7 weeks in 2026. The stable index also serves generic packages (numpy, jinja2 and others) and several ROCm builds of the same torch version (for example 2.15.0+rocm10.1.0 and 2.15.0+rocm10.2.0). Nightlies are unsigned and may be unstable. Their retention is not documented (2026-08-23 nightlies were still listed on 2026-12-06).
- Intel: the OpenVINO EP covers Arc and Iris Xe. As the onnxruntime-ep-openvino plugin wheel it needs ORT 1.23.0 or later and no Windows ML. PyTorch XPU training covers Arc and Core Ultra with Arc graphics, not older Iris Xe.
- The WebGPU plugin EP is experimental; its package declares "Development Status :: 4 - Beta". Its Windows wheel pins a preview D3D12 Agility SDK, and ORT documents that Windows Developer Mode must be enabled for it. On the Mac there are the CoreML EP and torch MPS (from torch 2.15, MPS needs macOS 15).
- Rust binding: the ort crate has no stable 2.0. The latest release is 2.0.0-rc.15 (2026-10-19). Its default features include download-binaries, a build-time download of prebuilt ORT. The ORT C API itself is versioned and backward compatible: a caller asks OrtApiBase for API version N through GetApi(N), and newer ORT builds still serve older versions.
- Vendor-neutral alternatives do not fit user-supplied models: burn turns ONNX into Rust code at build time, ncnn needs every model converted with pnnx, and candle has no wgpu backend.
- Package weights: CUDA torch wheels are about 2.0 to 2.6 GB, the AMD ROCm stack about 1.2 GB per gfx target, and ORT CUDA with cuDNN and cuBLAS about 1.6 GB.
- Driver shader caches (NVIDIA, AMD, the D3D system cache) and Windows ML EP installs land on the system drive. No per-application redirect was found.

## Decision

The general pinning rules (exact versions with hashes, no nightly, pre-release or self-updating dependency, an archive of every shipped binary, and probing of layers we do not control) are set in ADR-0019. This ADR applies them to devices and lanes.

### Device registry

1. UtaiEditor keeps one device registry. Each GPU is registered under a persistent key made of its PCI vendor, device and subsystem ids, its bus location and its architecture (sm_XX for NVIDIA, gfxXXXX for AMD, the GPU generation for Intel). The LUID is a runtime attribute: it is re-read at every start and used only to bridge DXGI, CUDA and other APIs while the app runs. No persisted data is keyed on the LUID. A shadow copy that DXGI lists resolves to the entry of its physical device. Software adapters (for example the Microsoft Basic Render Driver) are not registered as GPUs.
2. At every start the host (the guardian and core, ADR-0002):
   - maps the registry to the ordinals of each runtime (DXGI, CUDA, HIP and the others). Runtime ordinals are recomputed at every start and are never used as device identity.
   - probes and logs each GPU's driver version, the version of each installed Windows ML EP (item 11) and the DirectML.dll version. These versions are attached to every capability verdict and every diagnostic bundle. A failed probe is logged and shown, never silent, and the affected lane can fall back (item 5).

   Because the core loads no GPU DLL (ADR-0002), enumeration and probes that need a vendor library run in a short-lived probe process.
3. The host sets the device mask for every worker explicitly from the registry. Inherited device masks are removed from the worker environment (ADR-0011).

### Capability matrix

4. Capability is recorded per combination of (device, lane, model, precision), where device is the persistent key from item 1. It is measured on first use in a sacrificial worker process, with a zero input and a tiny input. The result is cached, and its reason is shown in the UI.
5. Auto picks the best lane according to the measured results. Auto never falls back silently. When a fallback happens, the UI and the log state it as a fact: the requested device and lane, the ones actually used, and why.
6. Precision defaults to fp32. fp16 is enabled for a device, lane and model only after validation on that card, and the validation includes the zero-input and tiny-input tiers. A CPU EP run does not validate fp16 for a GPU.
7. Every stage reports the device it actually used and the number of non-finite values it produced. Both are fields of the stage diagnostics that ADR-0005 owns.

### Lanes

8. Inference and training run in lanes:

| Lane | Coverage | Inference | Training | Notes |
| --- | --- | --- | --- | --- |
| cuda13 | NVIDIA 20 to 50 series | ORT CUDA 13 build (1.27 or later; exact pin in ADR-0019) | torch 2.15 cu132 | Driver R580 or newer |
| cuda12-legacy | NVIDIA 10 series. Maxwell and Volta: torch 2.14.1 cu126 includes them, but ep-cuda12 on Windows has no kernels for them; their scope is open (see Open questions) | ORT ep-cuda12 0.4.0, cuDNN <= 9.10; fallback CUDA 12 onnxruntime-gpu 1.29.0, sm_61 coverage unverified (item 17) | torch 2.14.1 cu126, frozen | End-to-end runs still to be verified on a real GTX 10-series card |
| dml | Any DX12 GPU; AMD, Intel and NVIDIA can fall back here | ORT 1.24.4 DirectML, frozen, legacy | none | Own process; inputs bucketed by length |
| amd-rocm | Inference target: RDNA2 to RDNA4 via the optional Windows ML AMD GPU EP. Training: gfx1030, gfx1035, gfx1100 and gfx1201 (the pinned device packages) | Windows ML AMD GPU EP, optional | TheRock stable release therock-10.2 (torch 2.15.0+rocm10.2.0, cp312), one device package per gfx target, mirrored by us (item 12) | Official AMD wheels cover only RDNA3/4 dGPUs; wider coverage needs community reports from real hardware |
| intel | Arc, Iris Xe | OpenVINO EP | torch XPU on Arc | No training path on Iris Xe |
| webgpu | Cross-vendor, also Mac | Experimental; evaluate first | none | May require Developer Mode |
| cpu | All | ORT CPU | torch cpu | Last resort |
| coreml/mps | Mac (left to the community port) | CoreML EP | torch MPS | Interface only |

9. Each lane is a downloadable runtime component (ADR-0004). It is installed in a private directory under the data root (ADR-0014) and loaded by absolute path inside its own worker process. No lane depends on PATH, CUDA_PATH or a CUDA Toolkit or cuDNN that the user installed. Each lane worker restricts DLL search to its private directories and System32. A test with a conflicting CUDA Toolkit on PATH and CUDA_PATH checks that every GPU DLL a worker loads comes from its lane directory.
10. One lane runs per worker process, so two ORT versions never share a process. The dml lane runs in its own process, pinned to ORT 1.24.4, and buckets inputs by length so that not every input shape gets its own memory pool.
11. The minimum system is Windows 10 22H2 or Windows 11. Windows ML plugin EPs are used only as optional acceleration on Windows 11 24H2 or later. No device needs a Windows ML EP to be supported; the dml and cpu lanes stay available. Windows ML is integrated only through its stable SDK (Microsoft.Windows.AI.MachineLearning 2.6.93). The version of each EP a process loads is read through ExecutionProvider.PackageId and logged (item 2). The EP update and minimum-version APIs need the pre-release SDK 2.9.42-experimental and are not used (ADR-0019).
12. GTX 10-series inference is supported through cuda12-legacy. GTX 10-series training runs on the frozen torch 2.14.1 cu126 lane. AMD training runs on the amd-rocm lane, which uses one TheRock stable release, admitted only after our own tests pass on it. The pinned release is therock-10.2 (2026-11-18), with torch 2.15.0+rocm10.2.0 for cp312 and the device packages for gfx1030, gfx1035, gfx1100 and gfx1201. Each package is pinned by its exact local version (for example 2.15.0+rocm10.2.0) and its hash, installed with per-package index rules so that no generic package and no other ROCm build can come from the TheRock index, and served from our mirror. Each gfx target is validated on real hardware before the lane offers it (not done yet). That lane is optional and is never installed or selected by default. It moves to a newer stable release only by our own decision after a re-test, and it never follows nightlies. Both training paths are labelled experimental. AMD and Intel inference go through ORT lanes, not through torch.
13. A lane component declares the architectures it covers, its runtime versions and its driver floor (for cuda13: R580 or newer).

### Faults, caches and supply

14. Fault-injection switches simulate EP failure, device loss and missing headers, so that every fallback path actually runs in tests.
15. All GPU caches are redirected under the data root (ADR-0014), at least: CUDA_CACHE_PATH; MIOPEN_USER_DB_PATH and MIOPEN_CUSTOM_CACHE_DIR; the MIGraphX cache (ORT_MIGRAPHX_CACHE_DIR or cache_dir); the TensorRT caches (trt_*_cache_path, nv_runtime_cache_path); the OpenVINO cache_dir; and on the Mac the CoreML ModelCacheDirectory. Writes that cannot be redirected are documented and covered by the clean-machine audit in ADR-0014.
16. GPU resets are classified and restarted as ADR-0013 item 10 defines; a fallback after a reset follows item 5.
17. We keep our own copies of the ORT sources and of every ORT binary and plugin EP package we ship, pinned by hash, under the archive rule of ADR-0019. Reasons: the upstream GitHub repository has returned 404 since about 2026-11-17 (cause unverified), and the CUDA 12 plugin EP and the CUDA 12 onnxruntime-gpu builds after 1.26.0 are published only on Microsoft's Azure Artifacts feed. Packages from that feed are installed only through hash-pinned locks, never from the feed as a free index, because it also carries .dev builds. The frozen fallback for cuda12-legacy inference is the CUDA 12 onnxruntime-gpu 1.29.0 build from that feed, pending a check that it covers sm_61, rather than the PyPI 1.26.0. The TheRock release of item 12 is mirrored and pinned the same way.

### ONNX Runtime binding

18. Rust code calls ORT through our own thin binding over the versioned ORT C API (OrtApiBase and GetApi(N)):
    - The binding is generated once against the lowest API version we use, committed to the repository and pinned. Because the C API is backward compatible, the same binding loads the newer ORT build of each lane.
    - Each worker loads its lane's ORT library by absolute path at run time (item 9). Nothing downloads ORT at build time, and release builds run with network access denied (ADR-0019).
    - Each lane declares the highest API version its ORT build provides, for example API 24 for the dml lane on ORT 1.24.4. No code path requests a higher version than its lane declares.
    - The ort crate is not used, because only release candidates of it exist.

## Consequences

Easier:

- A device mask always names the intended card, on hybrid and multi-vendor machines too.
- Cached capability verdicts survive restarts, because they are keyed on PCI identity and architecture, not on the LUID.
- A lane crash, an EP failure or a GPU reset ends one worker, not the application (ADR-0002).
- Adding or replacing a lane means shipping a component; the core does not change.
- The user can see which device and lane ran, and why another one did not. Driver, EP and DirectML versions are in every report.
- One binding serves every lane, from ORT 1.24.4 on dml to the ORT pinned for cuda13 (ADR-0019), and the build has no hidden download.

Harder:

- The first use of each combination pays for a probe in a separate process.
- There are many lanes to build, mirror and test, and each GPU lane weighs gigabytes.
- cuda12-legacy is frozen: torch 2.14.1 cu126, cuDNN 9.10 or older, and R580 as the last driver. Components that need newer operators will not run on Pascal. With 184 of 332 kernel entries for sm_61, some models may fail the probe there and be measured onto another lane.
- The Windows ep-cuda12 build has no Maxwell or Volta kernels, so on those cards the measured inference result is expected to point to dml or cpu.
- dml is frozen at 1.24.4: no new operators and no fixes. Its DirectML layer has had no redistributable release since 2024-10-28. Length buckets add padding work.
- The AMD training lane rests on TheRock release-ready claims that AMD's official matrix does not repeat. Mirroring is required because upstream retention is not documented and stable releases follow every 6 to 7 weeks. Staying on one tested stable release means AMD users get TheRock fixes only after we re-test and re-pin.
- Windows ML EPs install system-wide on the system drive and update themselves. This is accepted only because they are optional; the probe records the EP version each run used.
- We maintain the ORT binding. A new ORT function needs a binding update, and only lanes whose declared API version provides it can use it.

Risks and how we watch them:

- Upstream ORT outage: builds and CVE tracking depend on mirrors. We keep the mirror current.
- The Azure CUDA 12 feed mixes stable and .dev builds: only hash-pinned locks reach it, and the lockfile check of ADR-0019 rejects pre-release versions.
- fp16 regressions: the zero and tiny tiers run on every validation; validation is per card.
- Wrong capability verdicts: every verdict is logged with its reason and the driver and EP versions, and fault injection exercises each fallback in tests.
- DLL leakage from user installs: the conflicting-Toolkit test of item 9 runs in CI.
- System-drive writes by drivers: the clean-machine audit lists them; they are documented, not hidden.

## Alternatives considered

- In-process ORT in the main process with the GPU EP chosen at start, as in v2. Rejected: one GPU EP per build, an access violation in a headless lab test when DirectML was added to the CUDA build, and DirectML can no longer share an ORT version with CUDA 13.
- Windows ML as the main GPU path. Rejected: Windows 11 24H2 or later only, system-wide installs that update themselves, and no path on Windows 10.
- The Windows ML EP update and minimum-version APIs, to control EP versions. Rejected: they need a pre-release SDK (ADR-0019).
- DirectML for every card that is not NVIDIA, as in v2. Rejected as the main path: maintenance mode, frozen at 1.24.4, one memory pool per shape. Kept as the fallback lane.
- Vendor-neutral native runtimes (burn, ncnn, candle). Rejected: none of them loads arbitrary user ONNX models at run time on all vendors.
- WebGPU EP as the cross-vendor main path. Not chosen yet: experimental and may require Developer Mode. Kept as an experimental lane.
- Fixed support tables or name matching instead of measurement, as in v1 and v2. Rejected: they encoded policy as if it were hardware fact and missed fp16 NaN cases.
- Keying the registry on the LUID. Rejected: a LUID is unique only until the next restart, so persisted verdicts would be lost or attached to the wrong device.
- Dropping GPU support for the GTX 10 series. Rejected by owner decision (2026-12-06): GTX 10-series inference is supported.
- AMD's official Windows PyTorch wheels for AMD training. Rejected: they cover only gfx1100/1101/1200/1201 discrete cards, only Windows 11, and stop at torch 2.9.1.
- A tested TheRock nightly for AMD training. Rejected: a stable channel now exists, and the pinning rule allows a pre-release only when no stable release exists (ADR-0019).
- The ort crate as a documented pre-release exception, exact, vendored and hash-pinned. Rejected: it has only release candidates, and its default features download ORT binaries at build time.
- Python workers with pinned onnxruntime wheels for all ORT inference. Not chosen: it would put every inference path behind a Python runtime, while this design keeps Python to training, conversion and a few inference paths (ADR-0011).
- fp16 by default. Rejected because of the three NaN mechanisms above.

## Open questions

- Which changes invalidate a cached capability result: driver version, lane version, model hash, OS build, Windows ML EP version?
- What "best" means for Auto (speed, memory headroom, validated precision), and whether a discrete GPU is preferred over an iGPU on hybrid machines, also across vendors.
- What the host does when it cannot read the driver version before a lane download, or cannot determine compute capability. v2 failed closed on unknown compute capability but let the download proceed on an unknown driver version. Whether to keep fail-closed is open.
- How the registry recognises a card whose bus location changed (another slot, an external enclosure), and how identical cards are told apart then. Whether bus location stays stable across driver and firmware updates is unverified.
- Whether Maxwell and Volta are in scope at all. torch 2.14.1 cu126 would allow training on cuda12-legacy; the Windows ep-cuda12 build has no inference kernels for them.
- Whether the amd-rocm pin adds device packages for gfx targets beyond gfx1030, gfx1035, gfx1100 and gfx1201, for example other RDNA2 and RDNA3 cards, RDNA3.5 iGPUs and the 780M. Judging by the target names, these are not covered by the four pinned packages (inferred); whether one device package covers a whole GPU family is unverified. TheRock's stable index also lists device packages for other gfx targets. Each added target needs validation on real hardware.
- The exact format of the Intel GPU generation identifier in the registry.
- Which mechanism restricts DLL search in lane workers (for example SetDefaultDllDirectories with AddDllDirectory, or preloading every dependency by absolute path). v2 measured AddDllDirectory as having no effect in its setup.
- What evaluation the webgpu lane needs before use, and whether Developer Mode on user machines is acceptable.
- Which Windows ML EPs are integrated first.
- Which stable Windows ML SDK calls the optional acceleration path needs to make a catalogue EP ready and register it, and whether 2.6.93 has them (unverified).
- Where the mirrored ORT, plugin EP and TheRock artefacts are hosted for users. Distribution channels are deferred (ADR-0018); the archive copies follow ADR-0019.
- How hardware usage is sampled. Where hardware usage is shown is set in ADR-0022 item 5; the approved design (`docs/design`) shows each device's load and memory, with UtaiEditor's share, and changes a reading at most once a second. Open: the source of the numbers (OS GPU performance counters keyed by adapter LUID and mapped to registry entries, as item 1 allows, or vendor libraries, which core does not load; ADR-0002); which process samples them (core, or a resident sampler, which would then need a row in ADR-0002's process table); how UtaiEditor's share covers all processes in the guardian's Job Object; and the message type that carries the readings to the UI (ADR-0003), given that the design samples nothing while the readings are hidden. The prototype phase settles it.
- Which model, and which lanes, the prototype phase uses to exercise the capability measurement of item 4. A candidate is a small ONNX graph that we generate ourselves, so that its licence is clean and no non-commercial weights are bundled (ADR-0004 item 8). The ORT build of the cpu lane and the CUDA runtime libraries of the cuda13 lane are still open in ADR-0019.
- Where the device registry of item 1 and the capability cache of item 4 are stored, in what format, and how stored entries are migrated when the format changes. One candidate keeps the registry as one JSON file in the app root's `config/` folder and the cache as one JSON file per (device, lane, model, precision) combination of item 4 in the data root's `cache/` folder (ADR-0014 item 1).
- Whether core may enumerate adapters through DXGI (item 2) and read the OS GPU performance counters itself, or whether either counts as loading a GPU DLL, which ADR-0002 item 2 rules out for core. The prototype phase records which modules these calls load into the process. The answer bears on which process samples hardware usage (see the question on hardware usage above).
