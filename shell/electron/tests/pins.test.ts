// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import {
  checkAppRoot,
  checkArguments,
  checkEnvironment,
  checkModule,
  checkModuleExports,
  judge,
  MODULE,
  moduleRefusal,
  windowRefusal,
} from "../src/plain/pins.ts";
import type { Engine, Refusal } from "../src/plain/pins.ts";
import { project } from "../../../ui/src/generated/protocol/runtime.ts";

const VERSION = "45.6.1";
const DRIVE = "X:";
const ROOT = `${DRIVE}\\a b (c)\\\u{6b4c}\u{58f0}`;
const ENGINE: Engine = {
  version: VERSION,
  userDataFolder: `${ROOT}\\webview\\electron-45`,
  crashFolder: `${ROOT}\\webview\\electron-45\\Crashpad`,
};

/** The failed check and the detail of a refusal that the guardian sees as a pin refusal. */
function pin(refusal: Refusal | null): [check: unknown, detail: string] {
  assert.ok(refusal);
  assert.equal(refusal.error.code, "SHELL_PIN_CHECK_FAILED");
  assert.equal(refusal.exitCode, 0x20550001);
  return [refusal.error.params.check, refusal.error.englishDetail];
}

test("the bundled engine passes and the report names what was loaded", () => {
  const { report, refusal } = judge(ENGINE, VERSION, ROOT);
  assert.equal(refusal, null);
  assert.deepEqual(report, {
    engine: "electron",
    loadedVersion: VERSION,
    bundledVersion: VERSION,
    crashDumpFolder: ENGINE.crashFolder,
    userDataFolder: ENGINE.userDataFolder,
    expectedUserDataFolder: ENGINE.userDataFolder,
    policies: [],
    ok: true,
  });
  assert.deepEqual(project("PinCheck", report), report);
});

test("each difference from the bundled engine is refused", () => {
  const cases: [check: string, change: Partial<Engine>, detail: string][] = [
    ["version", { version: "45.6.0" }, "version 45.6.0 is loaded, not 45.6.1"],
    ["version", { version: "46.6.1" }, "version 46.6.1 is loaded, not 45.6.1"],
    [
      "userDataFolder",
      { userDataFolder: `${DRIVE}\\webview\\electron-45`, crashFolder: `${DRIVE}\\dumps` },
      `the engine uses ${DRIVE}\\webview\\electron-45`,
    ],
    [
      "userDataFolder",
      { userDataFolder: `${ENGINE.userDataFolder}1` },
      `the engine uses ${ROOT}\\webview\\electron-451`,
    ],
    ["userDataFolder", { userDataFolder: `${ROOT}\\webview\\45` }, `the engine uses ${ROOT}\\webview\\45`],
    ["userDataFolder", { userDataFolder: "" }, "the engine uses "],
  ];
  for (const [check, change, detail] of cases) {
    const engine = { ...ENGINE, ...change };
    const { report, refusal } = judge(engine, VERSION, ROOT);
    assert.deepEqual(pin(refusal), [check, detail]);
    assert.deepEqual([report.loadedVersion, report.bundledVersion], [engine.version, VERSION]);
    assert.deepEqual([report.userDataFolder, report.crashDumpFolder], [engine.userDataFolder, engine.crashFolder]);
    assert.equal(report.expectedUserDataFolder, ENGINE.userDataFolder);
    assert.equal(report.ok, false);
    assert.deepEqual(report.error, refusal?.error);
    assert.deepEqual(project("PinCheck", report), report);
  }
});

test("the user data folder is compared as Windows does it", () => {
  for (const same of [
    `${ROOT}\\WebView\\Electron-45`,
    `${ROOT.toLowerCase()}/webview/electron-45`,
    `${ROOT}\\app\\..\\webview\\electron-45`,
  ]) {
    assert.equal(judge({ ...ENGINE, userDataFolder: same }, VERSION, `${ROOT}\\`).refusal, null, same);
  }
});

test("the environment must name the bundled runtime and nothing else", () => {
  const own = {
    PATH: "x",
    UTAI_RUN_ID: "x",
    // Set by the guardian for every shell; Electron does not read it.
    WEBVIEW2_BROWSER_EXECUTABLE_FOLDER: "x",
    NODE: "x",
    MY_NODE_OPTIONS: "x",
    TZDIR: "x",
  };
  assert.equal(checkEnvironment(own), null);
  for (const name of [
    "ELECTRON_RUN_AS_NODE",
    "ELECTRON_DISABLE_SANDBOX",
    "NODE_OPTIONS",
    "NODE_REPL_EXTERNAL_MODULE",
    "CHROME_CRASHPAD_PIPE_NAME",
    "GOOGLE_API_KEY",
    "BREAKPAD_DUMP_LOCATION",
    "SSLKEYLOGFILE",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "OPENSSL_CONF",
    "UV_THREADPOOL_SIZE",
    "TZ",
  ]) {
    // Windows compares variable names without case, and a variable without a value is set as well.
    for (const spelling of [name, name.toLowerCase()]) {
      assert.deepEqual(pin(checkEnvironment({ ...own, [spelling]: "" })), ["environment", `${name} is set`]);
    }
  }
});

