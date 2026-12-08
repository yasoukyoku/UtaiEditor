# ADR-0012: Safe model import

- Status: Accepted
- Date: 2026-12-06

## Context

Users bring models from the community: RVC and so-vits checkpoints, separators, vocoders, DiffSinger and OpenUtau voicebanks. Many community weights are Python pickle files (in a hand-picked, not representative sample of 14 model repositories, 11 shipped pickle-like files). Loading a pickle can run arbitrary code. The model package format and its manifest are defined in ADR-0005; this ADR defines how files get into that format safely.

Lessons from UTAI (v1) and UtaiSynthesizer (v2):

- v1 and v2 loaded user-supplied and downloaded checkpoints with an unsafe unpickler, in some cases automatically after downloads without pinned hashes. Their conversion step was not isolated.
- Unsafe loads were not limited to a converter. They also appeared in import-time analysis, verification scripts and training code, so a fix at one call site does not close the problem.
- Other untrusted binary formats, such as faiss index files, were read with native parsers in ordinary processes.
- The documentation of one of our own earlier model releases tells users to load it with weights_only=False.

External facts as of 2026-12:

- PyTorch 2.6 (2025-01-29) made weights_only=True the default for torch.load. The weights_only unpickler itself had a remote code execution bug in 2.5.1 and earlier (CVE-2025-32434) and a memory corruption bug fixed only in 2.10.0, released 2026-01-21 (CVE-2026-24747). The PyTorch docs say weights_only does not guard against denial of service and that memory corruption might still be possible. TORCH_FORCE_WEIGHTS_ONLY_LOAD=1 overrides every call site.
- Upstream code still opts out: SoulX-Singer calls torch.load with weights_only=False, and Applio's main branch falls back to weights_only=False after any exception in one loader.
- Scanners are blocklists or heuristics. picklescan had at least eight CVEs in 2025. One ShadowPickle variant evaded scanners at a 63% rate (2026). Hugging Face says its own pickle scan is not 100% foolproof.
- Malicious models were found on Hugging Face in 2024, 2025 and 2026. In one 2024 case, Hugging Face's own safetensors conversion service could be hijacked through a malicious PyTorch file: the conversion step itself is attack surface.
- A data-only Rust pickle reader exists (candle's pickle.rs). It executes no code. It accepts unknown objects symbolically and silently skips entries it does not understand, so a converted state_dict can be incomplete without an error. It reads only zip-format checkpoints.
- safetensors has an audited layout: an 8-byte header length, a JSON header capped at 100 MB, and a byte buffer without holes. Third-party parsers have had bugs (CVE-2026-70660), so the official parser matters.
- ONNX external-data locations must not contain "..", and path traversal bugs existed (CVE-2024-27318, CVE-2025-51480). ORT custom operators are native shared libraries, so they are a code channel.
- OpenUtau dependency packages (.oudep) can carry native DLLs, and UTAU resamplers are executables.
- Windows AppContainer isolates network, files and processes, but read access is less restricted than write access unless ACLs deny it.
- Licences: openvpi's default NSF-HiFiGAN and PC-NSF-HiFiGAN weights are CC BY-NC-SA 4.0 (non-commercial). 2025-2026 zero-shot singing models ship as Python code plus checkpoints without ONNX, mostly pickle (Vevo2's model weights are safetensors). YingMusic weights are CC-BY-NC-4.0 and Vevo2 is CC-BY-NC-ND-4.0, while SoulX-Singer is Apache-2.0.

## Decision

### Boundary

1. The host (ADR-0002), the ui and audio processes and all inference workers never parse pickle.
2. Input files are classified by content (magic bytes, archive structure), never by file extension.
3. Files that are already in a safe format (ONNX, safetensors, and foreign safe packages such as OpenUtau voicebanks) are validated with the checks in item 7, plus strict schemas (with a safe YAML loader) for YAML, JSON and dictionary files, and then installed.

### Conversion of the pickle family

4. Files that content classification identifies as pickle (typically .pth, .pt, .ckpt, .bin, .pkl) and faiss .index files are first copied into a quarantine directory. They are converted in a one-shot process, supervised like every worker (ADR-0002, ADR-0013), that:
   - runs with low privilege (AppContainer or low integrity level);
   - runs in a kill-on-close Job Object with memory and time limits;
   - has no network access;
   - can read only the quarantined copy and write only to a new, empty output directory.
5. The converter first tries a data-only Rust reader for plain state_dicts. Because that reader skips unknown entries silently, the converted key set is checked against the set the architecture expects. If the data-only reader cannot read the file, or the key set does not match, the result is discarded and the converter uses torch, pinned exactly (2.10 or later required), with weights_only=True and a per-architecture allowlist. On this default path the converter runs with TORCH_FORCE_WEIGHTS_ONLY_LOAD=1. If that also fails, item 8 applies.
6. Converter code comes only from UtaiEditor or from a trusted plugin. Code that arrives inside a model package is never run.
7. The converter outputs ONNX or safetensors plus a draft manifest. The host then validates that output as untrusted data:
   - manifest schema, hashes and paths;
   - safetensors through the official parser;
   - ONNX opset and IR version, operator domains (no custom operator libraries), external-data paths that stay inside the package;
   - size limits.
