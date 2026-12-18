// SPDX-License-Identifier: GPL-3.0-or-later
// ESLint configuration of the Electron shell: the rules that docs/dev/ui-audio-lint.md gives for shell code, built from
// the lists and local rules of ui/lint, and the ban of Electron in src/plain and in the tests. The script
// scripts/check-lint-controls.js shows that each of them fires.
import js from "@eslint/js";
import { defineConfig } from "eslint/config";
import tseslint from "typescript-eslint";
import utai from "../../ui/lint/eslint-plugin.js";
import * as rules from "../../ui/lint/rules.js";

const ELECTRON =
  "Shell lint electron: this code runs in plain Node, where the import would download Electron; use it in src/main.";
/** Electron itself, and our own files that import it. */
const electronPaths = [{ name: "electron", message: ELECTRON }];
const electronPatterns = [
  { group: ["electron/*"], message: ELECTRON },
  { regex: "^(\\.\\./)+(src/)?(main/|preload)", message: ELECTRON },
];
const electronLoads = rules.moduleLoadSelectors(["electron"], ELECTRON);
const imports = rules.restrictedImports({ childProcess: true });

export default defineConfig([
  js.configs.recommended,
  tseslint.configs.recommended,
  {
    files: ["src/**"],
    languageOptions: {
      // checkGlobalObject of no-restricted-globals follows window., self. and globalThis. only if they are known.
      globals: { window: "readonly", self: "readonly", globalThis: "readonly" },
    },
    plugins: { utai },
    rules: {
      // Rule 15 is for pages: the shell is what opens their windows. Rule 16 comes with the shared lists.
      "no-restricted-globals": ["error", rules.restrictedGlobals({ popout: false })],
      "no-restricted-imports": ["error", imports],
      "utai/syntax-base": ["error", ...rules.syntaxBase()],
      "utai/syntax-module-loads": ["error", ...rules.syntaxModuleLoads()],
      "utai/syntax-shell": ["error", ...rules.syntaxShell()],
      "utai/silent-notification": "error",
      "utai/no-notification-sound": "error",
    },
  },
  {
    // ESLint replaces the options of a rule instead of merging them, so these repeat the lists above.
    files: ["src/plain/**"],
    rules: {
      "no-restricted-imports": [
        "error",
        {
          paths: [...imports.paths, ...electronPaths],
          patterns: [...imports.patterns, ...electronPatterns],
        },
      ],
      "utai/syntax-module-loads": ["error", ...rules.syntaxModuleLoads(), ...electronLoads],
    },
  },
  {
    // The unit tests, and the tests with real pipes, which run in plain Node too.
    files: ["tests/*.ts", "tests/pipes/*.ts"],
    plugins: { utai },
    rules: {
      "no-restricted-imports": ["error", { paths: electronPaths, patterns: electronPatterns }],
      "utai/syntax-module-loads": ["error", ...electronLoads],
    },
  },
  {
    files: ["scripts/**"],
    languageOptions: { globals: { console: "readonly", process: "readonly" } },
  },
]);
