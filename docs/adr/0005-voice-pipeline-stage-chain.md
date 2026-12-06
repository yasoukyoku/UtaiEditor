# ADR-0005: Voice pipeline as a typed stage chain

- Status: Accepted
- Date: 2026-12-06

## Context

A singing render turns notes and lyrics into audio through several steps: phonemes, timing, pitch, sometimes expression, then a render backend. The earlier projects welded these steps into each backend, and several of their worst render bugs came from that.

Lessons from UtaiSynthesizer (v2):

- The score-to-content model (S2CV) was built in as one feature. It was picked by feature dimension and fixed file name. Its phoneme vocabulary, G2P tables and duration priors were generated from the model repository and compiled into the application; language ids and file names were written by hand. Every retrain needed an application release.
- The backend type was a closed two-value enum. The score render existed twice, one function per backend, repeating the same sequence of about a dozen stage calls. At least one fix was made on one copy and ported to the other only later.
- The decoder feed contract was implicit. The score path fed the SoVITS decoder an inverted voiced/unvoiced flag and 0 Hz rests, conventions the decoder never saw in training, and the result was catastrophic muting until it was fixed. The comparison test stayed green because its reference had the same wrong semantics. The cover path had separate feed code for the same decoder, and RVC needs the opposite rest convention, so the conventions really are per decoder.
- When a user vocoder replaced the default one, v2 checked part of the vocoder geometry, not all of it.
- The render cache signature did not include the content model's identity, so swapping the model did not invalidate old renders. Dozens of environment-variable switches lived in production render code.

Lessons from UTAI (v1): its content model predicted F0 internally and drifted on long notes; its G2P returned a default phone on failure without saying so; and every render was peak-normalised, so loudness jumped after each edit.

What worked in v2 and is kept: the auto-pitch model autotune_a1 takes only note timing and pitch (start in ms, duration in ms, MIDI pitch as a float). It outputs per-note transition and vibrato parameters, and one shared deterministic renderer turns them into the curve used by the overlay, the preview and the render. Notes the user has tuned are skipped. Its known weakness is shallow vibrato on long notes. Because it needs no phonemes, lyrics or speaker, any backend can consume its curve.

External facts as of 2026-12:

- Among model families that can be deployed in an editor as ONNX, DiffSinger leads (v2.5.1, 2026-01-08; main still active in 2026-11). OpenUtau loads DiffSinger voicebanks as ONNX plus YAML without any pickle. DiffSinger main has changed its duration-predictor inputs since v2.5.1, unreleased. The RVC and so-vits families can also export ONNX.
- The zero-shot singing models of 2025-2026 (SoulX-Singer, Apache-2.0; YingMusic, weights CC-BY-NC-4.0; Vevo2, CC-BY-NC-ND-4.0) ship as Python code plus checkpoints, mostly pickle (Vevo2's model weights are safetensors), with no ONNX path and heavy preprocessing. At least one of them generates audio-autoencoder latents, not a mel spectrogram.
- Upstreams are fading: so-vits-svc was archived on 2023-11-11, Seed-VC on 2025-11-21, and NNSVS has not changed since 2023-10. We will have to maintain these converters ourselves.
- Vocoders disagree on the mel contract. NSF-HiFiGAN uses 44.1 kHz, hop 512, 128 bins, 40 to 16000 Hz. BigVGAN v2 uses 0 Hz to half the sample rate. Vocos uses 24 kHz, hop 256, 100 bins. The log base differs too (natural log or log10). The common pitch extractors (RMVPE, FCPE, CREPE) run at 16 kHz with 10 ms frames.
- openvpi's default NSF-HiFiGAN and PC-NSF-HiFiGAN weights are CC BY-NC-SA 4.0, that is, non-commercial.
- UTAU resamplers receive pitch as 12-bit cents in base64 with run-length marks, one point every 5 ticks.

## Decision

1. The voice pipeline is a chain of typed stages:

   ```
   notes + lyrics
     -> [phonemizer] -> [timing] -> [auto-pitch] -> [expression (reserved)]
     -> render backend, one of:
          UTAU:     oto -> resampler -> wavtool (concatenation)
          AI chain: [content model, e.g. S2CV] -> [decoder: RVC / SoVITS / DDSP ...] -> [vocoder]
     -> [post chain] -> mixer
   ```

2. Each bracket is a slot. Several candidates can be installed per slot, and the choice is made per track, with an optional project default. Compatibility between neighbouring slots is checked by port type when the chain is configured, never first at render time.
3. The post chain sits after the render backend and is shared by all backends; its output goes to the mixer (ADR-0008). No stage outside the render backend is implemented once per backend.
4. A model is a package with a manifest. It is a data-only component (tier A, ADR-0004): it carries no code, and runtime components execute it in worker processes (ADR-0010, ADR-0011). Models that arrive in unsafe formats are converted on import (ADR-0012). The manifest declares: stage type, port types, frame rate, chunking limits, languages and their ids, phoneme inventory, speakers and the languages each was trained on, valid combinations of conditions, usable pitch range per speaker, and a content hash.
   - Model-specific G2P mappings and duration priors travel inside the package as data. The host (ADR-0002) never compiles model-derived tables.
   - The audio and F0 contract is written out in full: sample rate, hop, window length, number of mel bins, frequency range, log base, mel scale; F0 unit, frame rate and unvoiced convention. Pairing an acoustic model with a vocoder checks this contract, and a mismatch is reported at configuration time.
   - A decoder model declares the feed conventions it was trained with (item 5).
   - The licence is recorded in three parts: code, weights, and voice (character rights). Each part states whether commercial use and redistribution are allowed and gives the attribution text.
   - Provenance: upstream repository and commit, original file names and hashes, converter version, conversion date.
   - Dependencies may name the vocoder used in training. If it is missing, the user sees one notice at import; at render time the user still chooses the vocoder. This rule is kept from v2.
   - DiffSinger/OpenUtau voicebanks and .oudep vocoders map to our manifest by pure data mapping, without conversion code. When this mapping lands is open, because DiffSinger itself comes later (item 12).
5. Each decoder family has one feed adapter. The adapter applies that decoder's training conventions: voiced/unvoiced polarity, how F0 is filled in rests, interpolation, and so on. The adapter is code, so it belongs to the voice backend component that runs the decoder family (the voice backend kind of ADR-0004), not to the model package. The decoder model package declares its feed conventions as manifest data (item 4); a package whose conventions the backend's adapter does not support is reported at configuration time (item 2). Producers hand the adapter only semantic streams. Cover conversion (audio -> features -> decoder) and score rendering (S2CV -> decoder) go through the same adapter. The SoVITS adapter is SoVITS-specific code and lives in the separately distributed AGPL component (item 11).
6. Auto-pitch is its own stage with this interface:
   - Input: notes (start in ms, duration in ms, MIDI pitch as a float), an ownership mask (anything the user has set is left alone), a seed and an expressiveness value.
   - Output: either per-note parameters, which a versioned renderer in the host draws into a curve, or a curve of cents plus a voiced flag.
   - Machine-written parameters carry provenance (model id and hash). The user can regenerate them or freeze them.
7. Cross-backend auto-pitch follows from item 6: the UTAU backend and the AI backends consume the same curve. Comparing auto-pitch across backends means switching the backend on one track and listening.
8. The UTAU backend samples the curve every 5 ticks, as OpenUtau's classic renderer does. It defines pitch inside the preutterance region, and it does not shift pitch in regions that the oto marks as aperiodic consonant (ADR-0009).
9. Cache keys hash every model, table and parameter that feeds a stage. Editing one note re-renders only the affected phrases. Playback starts with the parts that are ready. Renders are not normalised one by one.
10. Every stage returns its result plus structured diagnostics: failures out of total, the device actually used, any degradation applied, and the count of non-finite values. Degradations, including near-silent rendered passages, are shown to the user (ADR-0013). This ADR owns the stage diagnostics; other ADRs point here.
11. The SoVITS backend is a separately distributed AGPL component that runs out of process and exchanges only files and arrays (owner decision, 2026-12-06; ADR-0017).
12. First components and order of work:
    - S2CV and autotune_a1 join as the first components, unchanged. Retrained models ship later as new package versions and replace them. Their weights are non-commercial; their distribution form follows ADR-0004 (item 8 and its open questions).
    - Order (owner decision, 2026-12-06): UTAU first, then RVC/SoVITS. DiffSinger comes later, as one more optional backend.
    - The first full slice is: note and lyric editing -> auto-pitch component on autotune_a1 -> UTAU engine with a built-in resampler and a bridge to external resamplers -> mix -> export.
    - The AI chain follows: S2CV, the RVC/SoVITS decoders and the vocoders as components.
    - Zero-shot singing models come later; the interface stays open for them (owner decision, 2026-12-06).
13. Verification: each stage component has contract tests with golden samples made from real assets. Sound quality is judged on whole songs, and stages are not tuned against a single voice model.

## Consequences

- New decoders, vocoders, content models and auto-pitch models arrive as packages. A retrain is a new package version, not an application release.
- Wrong pairings become configuration errors with a reason, instead of strange sound discovered after a render.
- The feed-convention class of bug has one owner per decoder family, the backend component that runs it, and the cover and score paths cannot drift apart.
- Comparing auto-pitch across backends needs no special feature.
- Harder: the port types and the manifest schema must be designed before the first backend ships, and they become a contract that model packages depend on.
- Harder: changing the host's curve renderer changes the sound of existing projects. The renderer is versioned, so its version has to enter the cache key.
- Harder: anything that affects output must be a declared parameter, or the cache key cannot see it. Hidden switches such as v2's environment variables would break caching, so experimental settings become explicit stage parameters.
- Harder: converters for archived upstreams are ours to maintain.
- Risk: upstream contracts move (DiffSinger main changed its duration inputs after v2.5.1). Family adapters need tests per contract version.
- Risk: port types designed only around mel spectrograms would exclude models that emit latents, and the zero-shot interface is supposed to stay open. We watch this by checking port designs against the zero-shot models named above before freezing them.
- Risk: a reference comparison can pass with wrong semantics, as in v2. Adapter tests therefore check semantics (for example the voiced fraction on sung frames), not only equality with a reference dump.
- Risk: non-commercial weights are common in this field (the default NSF-HiFiGAN weights, S2CV, autotune_a1). The three-part licence fields must be shown before use, and how they are distributed is set in ADR-0004 item 8.

## Alternatives considered

- One render function per backend, as in v2. Rejected: every stage change had to be made per backend, and a new backend meant a new copy.
- Pitch predicted inside the content model, as in v1. Rejected: it drifted on long notes, tied pitch quality to the content model and left the predicted curve itself uneditable.
- Compatibility checks at render time. Rejected: v2 checked only part of the vocoder geometry, and its decoder feed mismatch showed up only as wrong sound after a render.
- Model tables compiled into the host, as in v2. Rejected: every retrain became an application release, and editor and model could drift apart.
- One feed convention in the host for all decoders. Rejected: RVC and SoVITS need opposite rest conventions, and a shared convention is what caused the muting bug.
- DiffSinger as the first and main backend, since it leads the ONNX ecosystem. Rejected by the owner's order of work: UTAU first, then RVC/SoVITS; DiffSinger is one more optional backend later.
- Allowing only one auto-pitch output form. Rejected: parametric output keeps notes editable and prevents off-key drift, while curve output admits models that predict curves directly. The interface accepts both.

## Open questions

- The exact list of port types and their units. The research suggests a note score, a phoneme sequence, a pitch curve, expression curves, content features with a feature-space id (not just a dimension), and audio.
- Whether manifests carry a family contract version (for example per DiffSinger release), and how adapters declare which versions they accept.
- When both output forms exist, which one is authoritative for editing; and whether UTAU tracks store auto-pitch as editable note data or apply it only at render time.
- v2 had a large range-extension subsystem for decoders that cannot sing outside their range. Whether it returns as a post-chain component is open; the manifest's per-speaker usable range is the input it would need.
- The default vocoder for the AI chain. This ADR owns the question; ADR-0012 and ADR-0017 point here. The research recommends a permissively licensed default, found or trained later. v2 shipped a default NSF-HiFiGAN (2022.12 generation); the source of those weights is unconfirmed, and they are probably openvpi's non-commercial weights (inferred). If the default is non-commercial, it is linked, not bundled (ADR-0004 item 8).
- Whether a slot may be empty when the previous stage already emits the port the next stage needs. For example, RVC and SoVITS decoders output audio directly; in v2 the vocoder served only SoVITS shallow diffusion and the enhancer, so the vocoder slot is often unused.
- Timing of the DiffSinger/OpenUtau mapping. The research placed package interop in the AI chain phase, but the order of work defers DiffSinger. Whether the .oudep vocoder mapping comes with the AI chain or with the DiffSinger backend is open.
- Whether S2CV speaker and style are exposed per track, given that speaker and language are collinear in its training data.
- Whether dictionaries and G2P live in a shared phonemizer package that models reference by inventory id, or are bundled per model.
- Whether our manifest round-trips with OpenUtau's formats or treats them as import-only.