8. A file that the allowlist cannot load is refused by default, with a clear message. After explicit consent for that one file, the user can have it converted with weights_only=False inside the same sandbox. The consent is recorded in the model's provenance record.
9. Downloads whose hash is not pinned are never converted automatically.

### Around the import

10. Import never loads the model for use. File names are sanitized. Scanners serve only as tripwires, never as the gate that allows a load. Every step reports success or failure visibly and writes a log.
11. Native code never enters through model or voicebank import. UTAU resampler executables (ADR-0009), DLLs inside .oudep packages and ORT custom operators go only through the plugin trust flow (ADR-0004 item 6) and run out of process.
12. Models that we publish ourselves are released only as safetensors or ONNX.
13. Downloads follow the integrity rules of ADR-0004 item 7. The signed catalogue that will carry the entries is part of ADR-0018; the owner deferred building it until distribution is near.

### Licences and non-commercial components

14. Model packages record licence and provenance as ADR-0005 item 4 defines. The provenance record also holds the consent record from item 8.
15. A non-commercial component that a pipeline needs, such as some vocoders, is linked, not bundled, under the rule that ADR-0004 item 8 owns.
16. Zero-shot singing models are deferred. The interface for them stays open.

## Consequences

Easier:

- Unless it escapes the sandbox, a malicious checkpoint can only affect its own disposable, network-less process and its output directory. It can read only what the ACLs allow (see Harder). Its output is validated again as untrusted data before use.
- The processes named in item 1 never unpickle a file; models reach them only in validated safe formats.
- Provenance records show where every installed model came from and whether the user overrode a refusal.
- Users of a non-commercial component get a direct link and a clear licence statement instead of searching for it, and it is clear who is responsible for what (ADR-0004 item 8).

Harder:

- Pickle conversion needs a Python lane with torch (ADR-0010, ADR-0011) unless the data-only reader can handle the file.
- We maintain converters per architecture. Several upstreams are archived or dormant (so-vits-svc, Seed-VC, NNSVS), so nobody else will.
- Allowlists must follow each architecture. Some community checkpoints need non-allowlisted globals and will be refused unless the user consents.
- The sandbox is hard to build. AppContainer or low integrity with a bundled Python runtime is expected to need ACL work (untested), and "read only the quarantined copy" is a requirement that ACLs must enforce, because read access is otherwise broad. The macOS port needs a different primitive.
- A hard memory limit on a Job turns overuse into allocation failures inside the converter. That is acceptable for a one-shot process; the failure must be reported as a typed conversion failure, not a crash without explanation.
- Users who expect to drop any .pth file into the app will sometimes see a refusal first.

Risks and how we watch them:

- Even weights_only=True is not a full boundary (CVE-2025-32434, CVE-2026-24747). Isolation is therefore mandatory, also on the consent path, and the converter's torch is pinned exactly (2.10 or later required).
- "Safe" formats still carry parser and metadata risk. We use official parsers, check ONNX external data and treat all manifest and metadata text as untrusted.
- DiffSinger's exporters and v2's converter rely on PyTorch's legacy TorchScript ONNX exporter, which stopped being the default in PyTorch 2.9; no removal date has been announced. Converter tests per architecture catch a removal.

## Alternatives considered

- Load pickle in process with weights_only=True only. Rejected: the unpickler itself has had code execution and memory corruption bugs.
- Rely on pickle scanners as the gate. Rejected: repeated bypasses; they stay as tripwires.
- Convert in an ordinary subprocess, as v2 did. Rejected: a compromised converter would run with full user rights and network access.
- Refuse every pickle file. Rejected: most community RVC and so-vits models exist only as pickle.
- Allow weights_only=False after a warning, without a sandbox. Rejected: the warning does not contain the damage.
- Rust data-only reader only. Rejected as the only path: it silently drops entries with custom objects, cannot read pre-zip files, and cannot export graphs to ONNX. It stays as the first path.
- Bundle non-commercial vocoder weights by default. Rejected by the owner decision of 2026-12-06: link and label instead (ADR-0004 item 8).

## Open questions

- Are original pickle files kept in quarantine after a successful conversion (for re-export or debugging), or deleted?
- Is the Python converter an optional component, used only when the data-only reader cannot handle a file?
- Which lane hosts conversion: always the cpu lane, or the lane the user has installed (ADR-0010, ADR-0011)?
- Do training components load only imported, converted weights (pretrained bases through this pipeline) and write checkpoints in a safe format, as the research recommends?
- AppContainer or low integrity level, and how the "read only the quarantined copy" rule is enforced with each.
- What a scanner hit does: block the consent path, or only warn before consent?
- Which safe format faiss .index files are converted to.
- The default vocoder is an open question that ADR-0005 owns.
- How unsigned community packages are presented (hash identity with a visible notice, or refused) is part of the trust policy that ADR-0004 owns.
- Whether converting an ND-licensed model to another format counts as an adaptation is open in ADR-0017. It matters once zero-shot models are taken up.
- Whether the converter uses the torch pinned for the lane it runs on (ADR-0019) or a pinned torch build of its own, which would need its own entry in ADR-0019. This is tied to the question above of which lane hosts conversion.
