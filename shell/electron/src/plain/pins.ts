// SPDX-License-Identifier: GPL-3.0-or-later
// Judges whether this process runs as the bundled web engine alone (ADR-0015 item 8). The program is the engine, so what
// can still move it are variables, arguments, changed files and an old profile. Everything here works on facts that
// src/main has gathered, so the tests need no web engine.
import { win32 as path } from "node:path";
import { SHELL_PIN_REFUSED_EXIT } from "../../../../ui/src/generated/protocol/constants.ts";
import type { ErrorObject, PinCheck } from "../../../../ui/src/generated/protocol/types.ts";
import { errorObject } from "./errors.ts";

/** The shell does not start or cannot go on. The guardian reads the exit code; the error goes to the log. */
export interface Refusal {
  readonly error: ErrorObject;
  readonly exitCode: number;
}

function pinRefusal(check: string, detail: string): Refusal {
  return { error: errorObject("SHELL_PIN_CHECK_FAILED", { check }, detail), exitCode: SHELL_PIN_REFUSED_EXIT };
}

/** A failure after the checks: the engine is the bundled one, but there is no window. */
export function windowRefusal(detail: string): Refusal {
  return { error: errorObject("SHELL_WINDOW_FAILED", {}, detail), exitCode: 1 };
}

/** Variables that Electron, Node, Chromium or their libraries read. The guardian removes them for every child. */
const VARIABLE_PREFIXES = ["ELECTRON_", "NODE_", "CHROME_", "GOOGLE_"];
const VARIABLES = [
  "BREAKPAD_DUMP_LOCATION",
  "SSLKEYLOGFILE",
  "SSL_CERT_FILE",
  "SSL_CERT_DIR",
  "OPENSSL_CONF",
  "UV_THREADPOOL_SIZE",
  // Node would write another time zone into the log than the other processes do.
  "TZ",
];

/** Windows compares the names of variables without case. */
export function checkEnvironment(environment: NodeJS.ProcessEnv): Refusal | null {
  const refused = Object.keys(environment)
    .map((name) => name.toUpperCase())
    .find((name) => VARIABLES.includes(name) || VARIABLE_PREFIXES.some((prefix) => name.startsWith(prefix)));
  return refused === undefined ? null : pinRefusal("environment", `${refused} is set`);
}

/** Each major version has its own folder, so that a rollback starts cleanly; its name keeps it apart from WebView2's. */
function userDataFolder(bundledVersion: string): string {
  return `webview/electron-${bundledVersion.split(".")[0]}`;
}

/**
 * The arguments behind the program's name. Every switch of Chromium acts when it comes from outside, so the list must be
 * the one of the launch plan: the data folder, and in test plans the switch that shows the pages to UI Automation.
 */
export function checkArguments(given: readonly string[], bundledVersion: string): Refusal | null {
  const [folder, accessibility, ...others] = given;
  const planned =
    folder === `--user-data-dir=${userDataFolder(bundledVersion)}` &&
    (accessibility === undefined || accessibility === "--force-renderer-accessibility=complete") &&
    others.length === 0;
  return planned ? null : pinRefusal("arguments", `the arguments are ${JSON.stringify(given)}`);
}

export function checkAppRoot(appRoot: string | undefined): Refusal | null {
  // path.isAbsolute also takes \folder, which lies on whatever drive is the current one.
  return appRoot !== undefined && /^(?:[a-z]:|[\\/])[\\/]/i.test(appRoot)
    ? null
    : pinRefusal("environment", "UTAI_APP_ROOT is not set");
}

/** What the running engine says about itself. */
export interface Engine {
  readonly version: string;
  readonly userDataFolder: string;
  readonly crashFolder: string;
}

function checkEngine(engine: Engine, bundledVersion: string, userData: string): Refusal | null {
  if (engine.version !== bundledVersion) {
    return pinRefusal("version", `version ${engine.version} is loaded, not ${bundledVersion}`);
  }
  if (path.normalize(engine.userDataFolder).toLowerCase() !== userData.toLowerCase()) {
    return pinRefusal("userDataFolder", `the engine uses ${engine.userDataFolder}`);
  }
  return null;
}

/** The report for the guardian, and the refusal when the engine is not the bundled one. */
export function judge(
  engine: Engine,
  bundledVersion: string,
  appRoot: string,
): { report: PinCheck; refusal: Refusal | null } {
  const userData = path.join(appRoot, userDataFolder(bundledVersion));
  const refusal = checkEngine(engine, bundledVersion, userData);
  const report: PinCheck = {
    engine: "electron",
    loadedVersion: engine.version,
    bundledVersion,
    crashDumpFolder: engine.crashFolder,
    userDataFolder: engine.userDataFolder,
    expectedUserDataFolder: userData,
    policies: [],
    ok: refusal === null,
    ...(refusal && { error: refusal.error }),
  };
  return { report, refusal };
}
