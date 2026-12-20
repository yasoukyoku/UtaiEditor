// SPDX-License-Identifier: GPL-3.0-or-later
// The only file of the program that loads native code: the Node-API module of crates/utai-pipe-node, with which main
// opens core's pipe (src/plain/pipeOpen.ts). The assembly puts it beside the archive as resources/utai-pipe.node and its
// SHA-256 into the archive as native.json; the module is loaded only when the two agree. Importing this file does
// nothing.
import { app, net } from "electron";
import { createHash } from "node:crypto";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { english } from "../plain/log.ts";
import { checkModule, checkModuleExports, MODULE, moduleRefusal } from "../plain/pins.ts";
import type { Refusal } from "../plain/pins.ts";
import type { PipeModule } from "../plain/pipeOpen.ts";

type Loaded = { readonly module: PipeModule } | { readonly refusal: Refusal };

/**
 * Reads native.json and the module as the engine reads the files of the UI, compares the module's hash, and only then
 * loads it and looks at its functions. It needs the engine to be ready. Any failure is a refusal of the check "module",
 * whose detail passes what was thrown through the log's filter, so that no path of this machine is in it.
 */
export async function load(): Promise<Loaded> {
  const file = path.join(process.resourcesPath, path.basename(MODULE));
  const listed = await read(path.join(app.getAppPath(), "native.json"), "native.json of the archive");
  if ("refusal" in listed) return listed;
  const found = await read(file, "the module");
  if ("refusal" in found) return found;
  const refusal = checkModule(listed.bytes.toString("utf8"), createHash("sha256").update(found.bytes).digest("hex"));
  if (refusal) return { refusal };
  const loaded = { exports: {} as unknown };
  try {
    process.dlopen(loaded, file);
  } catch (error) {
    return { refusal: moduleRefusal(`it does not load: ${english(error)}`) };
  }
  const missing = checkModuleExports(loaded.exports);
  return missing ? { refusal: missing } : { module: loaded.exports as PipeModule };
}

/** The bytes of a file. A fetch that is rejected, as for a missing file, or a status other than 200 is a refusal. */
async function read(file: string, what: string): Promise<{ readonly bytes: Buffer } | { readonly refusal: Refusal }> {
  const failed = (why: string) => ({ refusal: moduleRefusal(`${what} could not be read: ${why}`) });
  try {
    const response = await net.fetch(pathToFileURL(file).href);
    if (response.status !== 200) {
      await response.body?.cancel();
      return failed(`status ${response.status}`);
    }
    return { bytes: Buffer.from(await response.arrayBuffer()) };
  } catch (error) {
    return failed(english(error));
  }
}
