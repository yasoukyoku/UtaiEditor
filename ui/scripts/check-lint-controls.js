// SPDX-License-Identifier: GPL-3.0-or-later
// Positive and negative controls of the UI lint (docs/dev/ui-audio-lint.md; ADR-0023 item 3). A lint rule that
// never fires passes every build, so each rule must be shown to fire on code that breaks it, for the right reason
// and on the right line, and to stay quiet where it must not apply. Usage:
//
//   node scripts/check-lint-controls.js --scratch <folder>
//
// The build-output controls of rule 10 write into a new subfolder (lint-controls-XXXXXX) that the script creates in
// the scratch folder and removes when every case passes; it is kept for inspection when a case fails. The script
// never clears the scratch folder itself, and refuses one that lies inside the UI package or contains it, and the
// root of a drive or network share (tools/ci/run_ui.py passes a folder of its work folder).
// Groups of cases:
//   1. tests/lint-controls/manifest.json: each control file is linted under a virtual path with ESLint or
//      Stylelint and this package's configuration. Lines marked "@expect <tag> ..." name the rule tags that must be
//      reported on that line ("rule1" ... "rule17", "form", "colour", "cssvar", "dupattr" for a repeated HTML
//      attribute, and "undef" for ESLint's no-undef). Every other message fails the case, including parse errors and messages of other rules.
//   2. Coverage: every source file and page of the package, outside node_modules, dist, tests and the tooling listed
//      below (the same list as TOOLING in eslint.config.js, kept here so that a folder exempted only there fails),
//      gets the UI rules; one that ESLint ignores fails. The scratch-folder guard refuses what it must.
//   3. Token sources: the real generated style sheets fail the colour rule when they are not token sources.
//   4. The rule lists of docs/dev/ui-audio-lint.md equal the lists in lint/.
//   5. Rule 10: the output scan on prepared folders, and real builds with this package's Vite configuration.
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { ESLint } from "eslint";
import stylelint from "stylelint";
import { build } from "vite";
import { MEDIA_EXTENSIONS, scanOutputFolder } from "../lint/bundle-scan.js";
import * as rules from "../lint/rules.js";

const UI = path.resolve(fileURLToPath(new URL("..", import.meta.url)));
const CONTROLS = path.join(UI, "tests", "lint-controls");
const DOC = path.resolve(UI, "..", "docs", "dev", "ui-audio-lint.md");
const KIT = path.resolve(UI, "..", "docs", "design", "mockups", "kit.css");
const TOKENS = path.join(UI, "src", "generated", "tokens.css");
const STYLELINT_CONFIG = path.join(UI, "stylelint.config.js");
const CODE = /\.(?:ts|tsx|mts|cts|js|jsx|mjs|cjs)$/;

const failures = [];
let cases = 0;
function caseResult(name, problems) {
  cases += 1;
  if (problems.length > 0) {
    failures.push(name);
    console.log(`FAIL ${name}`);
    for (const problem of problems) {
      console.log(`  ${problem}`);
    }
  } else {
    console.log(`ok   ${name}`);
  }
}

// Whether `child` is `parent` or lies inside it.
function within(child, parent) {
  const relative = path.relative(parent, child);
  return relative === "" || (relative !== ".." && !relative.startsWith(`..${path.sep}`) && !path.isAbsolute(relative));
}

// Why a folder may not serve as the scratch folder, or null when it may.
function scratchRefusal(folder) {
  if (within(folder, UI) || within(UI, folder)) {
    return "the scratch folder must lie outside the UI package and must not contain it";
  }
  if (path.parse(folder).root === folder) {
    return "the scratch folder must not be the root of a drive or network share";
  }
  return null;
}

function scratchFolder() {
  const index = process.argv.indexOf("--scratch");
  const value = index >= 0 ? process.argv[index + 1] : undefined;
  if (value == null) {
    throw new Error("--scratch <folder> is required; the rule 10 controls write builds there");
  }
  const folder = path.resolve(value);
  const refusal = scratchRefusal(folder);
  if (refusal != null) {
    throw new Error(refusal);
  }
  fs.mkdirSync(folder, { recursive: true });
  return fs.mkdtempSync(path.join(folder, "lint-controls-"));
}

