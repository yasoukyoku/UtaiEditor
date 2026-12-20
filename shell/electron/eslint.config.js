// SPDX-License-Identifier: GPL-3.0-or-later
// ESLint configuration of the Electron shell: the rules that docs/dev/ui-audio-lint.md gives for shell code, built from
// the lists and local rules of ui/lint, the ban of Electron in src/plain and in the tests, and the ban of native code but
// in its two loaders. The script scripts/check-lint-controls.js shows that each of them fires.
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
const globals = rules.restrictedGlobals({ popout: false });
const NATIVE =
  "Shell lint native: native code is loaded only by src/main/native.ts, after it has compared the module's hash, and by the loader of the pipe tests, tests/pipes/native.ts.";
/** createRequire, imported, as a member or destructured, also by a computed name, and require() of a .node file, also
 * as a plain template. */
const nativeLoads = [
  { selector: "ImportSpecifier[imported.name='createRequire']", message: NATIVE },
  { selector: "MemberExpression[property.name='createRequire']", message: NATIVE },
  { selector: "MemberExpression[computed=true][property.value='createRequire']", message: NATIVE },
  { selector: "ObjectPattern > Property[key.name='createRequire']", message: NATIVE },
  { selector: "ObjectPattern > Property[computed=true][key.value='createRequire']", message: NATIVE },
  { selector: "CallExpression[callee.name='require'][arguments.0.value=/\\.node$/]", message: NATIVE },
  {
    selector:
      "CallExpression[callee.name='require'][arguments.0.type='TemplateLiteral'][arguments.0.expressions.length=0][arguments.0.quasis.0.value.cooked=/\\.node$/]",
    message: NATIVE,
  },
];
/** The free require and module of CommonJS, through which any file loads under any name: module.require,
 * require.call or an alias. No-restricted-globals follows the scope, so a local name such as a test's `module` is not
 * one of them. */
const nativeGlobals = [
  { name: "require", message: NATIVE },
  { name: "module", message: NATIVE },
];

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
      "no-restricted-globals": ["error", globals],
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
    // Native code: process.dlopen (as any member .dlopen, or destructured) and the ways of require() to a .node file.
    // tests/lint-controls is linted at these paths by scripts/check-lint-controls.js, not here.
    files: ["src/**", "tests/*.ts", "tests/pipes/*.ts"],
    ignores: ["src/main/native.ts", "tests/pipes/native.ts"],
    rules: {
      "no-restricted-properties": ["error", { property: "dlopen", message: NATIVE }],
      "no-restricted-syntax": ["error", ...nativeLoads],
    },
  },
  {
    // The free require and module, but in the two loaders. ESLint replaces the options of a rule instead of merging
    // them, so src keeps its list of globals and adds these two.
    files: ["src/**"],
    ignores: ["src/main/native.ts"],
    rules: {
      "no-restricted-globals": ["error", { ...globals, globals: [...globals.globals, ...nativeGlobals] }],
    },
  },
  {
    files: ["tests/*.ts", "tests/pipes/*.ts"],
    ignores: ["tests/pipes/native.ts"],
    rules: { "no-restricted-globals": ["error", ...nativeGlobals] },
  },
  {
    files: ["scripts/**"],
    languageOptions: { globals: { console: "readonly", process: "readonly" } },
  },
]);