test("only the arguments of the launch plan pass", () => {
  const folder = "--user-data-dir=webview/electron-45";
  // The shell turns on the pages' accessibility tree itself; the switch would lock the engine's mode, with a value or
  // without one, in a test plan as well.
  const accessibility = "--force-renderer-accessibility=complete";
  assert.equal(checkArguments([folder], VERSION), null);
  for (const refused of [
    [],
    [folder, accessibility],
    [folder, "--force-renderer-accessibility"],
    [folder, "--force-renderer-accessibility=basic"],
    [accessibility],
    [accessibility, folder],
    [folder, folder],
    [folder, accessibility, accessibility],
    [folder, "--no-sandbox"],
    [folder, "--remote-debugging-port=0"],
    [folder, accessibility, "--no-sandbox"],
    [folder, ""],
    ["--user-data-dir=webview/electron-46"],
    ["--user-data-dir=elsewhere"],
    [folder.toUpperCase()],
    ["--user-data-dir", "webview/electron-45"],
  ]) {
    const [check, detail] = pin(checkArguments(refused, VERSION));
    assert.equal(check, "arguments");
    assert.equal(detail, `the arguments are ${JSON.stringify(refused)}`);
  }
});

test("the app root must be an absolute path", () => {
  for (const root of [ROOT, `${DRIVE.toLowerCase()}/app`, "\\\\server\\share", "//server/share"]) {
    assert.equal(checkAppRoot(root), null, root);
  }
  for (const root of [undefined, "", "app", "X:app", ".\\app", "\\app", "/app", `app${DRIVE}\\`]) {
    assert.deepEqual(pin(checkAppRoot(root)), ["environment", "UTAI_APP_ROOT is not set"], root);
  }
});

const HASH = "ab".repeat(32);
const LISTED = JSON.stringify({ "utai-pipe.node": HASH });

test("the pipe module passes only with the hash that native.json of the archive gives", () => {
  assert.equal(checkModule(LISTED, HASH), null);
  const other = "cd".repeat(32);
  for (const [listed, found, detail] of [
    [LISTED, other, `its SHA-256 is ${other}, and native.json of the archive gives ${HASH}`],
    [JSON.stringify({ "other.node": HASH }), HASH, "native.json of the archive gives no hash for utai-pipe.node"],
    [JSON.stringify({ "utai-pipe.node": 1 }), HASH, "native.json of the archive gives no hash for utai-pipe.node"],
    ["null", HASH, "native.json of the archive gives no hash for utai-pipe.node"],
    ["{", HASH, "native.json of the archive: SyntaxError: "],
  ] as const) {
    const [check, text] = pin(checkModule(listed, found));
    assert.equal(check, "module");
    assert.ok(text.startsWith(`resources/utai-pipe.node: ${detail}`), text);
  }
});

test("a pipe module without its two functions is refused, and a refusal names it without a path", () => {
  const exports = { connect: () => "", processStartTime: () => "0" };
  assert.equal(checkModuleExports(exports), null);
  for (const [loaded, detail] of [
    [{ connect: exports.connect }, "it has no function processStartTime"],
    [{ connect: "x", processStartTime: exports.processStartTime }, "it has no function connect"],
    [{}, "it has no function connect and no function processStartTime"],
    [undefined, "it has no function connect and no function processStartTime"],
  ] as const) {
    assert.deepEqual(pin(checkModuleExports(loaded)), ["module", `resources/utai-pipe.node: ${detail}`]);
  }
  assert.equal(MODULE, "resources/utai-pipe.node");
  assert.deepEqual(pin(moduleRefusal("the module could not be read: Error: net::ERR_FILE_NOT_FOUND")), [
    "module",
    "resources/utai-pipe.node: the module could not be read: Error: net::ERR_FILE_NOT_FOUND",
  ]);
  assert.deepEqual(project("ErrorObject", moduleRefusal("x").error), moduleRefusal("x").error);
});

test("a failure after the checks ends the shell with code 1", () => {
  assert.deepEqual(windowRefusal("the pages of the UI are missing"), {
    error: { code: "SHELL_WINDOW_FAILED", params: {}, englishDetail: "the pages of the UI are missing" },
    exitCode: 1,
  });
});