const TAG = /UI lint (?:rule (\d+)|(form controls)|(colour literals)|(CSS variables)):/;
// Rules of other packages whose messages carry no tag.
const RULE_TAGS = { "html/no-duplicate-attrs": "dupattr", "no-undef": "undef" };
function tagOf(text) {
  const match = TAG.exec(text);
  if (match == null) {
    return null;
  }
  return match[1] != null ? `rule${match[1]}` : match[2] ? "form" : match[3] ? "colour" : "cssvar";
}

function expectations(text) {
  const expected = [];
  text.split(/\r?\n/).forEach((line, index) => {
    const match = /@expect((?:\s+[a-z0-9]+)+)/.exec(line);
    if (match) {
      for (const tag of match[1].trim().split(/\s+/)) {
        expected.push(`${index + 1}:${tag}`);
      }
    }
  });
  return expected;
}

// Multiset difference of "line:tag" entries, as readable problems.
function compare(expected, actual) {
  const count = (list) => list.reduce((map, item) => map.set(item, (map.get(item) ?? 0) + 1), new Map());
  const want = count(expected);
  const got = count(actual.map((item) => item.key));
  const problems = [];
  for (const [key, n] of want) {
    const m = got.get(key) ?? 0;
    if (m < n) {
      problems.push(`line ${key.replace(":", ": expected ")} ${n} time(s), reported ${m}`);
    }
  }
  for (const item of actual) {
    const n = want.get(item.key) ?? 0;
    const m = got.get(item.key);
    if (m > n) {
      problems.push(`line ${item.line}: unexpected ${item.key.split(":")[1]}: ${item.text}`);
      got.set(item.key, m - 1);
    }
  }
  return problems;
}

async function lintCase(eslint, entry, text) {
  const target = path.join(UI, entry.as);
  if (entry.file.endsWith(".css")) {
    const { results } = await stylelint.lint({ code: text, codeFilename: target, configFile: STYLELINT_CONFIG });
    const result = results[0];
    if (result == null || result.ignored) {
      return [{ key: "0:ignored", line: 0, text: "the file was ignored" }];
    }
    return [
      ...result.warnings.map((w) => ({ key: `${w.line}:${tagOf(w.text) ?? `other(${w.rule})`}`, line: w.line, text: w.text })),
      ...(result.invalidOptionWarnings ?? []).map((w) => ({ key: "0:config", line: 0, text: w.text })),
    ];
  }
  const [result] = await eslint.lintText(text, { filePath: target, warnIgnored: true });
  return result.messages.map((m) => ({
    key: `${m.line}:${m.ruleId == null ? "fatal" : (tagOf(m.message) ?? RULE_TAGS[m.ruleId] ?? `other(${m.ruleId})`)}`,
    line: m.line,
    text: m.message,
  }));
}

async function manifestCases(eslint) {
  const manifest = JSON.parse(fs.readFileSync(path.join(CONTROLS, "manifest.json"), "utf8"));
  const used = new Set();
  for (const entry of manifest.cases) {
    used.add(entry.file);
    const text = fs.readFileSync(path.join(CONTROLS, entry.file), "utf8");
    const expected = entry.none ? [] : expectations(text);
    const problems = [];
    if (!entry.none && expected.length === 0) {
      problems.push("a positive control without any @expect line proves nothing");
    }
    problems.push(...compare(expected, await lintCase(eslint, entry, text)));
    caseResult(`control ${entry.file} as ${entry.as}${entry.none ? " (no rule applies)" : ""}`, problems);
  }
  const unused = fs.readdirSync(CONTROLS).filter((name) => name !== "manifest.json" && !used.has(name));
  caseResult("every control file is in the manifest", unused.map((name) => `${name} is not used`));
}

function walk(folder, skip, out = []) {
  for (const entry of fs.readdirSync(folder, { withFileTypes: true })) {
    const full = path.join(folder, entry.name);
    if (skip(full)) {
      continue;
    }
    if (entry.isDirectory()) {
      walk(full, skip, out);
    } else {
      out.push(full);
    }
  }
  return out;
}

// Folders of the package whose files are not UI code, and the build and lint tooling.
const NOT_UI = new Set(["node_modules", "dist", "tests"]);
const TOOLING = ["eslint.config.js", "stylelint.config.js", "vite.config.ts", "lint/**", "scripts/**", "tests/**"];

