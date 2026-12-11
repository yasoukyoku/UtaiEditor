// SPDX-License-Identifier: GPL-3.0-or-later
// Stylelint configuration of the UI: colour literals only in the token source, defined CSS variables only
// (ADR-0023 item 3), and no media files in styles (docs/dev/ui-audio-lint.md rule 10). Run it with --config, because
// the design kit's kit.css, a second token source that is linted with the UI style sheets, lies outside this folder.
import { fileURLToPath } from "node:url";
import { MEDIA_EXTENSIONS } from "./lint/bundle-scan.js";

const here = (relative) => fileURLToPath(new URL(relative, import.meta.url));

// The generated token sources. Each must start with its generator header; see lint/stylelint-plugin.js.
const UI_TOKENS = here("./src/generated/tokens.css");
const DESIGN_KIT = here("../docs/design/mockups/kit.css");

const MEDIA = MEDIA_EXTENSIONS.join("|");

export default {
  plugins: ["./lint/stylelint-plugin.js"],
  // The controls are linted one by one by scripts/check-lint-controls.js, with the case's own expectation.
  ignoreFiles: ["tests/lint-controls/**"],
  rules: {
    "color-named": ["never", { message: "UI lint colour literals: named colours are colour literals outside the token source (ADR-0023 item 3)." }],
    "utai/colour-literal-outside-token-source": [true, { tokenSources: [UI_TOKENS, DESIGN_KIT] }],
    "utai/custom-property-defined": [true, { tokenSources: [UI_TOKENS] }],
    "declaration-property-value-disallowed-list": [
      { "/.*/": [`/url\\([^)]*\\.(${MEDIA})\\b/i`] },
      { message: "UI lint rule 10: media files are banned in UI styles (ADR-0008)." },
    ],
  },
};
