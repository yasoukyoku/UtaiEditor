# ADR-0014: Storage and portability

- Status: Accepted; item 18 superseded by ADR-0027
- Date: 2026-12-06

## Context

The product requirement is a single location: nothing on the system drive, one folder that holds everything, large files allowed in another place but never scattered, and as few external dependencies as possible.

Lessons from the earlier projects:

- UTAI (v1) wrote to `%APPDATA%`, its installer unpacked into `%TEMP%`, the shell's own config folder was not redirected, and Python libraries used their default caches.
- UtaiSynthesizer (v2) was half portable. Config, autosave, logs, the WebView profile and the downloaded CUDA runtime sat next to the exe, and the data root could move. Still on the system drive were the default install under `%LOCALAPPDATA%`, HKCU keys, `%TEMP%` for transcoding, AppData fallbacks and the default caches of Python child processes. Product tests leaked more than 12,000 folders into the system temp folder.
- v2 kept UI settings in WebView `localStorage`. They could not be read or copied on their own; migrating them meant copying a 170 MB browser profile.
- "Cannot read, so use the default and overwrite" destroyed data in v2. One parse failure reset `config.json` and lost the data-folder setting. A dataset manifest came back as an empty shell (the path that would overwrite a corrupt manifest was itself latent). NaN weights overwrote the best checkpoint. A new run name overwrote an old run. Reclaiming a data root copied deleted trees back. Some related hazards were found in review or in experiments rather than seen in the field; the pattern is the same.
- Windows file-system traps seen in v2:
  - CJK paths broke where third-party libraries use narrow (ANSI) APIs: ONNX Runtime session creation went through the process code page, and faiss used a narrow `fopen`.
  - A shipped folder with a reserved device name broke every beta tester, while the developer machine allowed it.
  - exFAT rejected 1970 file times (os error 87).
  - Renaming a large staged folder into place failed with os error 5, because Defender held handles on the new files for minutes. v2 switched to a single commit-marker file written last.
  - A recursive delete in developer tooling followed a junction and emptied folders. v2's sweep code still follows junctions.
- Antivirus: "cannot read" errors (os error 2 during model conversion and package download) are common on user machines and usually come from third-party antivirus. They must never be reported as corrupt files.

External facts (as of 2026-12):