async function coverage(eslint) {
  // Every page and source file of the package except the folders above and the tooling.
  const relativeOf = (file) => path.relative(UI, file).split(path.sep).join("/");
  const skip = (full) => {
    const relative = relativeOf(full);
    return NOT_UI.has(relative) || TOOLING.some((pattern) => path.matchesGlob(relative, pattern));
  };
  const files = walk(UI, skip).filter((file) => CODE.test(file) || file.endsWith(".html"));
  const pages = files.filter((file) => file.endsWith(".html"));
  const sources = files.filter((file) => !file.endsWith(".html"));
  const problems = [];
  const on = (config, name) => {
    const setting = config.rules?.[name];
    const level = Array.isArray(setting) ? setting[0] : setting;
    return level === 2 || level === "error";
  };
  for (const file of files) {
    const relative = relativeOf(file);
    if (await eslint.isPathIgnored(file)) {
      problems.push(`${relative} is ignored by ESLint`);
      continue;
    }
    const config = await eslint.calculateConfigForFile(file);
    const generated = relative.startsWith("src/generated/");
    const needed = file.endsWith(".html")
      ? ["html/no-restricted-tags", "html/no-restricted-attrs", "html/no-restricted-attr-values", "html/no-duplicate-attrs"]
      : ["no-restricted-globals", "no-restricted-imports", "utai/syntax-base", "utai/syntax-module-loads",
          "utai/syntax-popout", "utai/ime-safe-enter", "utai/silent-notification", "utai/no-notification-sound",
          "utai/worker-form", "utai/css-variable-defined", ...(generated ? [] : ["utai/colour-literals"])];
    for (const name of needed) {
      if (!on(config, name)) {
        problems.push(`${relative}: ${name} is not on`);
      }
    }
  }
  if (pages.length === 0 || sources.length === 0) {
    problems.push(`found ${pages.length} pages and ${sources.length} sources; expected some of each`);
  }
  caseResult(`coverage: ${pages.length} pages and ${sources.length} source files get the UI rules`, problems);
}

