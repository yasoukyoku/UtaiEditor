# ADR-0011: Python runtime

- Status: Accepted; item 13 superseded by ADR-0027
- Date: 2026-12-06

## Context

Python is needed for training (each backend component brings its own training), for the one-shot conversion of pickle checkpoints (ADR-0012) and for a few inference paths. Most inference runs on ONNX Runtime lanes (ADR-0010). CPython cannot be sandboxed in-process (PEP 578), so all Python code runs out of process as tier C components (ADR-0004) under the guardian (ADR-0002). The runtime must work from a portable folder, must not write outside the app root and the data root (ADR-0014) and must survive antivirus software and non-ASCII user environments. Its dependencies follow the pinning rules of ADR-0019.

Lessons from UTAI (v1):

- v1 shipped the official embeddable Python. Its installer bootstrapped pip with get-pip.py, ran pip installs including C-extension builds at install time, cloned dependent projects from upstream HEAD and patched an installed package with a regular expression. Installs were not reproducible.
- The embeddable package's ._pth file puts the interpreter in isolated mode, so the PYTHONPATH that v1 passed was ignored. Reading the CPython source suggests that PYTHONUNBUFFERED and similar variables are still honoured in that mode; this has not been reproduced.
- v1 created no Job Object of its own (the Job that Electron's libuv sets up covered only the direct child) and stopped the backend with a tree kill. Training, ffmpeg and plugin-editor grandchildren could escape.

Lessons from UtaiSynthesizer (v2):

- v2 shipped flat python-build-standalone (PBS) CPython 3.10.20 packs per vendor (cpu, nv-cu130, amd from rolling TheRock nightlies, xpu), all with torch 2.11. Downloads were 0.24 to 1.84 GB, 1.2 to 5.9 GB on disk. There was no venv; launching was python.exe -m. This layout worked and survived moving the folder.
- v2's runtime packs were not protected end to end (no hash-locked lockfiles, no signed index of the packs, one mutable source).
- The training sidecar used piped stdout and stderr and was stopped with a plain process kill. Job Objects existed only for ffmpeg. A 15-minute stall watchdog only warned. Known failures were found by matching stderr text.
- No HF_HOME, TORCH_HOME, MPLCONFIGDIR, NUMBA_CACHE_DIR, CUDA_CACHE_PATH or TEMP redirection existed, so Python children used default caches on the system drive.
- Antivirus: renaming a large staging directory failed with os error 5 while Defender held handles on the new files; v2 switched to a single marker file written last. The environment self-test needed a 15-minute timeout for antivirus cold scans. Users often saw os error 2 during downloads and model conversion, reported as mostly caused by third-party antivirus.
- hipRTC splits its options on whitespace and ignores quotes, so an install path with spaces broke MIOpen kernel compilation.
- A self-test once ran in the wrong lane's interpreter, so it proved nothing.
- Upstream RVC and SoVITS code broke on Chinese model names, and a folder named "aux" broke every beta tester. Without UTF-8 mode, printing CJK text to a piped stdout raised UnicodeEncodeError.
- v2 found that the embeddable package's ._pth layout breaks PyTorch DataLoader worker spawn.

External facts as of 2026-12:

- PBS is maintained by Astral. Release 20261201 includes a Windows install_only build of CPython 3.12.16. PBS Windows binaries checked from an earlier tag (20260901) are not Authenticode-signed; release 20261201 was not checked. Windows install_only trees include include/ and libs/.
- uv 0.13.13 was released on 2026-12-04. By default on Windows, uv installs Pythons under %APPDATA%, registers them in HKCU (PEP 514), adds a bin directory on PATH, caches under %LOCALAPPDATA% and reads config files from %APPDATA% and %PROGRAMDATA%. By default it also downloads managed Pythons by itself (python-downloads is automatic). Each of these has an opt-out. uv hardlinks from its cache by default on Windows, and its default first-index strategy guards against dependency confusion. `uv self update` works only for a uv installed by its standalone installer. uv had 101 releases in the year to 2026-12-06, and its minor versions carry breaking changes. OpenAI announced on 2026-03-19 that it will acquire Astral; whether the deal has closed is unverified.
- Virtual environments are not relocatable: the Python docs call venvs not movable or copyable, and pyvenv.cfg's home is believed to stay absolute (uv's docs do not state it). A portable launcher hit exactly this when its folder was renamed (https://github.com/LykosAI/StabilityMatrix/issues/1466).
- torch 2.15.0's (2026-10-28) CUDA wheels are cu132 and cu134 only. It needs Python 3.11 or later; its CUDA wheels need driver R580 or newer and Turing or newer. Pascal needs torch 2.14.1 cu126. AMD's official Windows wheels are torch 2.9.1, cp312 only. TheRock's stable release therock-10.2 (2026-11-18) has Windows cp312 torch 2.15.0+rocm10.2.0 with device packages per gfx target (ADR-0010). torch XPU 2.15 exists for cp311 to cp315. cp312 is the only CPython ABI that every lane has.
- uv's automatic torch backend ignores compute capability (a GTX 1080 Ti got an unusable cu128 wheel, https://github.com/astral-sh/uv/issues/14742) and cannot serve Windows ROCm.
- torch wheels from 2.13 on contain a relative path of about 162 characters under site-packages; a third party measured this on torch 2.13.0+cu130. Without the LongPathsEnabled registry value, which needs an administrator, the site-packages prefix must then stay at or below 97 characters, or about 85 if that deepest entry is a directory (248-character directory limit). Both budgets are computed, and whether that entry is a file or a directory is unverified. python.exe declares itself longPathAware; third-party native tools may not.
- Python 3.12 does not enable UTF-8 mode by default. The -I flag ignores every PYTHON* variable; -X options still apply.
- From Rust 1.100, stable Rust can create a child suspended, assign it to a kill-on-close Job and resume it without a race. The error mode set with SetErrorMode is inherited by child processes. Orphaned PyTorch DataLoader workers normally exit within seconds when their parent dies, but linger while busy or blocked in a native call; other grandchildren have no such guard.

## Decision

### Interpreter and installer

1. The Python runtime is python-build-standalone CPython 3.12 (x86_64-pc-windows-msvc, install_only), pinned by hash. All lanes use this one interpreter version.
2. The official embeddable package is not used. Virtual environments are not used.
3. A pinned uv binary ships with the app and is used only as the installer. The binary is taken from uv's wheel or zip and pinned by hash; it never comes from uv's standalone installer, and `uv self update` is never run. Every uv default that would write outside the app root and the data root, or to the registry, is overridden:
   - redirected into the app root or the data root: the Python install and download-cache directories, the package cache, and the credentials and tool directories;
   - disabled: registry registration, the bin directory, user, system and project config files, .env files, and uv's own Python downloads.

   uv always uses our PBS interpreter explicitly. Locks are generated with exclude-newer. A uv upgrade always comes with a re-lock and the lane self-tests. The CI clean-machine audit (ADR-0014) checks that no write escapes.

### Environments

4. Each lane has one flat environment: a copy of the PBS tree plus the lane's site-packages. All components on that lane share it. The Python lanes are cuda13 (torch 2.15 cu132), cuda12-legacy (torch 2.14.1 cu126, frozen), amd-rocm, intel (torch XPU on Arc graphics; Iris Xe has no training path) and cpu; coreml/mps is reserved for the Mac (ADR-0010). amd-rocm uses the TheRock stable release that ADR-0010 pins (therock-10.2: torch 2.15.0+rocm10.2.0, cp312, one device package per gfx target). Its packages are pinned by exact local version and hash and installed with per-package index rules, from our mirror only. The lane is optional and is never installed or selected by default. Training on cuda12-legacy and amd-rocm is experimental.
5. A component's extra dependencies go into its own overlay directory, constrained by the lane lock. A component gets its own isolated environment only when its dependencies really conflict with the lane.
6. Every install comes from a lockfile that carries a hash for every artefact. It can run online, from upstream or a mirror (for amd-rocm, our mirror only), or offline, from a wheelhouse with the same hashes. The torch build of each lane is fixed in its lock; no installer-side automatic backend detection is used. CI rejects any pre-release or development version in uv.lock unless it is on the approved exception list of ADR-0019. The Azure CUDA 12 feed of ADR-0010, for example, also carries .dev builds.
7. Who installs software on the user's machine is set by ADR-0004 item 10; for this runtime, only the host's component manager runs the pinned uv of item 3.
8. An install is committed by a marker file written last; a large directory is never renamed into place. A lane becomes usable only after its self-test has passed inside that lane's own interpreter, started through the normal supervised path.

### Spawning

9. For every spawn of Python or uv, the environment is built from an allowlist; nothing is inherited by default.
   - TEMP, TMP and the caches of every known tool point into our directories under the data root. The initial list: uv, pip, Hugging Face, torch hub, TorchInductor, Triton, matplotlib, Numba, CUDA, MIOpen, SYCL, NEO and the XDG directories.
   - Removed at least: PYTHON*, CONDA_*, VIRTUAL_ENV, stale device masks such as *_VISIBLE_DEVICES, and HSA_OVERRIDE_GFX_VERSION.
   - Device masks are set by the host from the device registry (ADR-0010).
10. Workers start as python.exe -I -X utf8 -X faulthandler followed by our bootstrap script. Because -I ignores every PYTHON* variable, the interpreter is configured only through -X options, and the bootstrap sets sys.path explicitly (worker, component, overlay). A launch without either -X flag is a defect: it can bring back CJK encoding crashes or lose crash traces.

### Paths

11. The runtime and its caches live under the data root (ADR-0014). Every directory that receives unpacked wheels is at most 85 characters long: each lane's and each isolated environment's `Lib\site-packages\` directory, each overlay directory, and the uv cache directory. The check runs when the data root is chosen, against the longest such path our layout can produce. These directories are ASCII only, contain no spaces and lie on NTFS. Every name we create passes the Windows reserved-name check.
12. If the chosen location fails a rule, the app names the rule and the reason and asks for another location. It never asks the user to enable long paths or to edit the registry. Voicebanks and project files may be on any path, CJK names included.

### Supervision (with ADR-0002 and ADR-0013)

13. The guardian turns off system error dialogs at start, and Python workers inherit its error mode, within the flag rule of ADR-0013 (item 5). Windows Error Reporting therefore stays active for Python workers: their Application Error records are kept, and the WER runtime exception module can capture their fast-fail dumps if ADR-0013 decides that Python workers register it (an open question there). (superseded by ADR-0027)
14. Each Python worker is created suspended, assigned to the guardian's kill-on-close Job Object, which allows no breakaway (ADR-0002), and then resumed. Grandchildren, such as DataLoader workers, stay in the job. Whether each worker also gets a nested job of its own is open in ADR-0002.
15. Dedicated threads drain each worker's stdout and stderr into rolling log files at all times. The protocol and the heartbeat travel on named pipes, never on stdout (ADR-0003 item 4).
16. The first line of the bootstrap enables faulthandler, writing to stderr, whose text stands in the worker's text log (ADR-0013 item 17b). The bootstrap then installs sys.excepthook, threading.excepthook and sys.unraisablehook.
17. Python workers report liveness by heartbeat, on the transport of item 15 and ADR-0003 (whether heartbeats get a dedicated channel is open in ADR-0003); hang handling follows ADR-0028 and the heartbeat values ADR-0013.
18. Every Python worker end is classified into one of the process-end classes of ADR-0028; for a Python error, the traceback arrives over the protocol.
19. File errors during download, extraction and install keep "cannot read" separate from "corrupt", show the OS error code, retry a bounded number of times and name antivirus software as a possible cause.

## Consequences

Easier:

- Moving or copying the whole folder keeps every environment working, because no environment stores an absolute path.
- One torch per lane on disk; overlays stay small. Within one lane, uv hardlinks on NTFS avoid duplicate files. Different lanes do not share torch, because each uses a different wheel.
- Installs are reproducible and can run fully offline.
- A crash or hang of any Python worker becomes a classified failure with logs, never a silent exit.
- uv and the lane locks change only when we change them: no self-update, no automatic Python download, and no package newer than the lock's cut-off date.

Harder:

- We own the environment builder (copy the PBS tree, remove the Scripts launchers that contain absolute paths, order the overlays). Overlays must not shadow lane packages; the installer has to detect overlap.
- CI must prove that every uv and PBS default that writes outside the app root and the data root stays off. Until the clean-machine audit runs, it is unverified whether uv writes anything outside them with all overrides set.
- A component that needs Python 3.13 or later is not supported.
- Disk and network cost is high: v2's GPU packs were about 1.2 to 1.8 GB to download and 3.6 to 5.9 GB on disk; CUDA torch wheels alone are about 2.0 to 2.6 GB.
- torch 2.14.1+cu126 cp312 win_amd64 is 2,602,768,778 bytes (sha256 97e3bc87ea74367518b740d912a7f5259c25a3c8115bf5916abee1d53ff115a4, 2026-09-30). That is above GitHub's 2 GiB asset limit. Once distribution hosting exists, it is stored in parts of at most about 1.9 GiB (ADR-0018 items 17 and 28); until then the maintainers keep a local copy with its hash (ADR-0019 item 10).
- The cuda12-legacy lane is frozen at torch 2.14.1 cu126 with R580 as the last driver; components that need newer operators will not run on the GTX 10 series.
- The amd-rocm lane is experimental. TheRock stable releases follow every 6 to 7 weeks; nightly retention is undocumented. An installable device package does not prove that the runtime works on that GPU (ADR-0010). MIOpen compiles kernels at run time and needs C++ headers. Staying on one tested stable release means AMD users get TheRock fixes only after we re-test and re-pin.

Risks and how we watch them:

- PBS Windows binaries checked (tag 20260901) are not Authenticode-signed, and the pinned release is likely the same (unverified), so Smart App Control or antivirus may block or quarantine them. Code signing and Smart App Control are out of scope for now by owner decision (2026-12-06; ADR-0018). Install errors name antivirus as a possible cause.
- uv is still 0.x, changes often (101 releases in a year) and breaks compatibility in minor versions, and OpenAI announced that it will acquire Astral, which maintains uv and PBS (closing unverified). We pin uv and PBS by hash, rely on no preview feature, and upgrade uv only with a re-lock and the lane self-tests.
- A native call that holds the GIL can starve the heartbeat thread and cause a false hang kill. Workers need a way to announce long operations, and timeouts must be generous.
- Some writes cannot be redirected (driver shader caches, tools that ask Windows for known folders directly). The clean-machine audit in ADR-0014 finds them; we document them.

## Alternatives considered

- Official embeddable package with ._pth (v1, ComfyUI portable). Rejected: forced isolated mode, pip officially unsupported, DataLoader spawn breakage found by v2, and include/ and libs/ must be copied by hand for JIT tools.
- uv-managed Python with one venv per component. Rejected: venvs break when the folder moves unless pyvenv.cfg is rewritten at every start, the Windows venv launcher adds a redirector process, and more uv defaults must be disabled.
- uv from its standalone installer. Rejected: that install can update itself through `uv self update`, which the pinning rule bans (ADR-0019).
- Prebuilt full runtime packs per lane (v2). Rejected as the main layout: large monolithic downloads, no sharing across components, and a full repack for every dependency change. The idea lives on as the offline wheelhouse.
- Freezing with PyInstaller, Nuitka or Briefcase. Rejected: PyInstaller one-file mode unpacks to the system temp directory and leaves folders behind after a crash, TorchScript needs .py sources, each frozen backend carries its own torch, and plugins still need a real interpreter.
- Conda or Miniconda in the app folder. Rejected: large footprint and channel terms not reviewed. Only its cache-redirection pattern is reused.
- A system Python on PATH. Rejected: an external dependency and not portable.
- A different Python version per lane. Not needed: cp312 is available on every lane.

## Open questions

- Are torch.compile and Triton allowed in components, or banned for portability? They compile C code at run time, create long temp paths and need include/ and libs/.
- May plugins and user scripts add pip packages, only through the host's constrained overlay installer, or only use what the lane provides?
- Delivery source: upstream indexes through mirrors, or self-hosted wheelhouses? Self-hosting means redistributing torch, CUDA and ROCm binaries and paying for hosting. Distribution channels are deferred (ADR-0018).
- Do workers get network access at all? The research suggests running workers offline (for example HF_HUB_OFFLINE=1) so that only the host downloads.
- Worker granularity (one Python worker per component, or several components of one lane in one worker) is open in ADR-0002.
- Does uv install into a non-venv PBS interpreter without --system, and does any EXTERNALLY-MANAGED marker interfere? Needs a test.
- Do multiprocessing spawn children inherit -I and the -X options? Needs a test.
- Should -u and -X pycache_prefix=<cache dir> join the fixed launch flags? The research recommends both.
- The lane self-test timeout. v2 needed 15 minutes for antivirus cold scans. Heartbeat interval and hang threshold are open in ADR-0013.
- MIOpen's default cache locations on Windows are unverified; the redirect list may need additions.
