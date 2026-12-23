// SPDX-License-Identifier: GPL-3.0-or-later
// The way from the two files to the functions of the Node-API module, made from the calls it needs, so that the tests need
// no web engine; src/main/native.ts passes Electron's own.
import { createHash } from "node:crypto";
import { english } from "./log.ts";
import { checkModule, checkModuleExports, MODULE, windowRefusal } from "./pins.ts";
import type { Refusal } from "./pins.ts";
import type { PipeModule } from "./pipeOpen.ts";

/** The calls that loading the module makes. */
export interface ModuleFiles {
  /** Asks for native.json of the archive, as net.fetch does. */
  readonly list: () => Promise<Response>;
  /** Asks for the file of the module in the same way. */
  readonly file: () => Promise<Response>;
  /** Loads the file as native code and gives its exports. */
  readonly run: () => unknown;
}

export type Loaded = { readonly module: PipeModule } | { readonly refusal: Refusal };

/**
 * Reads native.json and the module, compares the module's hash, and only then loads it and looks at its functions. What was
 * read and differs is a refusal of the check "module". What could not be read, or not loaded although its hash is right,
 * was not found wrong, so the shell ends with 1 and another start may work. In either case the detail passes what was
 * thrown through the log's filter, so that no path of this machine is in it.
 */
export async function loadModule({ list, file, run }: ModuleFiles): Promise<Loaded> {
  const listed = await read(list, "native.json of the archive");
  if ("refusal" in listed) return listed;
  const found = await read(file, "the module");
  if ("refusal" in found) return found;
  const wrong = checkModule(listed.bytes.toString("utf8"), createHash("sha256").update(found.bytes).digest("hex"));
  if (wrong) return { refusal: wrong };
  let exports: unknown;
  try {
    exports = run();
  } catch (error) {
    return failed(`it does not load: ${english(error)}`);
  }
  const missing = checkModuleExports(exports);
  return missing ? { refusal: missing } : { module: exports as PipeModule };
}

/** The bytes of a file. The engine's answer does not keep a missing file apart from one that cannot be opened. */
async function read(
  ask: () => Promise<Response>,
  what: string,
): Promise<{ readonly bytes: Buffer } | { readonly refusal: Refusal }> {
  try {
    const response = await ask();
    if (response.status !== 200) {
      await response.body?.cancel();
      return failed(`${what} could not be read: status ${response.status}`);
    }
    return { bytes: Buffer.from(await response.arrayBuffer()) };
  } catch (error) {
    return failed(`${what} could not be read: ${english(error)}`);
  }
}

const failed = (detail: string) => ({ refusal: windowRefusal(`${MODULE}: ${detail}`) });