async function tokenSources() {
  const lint = async (code, codeFilename) =>
    (await stylelint.lint({ code, codeFilename, configFile: STYLELINT_CONFIG })).results[0].warnings;
  const colourDefinitions = (text) =>
    text.split(/\r?\n/).filter((line) => /^\s*--[\w-]+\s*:/.test(line) && /#[0-9a-fA-F]{3,8}\b|\b(?:rgba?|hsla?|oklch|oklab)\(/.test(line)).length;
  for (const [label, file] of [["src/generated/tokens.css", TOKENS], ["docs/design/mockups/kit.css", KIT]]) {
    const problems = [];
    if (!fs.existsSync(file)) {
      caseResult(`token source ${label}`, [`${label} is missing`]);
      continue;
    }
    const text = fs.readFileSync(file, "utf8");
    const own = await lint(text, file);
    if (own.length > 0) {
      problems.push(`under its own name: ${own.length} messages, first: ${own[0].text}`);
    }
    const definitions = colourDefinitions(text);
    const moved = await lint(text, path.join(UI, "src", "controls", "not-a-token-source.css"));
    const colours = moved.filter((w) => tagOf(w.text) === "colour").length;
    if (definitions < 20 || colours < definitions) {
      problems.push(`under another name: ${colours} colour findings for ${definitions} colour definitions`);
    }
    if (file === TOKENS) {
      const headless = text.replace(/^\/\*[\s\S]*?\*\/\s*/, "");
      const header = (await lint(headless, file)).filter((w) => /generator header/.test(w.text)).length;
      if (header !== 1) {
        problems.push(`without its generator header: ${header} header findings, expected 1`);
      }
    }
    caseResult(`token source ${label}: passes as a token source, fails as any other file`, problems);
  }
}

function docLists() {
  if (!fs.existsSync(DOC)) {
    caseResult("documentation lists", ["docs/dev/ui-audio-lint.md is missing"]);
    return;
  }
  const doc = fs.readFileSync(DOC, "utf8");
  const section = (n) => {
    const match = new RegExp(`^### ${n}\\. [\\s\\S]*?(?=^### |^## )`, "m").exec(doc);
    return match ? match[0] : "";
  };
  const ticks = (text) => [...text.matchAll(/`([^`]+)`/g)].map((m) => m[1]);
  const same = (label, documented, implemented) => {
    const a = [...new Set(documented)].sort();
    const b = [...new Set(implemented)].sort();
    const missing = b.filter((x) => !a.includes(x));
    const extra = a.filter((x) => !b.includes(x));
    const problems = [];
    if (a.length === 0) {
      problems.push("the list was not found in the document");
    }
    if (missing.length) problems.push(`in lint/ but not in the document: ${missing.join(", ")}`);
    if (extra.length) problems.push(`in the document but not in lint/: ${extra.join(", ")}`);
    caseResult(`documentation list: ${label} (${a.length} entries)`, problems);
  };
  const one = section(1);
  same("rule 1 globals", ticks(/Names: (.*)$/m.exec(one)?.[1] ?? ""), rules.MEDIA_GLOBALS);
  const two = section(2);
  same("rule 2 members", (/MemberExpression\[property\.name=\/\^\(([^)]+)\)\$\/\]/.exec(two)?.[1] ?? "").split("|").filter(Boolean),
    rules.MEDIA_MEMBERS);
  same("rule 2 media tags", (/arguments\.0\.value=\/\^\(([^)]+)\)\$\/i/.exec(two)?.[1] ?? "").split("|").filter(Boolean),
    rules.MEDIA_TAGS);
  const six = section(6);
  same("rule 6 packages", ticks(/\(paths and patterns\): (.*?)\. Also/.exec(six)?.[1] ?? ""),
    [...rules.AUDIO_PACKAGES, ...rules.AUDIO_PACKAGE_PATTERNS]);
  same("rule 6 file access", ticks(/Also (.*?) everywhere/.exec(six)?.[1] ?? ""), rules.FILE_ACCESS_PACKAGES);
  const ten = section(10);
  same("rule 10 extensions", (/\.\((wav\|[a-z0-9|]+)\)/.exec(ten)?.[1] ?? "").split("|"), MEDIA_EXTENSIONS);
  const sixteen = section(16);
  same("rule 16 storage globals", ticks(/ban (.*?) in UI code/.exec(sixteen)?.[1] ?? "").filter((x) => !x.includes(".")),
    rules.STORAGE_GLOBALS);
}

// A minimal 8-bit mono WAV file with eight samples.
function tinyWav() {
  const samples = Buffer.alloc(8, 128);
  const header = Buffer.alloc(44);
  header.write("RIFF", 0, "ascii");
  header.writeUInt32LE(36 + samples.length, 4);
  header.write("WAVEfmt ", 8, "ascii");
  header.writeUInt32LE(16, 16);
  header.writeUInt16LE(1, 20);
  header.writeUInt16LE(1, 22);
  header.writeUInt32LE(8000, 24);
  header.writeUInt32LE(8000, 28);
  header.writeUInt16LE(1, 32);
  header.writeUInt16LE(8, 34);
  header.write("data", 36, "ascii");
  header.writeUInt32LE(samples.length, 40);
  return Buffer.concat([header, samples]);
}

function writeFiles(root, files) {
  for (const [name, content] of Object.entries(files)) {
    const full = path.join(root, name);
    fs.mkdirSync(path.dirname(full), { recursive: true });
    fs.writeFileSync(full, content);
  }
  return root;
}

async function outputScan(scratch) {
  const folders = path.join(scratch, "scan");
  const scanCases = [
    ["a media file in a nested folder, upper-case extension", { "assets/deep/song.MP3": "" }, ["assets/deep/song.MP3: media file"]],
    ["an inlined audio data URL", { "assets/index.js": 'const a="data:audio/wav;base64,UklGR";' }, ["data:audio/"]],
    ["a percent-encoded video data URL", { "index.html": "<a href='data%3Avideo%2Fmp4,x'>" }, ["data%3Avideo%2F"]],
    ["an Ogg data URL", { "a.js": "x='data:application/ogg;base64,T2dn'" }, ["data:application/ogg"]],
    ["a clean output", { "index.html": "<p>", "a.js": "x='data:image/png;base64,iVBOR'", "b.css": "a{}" }, []],
  ];
  for (const [index, [label, files, wanted]] of scanCases.entries()) {
    const folder = writeFiles(path.join(folders, `case-${index}`), files);
    const findings = scanOutputFolder(folder);
    const problems = [];
    if (findings.length !== wanted.length) {
      problems.push(`${findings.length} findings, expected ${wanted.length}: ${findings.join("; ")}`);
    }
    wanted.forEach((text, i) => {
      if (!findings[i]?.includes(text)) {
        problems.push(`finding ${i + 1} should mention ${text}`);
      }
    });
    caseResult(`rule 10 output scan: ${label}`, problems);
  }
  const missing = scanOutputFolder(path.join(folders, "does-not-exist"));
  caseResult("rule 10 output scan: a missing folder is a finding", missing.length === 1 ? [] : ["no finding"]);
}

async function viteBuilds(scratch) {
  const page = '<!doctype html>\n<html lang="en"><head><title>c</title></head><body><script type="module" src="/main.js"></script></body></html>\n';
  const projects = [
    ["a media file in public/", { "index.html": page, "main.js": "document.title = 'c';\n", "public/x.wav": tinyWav() }, "x.wav"],
    // The configuration inlines no asset by itself (assetsInlineLimit 0); ?inline still does.
    ["an audio import inlined as a data URL",
      { "index.html": page, "main.js": "import tone from './tone.wav?inline';\ndocument.title = tone;\n", "tone.wav": tinyWav() }, "data:audio/"],
    ["a clean project", { "index.html": page, "main.js": "document.title = 'c';\n" }, null],
  ];
  for (const [index, [label, files, wanted]] of projects.entries()) {
    const root = writeFiles(path.join(scratch, "builds", `project-${index}`), files);
    const outDir = path.join(scratch, "builds", `dist-${index}`);
    let error = null;
    try {
      await build({
        root,
        configFile: path.join(UI, "vite.config.ts"),
        logLevel: "silent",
        build: { outDir, emptyOutDir: true },
      });
    } catch (caught) {
      error = caught;
    }
    const problems = [];
    const message = String(error?.message ?? error ?? "");
    if (wanted == null) {
      if (error != null) problems.push(`the build failed: ${message.split("\n")[0]}`);
      if (!fs.existsSync(path.join(outDir, "index.html"))) problems.push("no index.html in the output");
    } else if (error == null) {
      problems.push("the build passed");
    } else if (!message.includes("UI lint rule 10") || !message.includes(wanted)) {
      problems.push(`failed for another reason: ${message.split("\n").slice(0, 3).join(" | ")}`);
    }
    caseResult(`rule 10 Vite build: ${label} ${wanted == null ? "passes" : "fails"}`, problems);
  }
}

// The guard refuses a drive or share root, the package and folders inside or above it, and accepts a folder beside
// it. Checked on paths only; nothing is created. The root of the package's own drive also contains the package, so
// on Windows the root check is reached through another drive letter and a network share.
function scratchGuard() {
  const problems = [];
  const folders = [
    [path.parse(UI).root, true],
    [UI, true],
    [path.join(UI, "src"), true],
    [path.dirname(UI), true],
    [path.join(path.dirname(UI), "lint-scratch"), false],
  ];
  if (process.platform === "win32") {
    const drive = path.parse(UI).root[0].toUpperCase() === "Z" ? "Y" : "Z";
    folders.push([`${drive}:\\`, true], ["\\\\server\\share\\", true], [`${drive}:\\scratch`, false]);
  }
  for (const [folder, refused] of folders) {
    if ((scratchRefusal(folder) != null) !== refused) {
      problems.push(`${folder}: ${refused ? "accepted" : "refused"}`);
    }
  }
  caseResult("the scratch-folder guard", problems);
}

async function main() {
  const scratch = scratchFolder();
  const eslint = new ESLint({ cwd: UI });
  scratchGuard();
  await manifestCases(eslint);
  await coverage(eslint);
  await tokenSources();
  docLists();
  await outputScan(scratch);
  await viteBuilds(scratch);
  console.log(`lint controls: ${cases} cases, ${failures.length} failed`);
  if (failures.length === 0) {
    fs.rmSync(scratch, { recursive: true, force: true });
  } else {
    console.log(`the build-output controls are kept in ${scratch}`);
  }
  process.exitCode = failures.length > 0 ? 1 : 0;
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 2;
});
