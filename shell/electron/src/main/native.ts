// SPDX-License-Identifier: GPL-3.0-or-later
// The only file of the program that loads native code: the Node-API module of crates/utai-pipe-node, with which main
// opens the pipes of core and of the guardian (src/plain/pipeOpen.ts). The assembly puts it beside the archive as
// resources/utai-pipe.node and its SHA-256 into the archive as native.json; the module is loaded only when the two agree.
// Importing this file does nothing.
import { app, net } from "electron";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { MODULE } from "../plain/pins.ts";
import { loadModule } from "../plain/pipeModule.ts";
import type { Loaded } from "../plain/pipeModule.ts";

/** Checks and loads the module; the engine, which must be ready, reads the two files as it reads those of the UI. */
export function load(): Promise<Loaded> {
  const file = path.join(process.resourcesPath, path.basename(MODULE));
  const ask = (name: string) => net.fetch(pathToFileURL(name).href);
  return loadModule({
    list: () => ask(path.join(app.getAppPath(), "native.json")),
    file: () => ask(file),
    run: () => {
      const loaded = { exports: {} as unknown };
      process.dlopen(loaded, file);
      return loaded.exports;
    },
  });
}
