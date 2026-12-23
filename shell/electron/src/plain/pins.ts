// SPDX-License-Identifier: GPL-3.0-or-later
// Judges whether this process runs as the bundled web engine alone (ADR-0015 item 8). The program is the engine, so what
// can still move it are variables, arguments, changed files and an old profile. Everything here works on facts that
// src/main has gathered, so the tests need no web engine.
import { win32 as path } from "node:path";
import { SHELL_PIN_REFUSED_EXIT } from "../../../../ui/src/generated/protocol/constants.ts";
import type { ErrorObject, PinCheck } from "../../../../ui/src/generated/protocol/types.ts";
import { errorObject } from "./errors.ts";
import { english } from "./log.ts";

/** The shell does not start or cannot go on. The guardian reads the exit code; the error goes to the log. */
export interface Refusal {
  readonly error: ErrorObject;
  readonly exitCode: number;
}

function pinRefusal(check: string, detail: string): Refusal {
  return { error: errorObject("SHELL_PIN_CHECK_FAILED", { check }, detail), exitCode: SHELL_PIN_REFUSED_EXIT };
}

/**
 * A failure that is no refusal, so the guardian may start the shell again: there is no window, the guardian is gone, or a
 * fact that a check needs could not be read, and then nothing was found wrong.
 */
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
 * the one of the launch plan: the data folder alone, in test plans too. The pages' accessibility tree is turned on by the
 * shell itself (src/plain/accessibility.ts); a switch for it would lock the engine's mode, so it is refused as well.
 */
export function checkArguments(given: readonly string[], bundledVersion: string): Refusal | null {
  const planned = given.length === 1 && given[0] === `--user-data-dir=${userDataFolder(bundledVersion)}`;
  return planned ? null : pinRefusal("arguments", `the arguments are ${JSON.stringify(given)}`);
}

export function checkAppRoot(appRoot: string | undefined): Refusal | null {
  // path.isAbsolute also takes \folder, which lies on whatever drive is the current one.
  return appRoot !== undefined && /^(?:[a-z]:|[\\/])[\\/]/i.test(appRoot)
    ? null
    : pinRefusal("environment", "UTAI_APP_ROOT is not set");
}

/** The Node-API module, relative to the folder of the program, as the refusal names it; the assembly puts it there. */
export const MODULE = "resources/utai-pipe.node";
/** Its name in native.json of the archive. */
const MODULE_NAME = "utai-pipe.node";
/** The functions that main uses; a module without one of them is not ours. */
const MODULE_FUNCTIONS = ["connect", "processStartTime"];

/** The module is not the one of this program: `detail` says why, without an absolute path. */
export function moduleRefusal(detail: string): Refusal {
  return pinRefusal("module", `${MODULE}: ${detail}`);
}

/**
 * Compares the module with the hash that the archive holds for it, before it is loaded: `listed` is the text of
 * native.json, `found` the SHA-256 of the file in hexadecimal.
 */
export function checkModule(listed: string, found: string): Refusal | null {
  let hashes: unknown;
  try {
    hashes = JSON.parse(listed);
  } catch (error) {
    return moduleRefusal(`native.json of the archive: ${english(error)}`);
  }
  const hash = typeof hashes === "object" && hashes !== null ? (hashes as Record<string, unknown>)[MODULE_NAME] : null;
  if (typeof hash !== "string") return moduleRefusal(`native.json of the archive gives no hash for ${MODULE_NAME}`);
  return hash === found ? null : moduleRefusal(`its SHA-256 is ${found}, and native.json of the archive gives ${hash}`);
}

/** What loading the module gave must have the functions that main uses. */
export function checkModuleExports(exports: unknown): Refusal | null {
  const found = typeof exports === "object" && exports !== null ? (exports as Record<string, unknown>) : {};
  const missing = MODULE_FUNCTIONS.filter((name) => typeof found[name] !== "function");
  return missing.length === 0 ? null : moduleRefusal(`it has no function ${missing.join(" and no function ")}`);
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
