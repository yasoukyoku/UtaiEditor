// SPDX-License-Identifier: GPL-3.0-or-later
// Controls of the lint: a rule that never fires passes every build, so each rule must be seen to fire on code that
// breaks it. Every control file is linted with the configuration of this package as if it lay at another path in it. A
// line marked "@expect <tag> ..." names what must be reported there; any other message, or a missing one, fails the case.
// The files for the rules of docs/dev/ui-audio-lint.md are those of ui/.
import fs from "node:fs";
import path from "node:path";
import { ESLint } from "eslint";

const PACKAGE = path.resolve(import.meta.dirname, "..");
const SHARED = path.resolve(PACKAGE, "../../ui/tests/lint-controls");
const OWN = path.join(PACKAGE, "tests/lint-controls");

const MAIN = "src/main/control.ts";
const PLAIN = "src/plain/control.ts";
const PRELOAD = "src/preload.ts";
const CASES = [
  [SHARED, "rule01-globals.ts", [MAIN, PLAIN, PRELOAD]],
  [SHARED, "rule02-members.ts", [MAIN, PLAIN, PRELOAD]],
  [SHARED, "rule05-strings.ts", [MAIN, PLAIN, PRELOAD]],
  [SHARED, "rule06-imports.ts", [MAIN, PLAIN, PRELOAD]],
  [SHARED, "rule07-updater.ts", [MAIN, PLAIN, PRELOAD]],
  // It imports electron without an expectation, so it also shows that only src/plain refuses that.
  [SHARED, "rule08-shell.ts", [MAIN, PRELOAD]],
  [SHARED, "rule16-storage.ts", [MAIN, PLAIN, PRELOAD]],
  [OWN, "plain-imports.ts", [PLAIN]],
  [OWN, "test-imports.ts", ["tests/control.test.ts", "tests/pipes/control.test.ts"]],
  [OWN, "pipe-imports.ts", ["tests/pipes/control.test.ts"]],
  [OWN, "native-loads.ts", [MAIN, PLAIN, PRELOAD, "tests/control.test.ts", "tests/pipes/control.test.ts"]],
  [OWN, "native-globals.ts", [MAIN, PLAIN, PRELOAD, "tests/control.test.ts", "tests/pipes/control.test.ts"]],
  // The two loaders, each at its own path: their native loads have no expectation, so they show that only these files
  // may load native code, and one other line shows that the rest of the configuration reaches them.
  [OWN, "native-loader.ts", ["src/main/native.ts"]],
  [OWN, "native-pipe-loader.ts", ["tests/pipes/native.ts"]],
];

function expectations(text) {
  return text.split(/\r?\n/).flatMap((line, index) => {
    const tags = /@expect((?:\s+[a-z0-9]+)+)/.exec(line)?.[1].trim().split(/\s+/) ?? [];
    return tags.map((tag) => `${index + 1}: ${tag}`);
  });
}

function reported(message) {
  const tag = /UI lint (rule) (\d+):|Shell lint (electron|native):/.exec(message.message);
  return `${message.line}: ${tag ? tag.slice(1).join("") : `${message.ruleId} ${message.message}`}`;
}

// The entries of `left` that `right` does not have, each counted as often as it occurs.
function without(left, right) {
  const rest = [...right];
  return left.filter((entry) => {
    const at = rest.indexOf(entry);
    if (at >= 0) {
      rest.splice(at, 1);
    }
    return at < 0;
  });
}

const eslint = new ESLint({ cwd: PACKAGE });
let cases = 0;
let failed = 0;
for (const [folder, file, places] of CASES) {
  const text = fs.readFileSync(path.join(folder, file), "utf8");
  const expected = expectations(text);
  for (const place of places) {
    const [result] = await eslint.lintText(text, { filePath: path.join(PACKAGE, place), warnIgnored: true });
    const actual = result.messages.map(reported);
    const problems = [
      ...without(expected, actual).map((entry) => `not reported: line ${entry}`),
      ...without(actual, expected).map((entry) => `not expected: line ${entry}`),
      ...(expected.length === 0 ? ["no line with @expect"] : []),
    ];
    cases += 1;
    failed += problems.length > 0 ? 1 : 0;
    console.log(`${problems.length > 0 ? "FAIL" : "ok  "} ${file} as ${place}`);
    for (const problem of problems) {
      console.log(`  ${problem}`);
    }
  }
}
console.log(`lint controls: ${cases} cases, ${failed} failed`);
process.exitCode = failed > 0 ? 1 : 0;
