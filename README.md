# UtaiEditor

English | [日本語](README.ja.md) | [简体中文](README.zh.md)

UtaiEditor is a singing voice synthesis editor. It is being built for Windows first, with a macOS port kept in mind.

## Status

UtaiEditor is in early development. The architecture decisions are recorded in [docs/adr](docs/adr/). There is nothing to run yet.

## Building

The repository holds an empty skeleton so far. [docs/dev/building.md](docs/dev/building.md) describes the pinned toolchains, the build commands and where build outputs go.

## Planned

- A track view and a piano roll. The piano roll and the node workflow can be detached into their own windows. Layouts and theme colours are customizable.
- UTAU voicebanks first:
  - a built-in resampler;
  - supervised external resamplers and wavtools;
  - UST and USTX import and export.
- AI voice backends as installable components: RVC and So-VITS-SVC next, DiffSinger later.
- Swappable pipeline stages: phonemizer, auto-pitch, content model and vocoder, chosen per track.
- A mixer with insert effects, sends and buses.
- Script plugins in TypeScript, running in a sandbox with the permissions you grant.
- GPU support for NVIDIA, AMD and Intel cards, with CPU fallback. Device choices never fall back silently.
- Portable layout: the application, settings, models and caches live under one folder that you choose.
- Errors and crashes are always reported. A failed render never ends in silence without explanation.
- User interface in Japanese, English and Simplified Chinese.

## Licence

- The application is licensed under the [GNU General Public License v3.0 or later](LICENSE).
- The plugin SDK, protocol definitions and examples will be available under your choice of the [MIT](LICENSES/MIT.txt) or [Apache 2.0](LICENSES/Apache-2.0.txt) licence.

Some models and components that UtaiEditor can use have licences that do not allow redistribution or commercial use. Those components are not bundled. The component manager links to the original source and shows each licence before you download.
