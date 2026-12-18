// SPDX-License-Identifier: GPL-3.0-or-later
// ESLint configuration of the UI: the rules of docs/dev/ui-audio-lint.md and the form-control and colour-literal
// rules of ADR-0023 item 3. The rule data is in lint/rules.js and the local rules in lint/eslint-plugin.js.
// The positive controls in tests/lint-controls are linted by scripts/check-lint-controls.js, under the file paths
// that its manifest names, against this same configuration.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import js from "@eslint/js";
import html from "@html-eslint/eslint-plugin";
import { defineConfig, globalIgnores } from "eslint/config";
import tseslint from "typescript-eslint";
import utai from "./lint/eslint-plugin.js";
import * as rules from "./lint/rules.js";

const CODE = ["**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}"];
// Build and lint tooling and Node tests: the general rules only. The UI rules do not apply to them.
// scripts/check-lint-controls.js keeps the same list for its coverage case; a folder added only here fails it.
const TOOLING = ["eslint.config.js", "stylelint.config.js", "vite.config.ts", "lint/**", "scripts/**", "tests/**"];
// Rule 3: the modules that draw the playhead, meters or audition state.
const CLOCK = ["**/{transport,playhead,timeline,audition,meter}/**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}"];
// Shell TS (preload and main process). The Electron shell is linted in its own package; only the positive controls are
// linted under this path here.
const SHELL = ["**/shell/**/*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}"];
const GENERATED = ["src/generated/**"];

// Shared configurations apply to the code files; an entry that names its own files keeps them (typescript-eslint's
// override that turns off no-undef and similar rules applies to TypeScript files only).
const scoped = (configs) => configs.map((config) => ({ ...config, files: config.files ?? CODE }));

// Custom properties that script strings may read with var(): those the style sheets under src/ define (the generated
// token source among them), as declarations or with @property. A missing src/ defines none, so every var() fails.
function styleSheetVariables() {
  const src = path.join(path.dirname(fileURLToPath(import.meta.url)), "src");
  const names = new Set();
  const visit = (folder) => {
    for (const entry of fs.existsSync(folder) ? fs.readdirSync(folder, { withFileTypes: true }) : []) {
      const full = path.join(folder, entry.name);
      if (entry.isDirectory()) {
        visit(full);
      } else if (entry.name.endsWith(".css")) {
        const text = fs.readFileSync(full, "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
        for (const match of text.matchAll(/(--[A-Za-z0-9_-]+)\s*:|@property\s+(--[A-Za-z0-9_-]+)/g)) {
          names.add(match[1] ?? match[2]);
        }
      }
    }
  };
  visit(src);
  return [...names].sort();
}

export default defineConfig([
  globalIgnores(["dist/**", "node_modules/**", "tests/lint-controls/**"]),
  scoped([js.configs.recommended]),
  scoped(tseslint.configs.recommended),
  {
    files: CODE,
    ignores: TOOLING,
    languageOptions: {
      // Declared so that checkGlobalObject of no-restricted-globals follows window., self. and globalThis.
      // accesses: it only follows references of these names when they are known globals.
      globals: { window: "readonly", self: "readonly", globalThis: "readonly", document: "readonly" },
    },
    plugins: { utai },
    rules: {
      "no-restricted-globals": ["error", rules.restrictedGlobals()],
      "no-restricted-imports": ["error", rules.restrictedImports()],
      "utai/syntax-base": ["error", ...rules.syntaxBase()],
      "utai/syntax-module-loads": ["error", ...rules.syntaxModuleLoads()],
      "utai/syntax-popout": ["error", ...rules.syntaxPopout()],
      "utai/syntax-form-controls": ["error", ...rules.syntaxFormControls()],
      "utai/colour-literals": ["error", rules.colourLiteralOptions()],
      "utai/css-variable-defined": ["error", { defined: styleSheetVariables() }],
      "utai/ime-safe-enter": "error",
      "utai/worker-form": "error",
      // Rule 8 for notifications: the web Notification API and the Tauri notification plugin are called from UI
      // code, and both can play the system's notification sound.
      "utai/silent-notification": "error",
      "utai/no-notification-sound": "error",
    },
  },
  {
    files: CLOCK,
    ignores: [...TOOLING, ...rules.CLOCK_READER, ...rules.CLOCK_SLAVE],
    rules: { "utai/syntax-clock": ["error", ...rules.syntaxClock()] },
  },
  // The ClockSlave keeps the performance.now and Date.now bans; only currentTime and playbackRate are allowed there.
  rules.CLOCK_SLAVE.length > 0
    ? { files: rules.CLOCK_SLAVE, rules: { "utai/syntax-clock": ["error", ...rules.syntaxClock({ media: false })] } }
    : {},
  {
    files: SHELL,
    ignores: TOOLING,
    rules: {
      "no-restricted-imports": ["error", rules.restrictedImports({ childProcess: true })],
      "utai/syntax-shell": ["error", ...rules.syntaxShell()],
    },
  },
  {
    files: [...rules.CONTROL_KIT, ...rules.FORM_CONTROL_ALLOWED],
    ignores: TOOLING,
    rules: { "utai/syntax-form-controls": "off" },
  },
  {
    // Generated files keep every audio rule. Their generators' own checks cover their shape: the protocol generator
    // writes an empty interface for a message without fields.
    files: GENERATED,
    rules: { "utai/colour-literals": "off", "@typescript-eslint/no-empty-object-type": "off" },
  },
  // Reviewed exemptions; each list in lint/rules.js is empty until the module it names exists. A settings module
  // inside the shell would also need the child_process ban of the shell group here.
  rules.POPOUT_ALLOWED.length > 0
    ? {
        files: rules.POPOUT_ALLOWED,
        rules: {
          "no-restricted-globals": ["error", rules.restrictedGlobals({ popout: false })],
          "utai/syntax-popout": "off",
        },
      }
    : {},
  rules.FILE_ACCESS_ALLOWED.length > 0
    ? {
        files: rules.FILE_ACCESS_ALLOWED,
        rules: {
          "no-restricted-imports": ["error", rules.restrictedImports({ fileAccess: false })],
          "utai/syntax-module-loads": ["error", ...rules.syntaxModuleLoads({ fileAccess: false })],
        },
      }
    : {},
  {
    // Rule 9, the frame and shadow-root part of rule 11, the form-control rule and colour literals in HTML. Browsers
    // use the first of repeated attributes, which the CSP and tripwire checks read the same way; repeated attributes
    // are rejected.
    files: ["**/*.html"],
    plugins: { html },
    language: "html/html",
    rules: {
      "html/no-restricted-tags": ["error", ...rules.htmlRestrictedTags()],
      "html/no-restricted-attrs": ["error", ...rules.htmlRestrictedAttrs()],
      "html/no-restricted-attr-values": ["error", ...rules.htmlColourValues()],
      "html/no-duplicate-attrs": "error",
    },
  },
  {
    // The form-control exemption for pages: a page under the control kit or an allowed path ([folder, pages] pairs
    // match a file only when it matches both).
    files: [...rules.CONTROL_KIT, ...rules.FORM_CONTROL_ALLOWED].map((pattern) => [pattern, "**/*.html"]),
    rules: { "html/no-restricted-tags": ["error", ...rules.htmlRestrictedTags({ formControls: false })] },
  },
  {
    files: TOOLING,
    languageOptions: {
      globals: {
        process: "readonly",
        console: "readonly",
        URL: "readonly",
        Buffer: "readonly",
        setTimeout: "readonly",
        clearTimeout: "readonly",
        TextEncoder: "readonly",
        TextDecoder: "readonly",
      },
    },
  },
]);
