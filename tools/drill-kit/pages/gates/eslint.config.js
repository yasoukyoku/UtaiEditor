// SPDX-License-Identifier: GPL-3.0-or-later
// The fixture page keeps the UI lint. It may use a native button, as the test pages of the UI may. What it does against
// the audio rules is switched off at the line that does it, and a comment that switches off nothing is a finding too
// (docs/dev/ui-audio-lint.md, "The test fixture of the shell gates").
import ui from "../../../../ui/eslint.config.js";
import * as rules from "../../../../ui/lint/rules.js";

export default [
  ...ui,
  {
    files: ["**/*.html"],
    rules: { "html/no-restricted-tags": ["error", ...rules.htmlRestrictedTags({ formControls: false })] },
  },
];
