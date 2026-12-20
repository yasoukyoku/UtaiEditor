// SPDX-License-Identifier: GPL-3.0-or-later
// The web engine as a whole: what it is, what it may do, and how it gets the files of the UI.
import { app, crashReporter, Menu, net, protocol, session } from "electron";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { SCHEME, serve } from "../plain/files.ts";
import type { Engine } from "../plain/pins.ts";
import { log } from "./ending.ts";

/** Beside the folder of this program. */
const UI = path.resolve(process.execPath, "../../ui");

/** The features of the engine that are turned off; Chromium takes them as one value of `disable-features`. */
const DISABLED_FEATURES = ["CalculateNativeWinOcclusion"];

export function describe(): Engine {
  return {
    version: process.versions.electron,
    userDataFolder: app.getPath("userData"),
    crashFolder: app.getPath("crashDumps"),
  };
}

/** What must be set before the engine starts, in the turn in which this script is loaded. */
export function prepare(): void {
  // Dumps stay on this machine.
  crashReporter.start({ uploadToServer: false });
  // The engine has no business on the network: no name or address resolves, and no proxy is asked. Our own scheme is
  // answered before any name is looked up.
  app.commandLine.appendSwitch("host-resolver-rules", "MAP * ^NOTFOUND");
  app.commandLine.appendSwitch("no-proxy-server");
  // The native occlusion tracking takes a window that another one covers completely for a hidden one. When such a
  // window lost its renderer close to another window's loss, its new page worked and talked to main, but UI Automation
  // found no tree in it. Without the tracking a covered window keeps drawing; a minimized one still stops.
  app.commandLine.appendSwitch("disable-features", DISABLED_FEATURES.join(","));
  log("shell.engineFeatures", { disabled: DISABLED_FEATURES });
  // For every window, whatever its options say.
  app.enableSandbox();
  // Electron has a menu of its own, whose shortcuts reload pages and zoom.
  Menu.setApplicationMenu(null);
  const privileges = { standard: true, secure: true, supportFetchAPI: true };
  protocol.registerSchemesAsPrivileged([{ scheme: SCHEME, privileges }]);
}

function answer(method: string, address: string): Promise<Response> {
  return serve(method, address, (name) => net.fetch(pathToFileURL(path.join(UI, name)).href));
}

/** What can be set only after the engine has started. Resolves to whether the page at this address is there. */
export async function open(address: string): Promise<boolean> {
  const { defaultSession } = session;
  defaultSession.setPermissionRequestHandler((_contents, kind, allow) => {
    log("window.permissionDenied", { kind });
    allow(false);
  });
  defaultSession.setPermissionCheckHandler(() => false);
  defaultSession.on("will-download", (event) => event.preventDefault());
  // Without this the engine looks for dictionaries.
  defaultSession.setSpellCheckerLanguages([]);
  protocol.handle(SCHEME, ({ method, url }) => answer(method, url));
  const page = await answer("GET", address);
  await page.body?.cancel();
  return page.ok;
}