- Python path budget. torch 2.13 and later wheels contain a path about 162 characters deep relative to `site-packages` (measured by others). Without the `LongPathsEnabled` registry setting, which only an administrator can change, the full path up to and including `Lib\site-packages\` of every Python environment must be at most 85 characters. 97 would be enough only if the deepest torch entry is a file, which is unverified. Both numbers are computed from the Windows path limits. `python.exe` declares itself long-path aware; native tools such as compilers, hipRTC and third-party executables may not be.
- Non-ASCII characters and spaces break specific native tools. hipRTC splits its options on whitespace. Some Japanese text tools failed on multibyte dictionary paths. External UTAU resamplers that read ANSI arguments fail on non-ASCII paths.
- Python venvs cannot be moved: the Python documentation calls them not movable, and the interpreter path in `pyvenv.cfg` is believed to stay absolute. Flat environments can be moved (ADR-0011).
- Tool defaults write outside any app folder. uv installs Pythons under `%APPDATA%` and registers them in HKCU; its cache goes to `%LOCALAPPDATA%`. CUDA's compute cache goes to `%APPDATA%`, the torch compiler cache to system temp, Hugging Face to the user home, Intel's compiler cache to `%LOCALAPPDATA%`. pip reads config files from the user profile and ProgramData. Each of these has an override variable.
- No redirect was found for D3D driver shader caches (NVIDIA, AMD and the system cache; their locations come only from secondary sources). Windows ML installs its execution providers system-wide (location inferred). Antivirus, Prefetch, and libraries that ask Windows for known folders directly cannot be redirected either.
- Electron's built-in "portable" format and one-file Python freezers unpack into system temp.
- A WebView2 Fixed Version runtime inside the app folder needs ACL grants on Windows 10, and from runtime 159 on Windows 11 as well. It cannot run from a network path (ADR-0015).

## Decision

Layout

1. Everything lives under one folder, the app root, at a location the user chooses. The data root is the `data/` folder. It is inside the app root by default and can move as a whole to another drive. The data root must meet the path constraints of items 7-8; whether they also apply to the rest of the app root is open (see Open questions). All ADRs use these two terms.

   ```
   <chosen location>/UtaiEditor/   the app root
     UtaiEditor.exe  the guardian: small, stable launcher; supervises and starts updates (ADR-0002, ADR-0018)
     app/            program, read-only: versioned program folders app/<version>/ (ADR-0018)
     config/         settings: human-readable, versioned files; UI settings live here, not in WebView storage
     logs/           per-process logs; crash/ holds dumps with a size cap and retention (ADR-0013)
     webview/        user data of the web engine (ADR-0015)
     data/           the data root (library); here by default; can move as a whole to another drive
       components/     runtimes, backends, installed plugins (content-addressed)
       models/  voicebanks/  cache/  temp/
       staging-ascii/  for UTAU resamplers that accept only ASCII paths
   ```

   The launcher sits outside the versioned program folders. ADR-0018 defines the launcher and the contents of `app/`.

1a. The data root also has `recovery/`, with the command journal (ADR-0007 item 10d). (settled on 2026-12-23)
1b. `recovery/` also has the records of exports (ADR-0013 item 25a). (settled on 2026-12-24)
1c. Programs and plugins that are used in place stay where they are, also outside the app root and the data root (ADR-0036 item 1). `config/` has the agreements of the user to them (ADR-0036 item 5). (settled on 2026-12-25)
2. The portable zip runs where it is unpacked. The optional installer also defaults to a location off the system drive.
3. A copy of the whole app root on another drive starts without changes when the data root still meets the path constraints of item 7; otherwise the app shows the rule as item 8 describes (gate 4 of ADR-0015).

Redirection

4. Every child process gets `TEMP` and `TMP` pointed at `data/temp`. Every known cache variable (torch, Hugging Face, pip, MIOpen, CUDA and others) points into the data root. GPU runtime caches follow ADR-0010, Python environments ADR-0011. uv's Python registration and every other registry-writing default are disabled (ADR-0011).
5. A test that fails on any write outside the app root and the data root guards this.
6. UTAU feature caches are never written into voicebank folders; they go into our cache (ADR-0009).

Path constraints

7. The data root holds the Python runtime, so it must meet the runtime path constraints that ADR-0011 item 11 owns: ASCII only, no spaces, on NTFS, and short. "Short" means that every directory that receives unpacked wheels is at most 85 characters long: each `Lib\site-packages\` directory of a lane or an isolated environment, each overlay directory and the uv cache directory. 85 is the conservative value; 97 would be enough only if the deepest torch entry is a file, which is unverified. The limit for the data root itself is that budget minus the fixed layout below the data root.
8. When the chosen location fails a constraint, the app names the rule, explains why it matters, and asks for another location. It never asks the user to enable long paths in the registry.
9. Voicebanks and project files may live at any path, including paths with CJK names.

Storage layer (all disk access goes through it)

10. Reads have three outcomes: ok, absent, unreadable.
11. After a failed read the file is never written back over. A bad file is quarantined.
12. Writes are atomic: write a temporary file, fsync, rename.
12a. The command journal is appended to and flushed, not replaced for each command; ADR-0007 items 10a to 10d say how, and when an unfinished append at its end is cut off, which is not writing back after a failed read (item 11). Starting it anew is an atomic write. (settled on 2026-12-23)
12b. A mark that only has to survive the end of a process, and without which everything still works, may be written in place, without a flush and without the storage layer. (settled on 2026-12-23)
13. A recursive delete first confirms an ownership marker. Deletes never follow directory junctions.
14. Every name we generate passes a Windows reserved-name check.
15. Models load from bytes or through wide-character APIs, so CJK paths work.
16. On suspected antivirus interference: a bounded number of retries, then a message that names antivirus as a likely cause. "Cannot read" is reported apart from "corrupt" and carries the OS error code (ADR-0013).
16a. ADR-0013 items 6 and 17a to 18a decide how the log files are written, rolled, deleted and read. (settled on 2026-12-22)

Honest boundaries

17. These writes cannot be redirected, and the documentation says so:
    - D3D driver shader caches (NVIDIA, AMD, system);
    - Windows ML execution-provider installs (an optional accelerator on Windows 11 24H2 and later only);
    - antivirus, Prefetch, and third-party libraries that ask Windows for known folders;
    - the optional installer's uninstall registry entry and Start menu entry.
17a. What a program or a plugin that is used in place (ADR-0036) writes outside our folders cannot be redirected either, and the documentation says so. (settled on 2026-12-25)
18. The portable zip writes no registry entries. The single exception is the WER value of ADR-0013, which exists only while the app runs and is removed on clean exit. (superseded by ADR-0027)
18a. The test of item 5 and the audit of item 19 also guard the rule of ADR-0027 item 3: they compare the keys of `HKEY_CURRENT_USER` before and after each smoke test, by the time of their last write. A key that is new, gone or changed is a failure. The time does not say which value of a key changed. (settled on 2026-12-22)
19. "Nothing on the system drive" is guarded by audit. On a clean virtual machine, `%USERPROFILE%` (including `%APPDATA%` and `%LOCALAPPDATA%`), the default user temp folder (`%TEMP%`) and `%PROGRAMDATA%` are snapshotted before and after each component's smoke test. A new file is a failure. Writes that cannot be stopped are written into the documentation.
19a. The audit and the test of item 5 share one list of allowed paths, each with its reason. The list starts empty. A path is added only when a run has shown a write there that nobody can stop, and the documentation then names the write in the same words (item 17). A registry key can be on the list only when Windows writes it by itself; what our own processes write there stays a failure (ADR-0027 item 3). (settled on 2026-12-22)

## Consequences

- Moving, backing up or removing the portable app means handling one folder. Support has one tree to look at, and the diagnostic bundle (ADR-0013) collects from it.
- GB-scale caches and temp files no longer fill the system drive.
- Some users cannot keep the data root where they first wanted it: a user folder with a non-ASCII name, a path with spaces, or a deep default location such as one under `AppData\Local\Programs`. They must pick a short folder, ideally at the root of a data drive. The message has to make this easy to accept.
- An exFAT or FAT drive cannot hold the data root.
- Each new library or GPU runtime brings new cache variables to find. The outside-root test and the clean-VM audit, run for every component, are the guard.
- The three-state read rule changes failure behaviour across the code: a data root on an unplugged drive is unreachable, not an empty library, and nothing writes into it.
- Antivirus retries delay the final error by a bounded time.
- The shell choice (ADR-0015) adds its own limits: a Fixed Version WebView2 needs ACL grants on Windows 10, and from runtime 159 on Windows 11 as well. The grants may not survive moving the folder (inferred), and the runtime cannot run from a network path. Whether a program folder on FAT or exFAT, which have no ACLs, works with a Fixed Version runtime is untested (ADR-0015, Risks); the relocation test must include a FAT or exFAT program folder.
- Tests need CJK and space paths, reserved names and exFAT volumes, because the developer machine hides these failures.

## Alternatives considered

- Standard per-user Windows locations (`%APPDATA%`, `%LOCALAPPDATA%`, system temp). Conventional, but against the single-location requirement; both earlier projects filled the system drive this way.
- The v2 split: a movable data root, with install, temp, caches and registry state on the system drive and UI settings in WebView storage. Half portable, and settings could not be copied on their own.
- Requiring `LongPathsEnabled`. Needs administrator rights and a registry change, and does not help native tools that are not long-path aware.
- Runtime and caches in a separate folder that the app picks itself whenever the chosen data root fails the path rules. Files then land where the user did not choose. Instead, the constraint sits on the data root, and the user chooses.
- Python venvs for the runtime. They break when the folder moves.
- Electron's built-in portable format or one-file freezers. Both unpack into system temp.
- Renaming large staged folders into place. Antivirus handles make it fail; v2 learned to use a commit marker instead.

## Open questions

- The exact maximum length of the data-root path. The 85-character budget of item 7 applies to the full path of every directory that receives unpacked wheels, and the folder layout under `components/` is not fixed yet. Whether the 162-character entry is a file or a folder (97 versus 85) is unverified.
- How content addressing under `components/` (ADR-0004) fits that budget. A full SHA-256 name has 64 characters. Even a short prefix (a drive root, a one-letter folder and `data\components\`, about 21 characters) plus a 64-character name plus `\Lib\site-packages\` (19) gives about 104 characters, above 85. Python lane, isolated-environment and overlay directories therefore need short ids or an index from hash to short name, so that ADR-0011 item 11 holds. Which of the two is open.
- How the new location of a data root that was moved to another drive is recorded, and what the app shows when it is unreachable (v2 showed a warning toast).
- Whether the ASCII, no-space and NTFS rules apply only to the data root or to the whole app root, and whether the app offers to place only the data root elsewhere when the rest of the app root fails them.
- Whether the guardian itself uses any temp folder (dump writing, update staging), and if so that it uses `data/temp`. Item 4 covers child processes only.
- A reserved-name check for shipped and packaged names. The v2 incident was a shipped folder, not a generated name, so item 14 alone would not have caught it.
- Retry counts and back-off for antivirus interference.
- Handling of voicebanks and projects on exFAT (for example clamping file times, as v2 did).
