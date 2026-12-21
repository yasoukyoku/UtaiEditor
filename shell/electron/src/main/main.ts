// SPDX-License-Identifier: GPL-3.0-or-later
// The main process of the Electron shell (ADR-0015). The guardian starts it, with the environment described in
// docs/dev/shell.md. It owns the windows and passes messages on; it keeps no document state.
import { ended, log, refuse } from "./ending.ts";
import { app } from "electron";
import packageFile from "../../package.json";
import { READINESS_TIMEOUT_MS } from "../../../../ui/src/generated/protocol/constants.ts";
import { SHELL_PIN_CHECK } from "../../../../ui/src/generated/protocol/methods.ts";
import { START_MODE } from "../plain/accessibility.ts";
import { open } from "../plain/opening.ts";
import { checkAppRoot, checkArguments, checkEnvironment, judge, windowRefusal } from "../plain/pins.ts";
import * as engine from "./engine.ts";
import { connect } from "./messages.ts";
import * as native from "./native.ts";
import { MAIN_ADDRESS, watchHelpers } from "./windows.ts";

const BUNDLED = packageFile.devDependencies.electron;

/** Everything here happens before the engine starts. */
function start(): void {
  // This limit cannot see a thread that hangs; the guardian's watchdog does that.
  const limit = setTimeout(() => {
    refuse(windowRefusal(`the start of the web engine did not finish within ${READINESS_TIMEOUT_MS} ms`));
  }, READINESS_TIMEOUT_MS);
  log("shell.policies", { policies: [] });
  const { UTAI_APP_ROOT: appRoot = "" } = process.env;
  const wrong =
    checkEnvironment(process.env) ?? checkArguments(process.argv.slice(1), BUNDLED) ?? checkAppRoot(appRoot);
  if (wrong) return refuse(wrong);
  const { report, refusal } = judge(engine.describe(), BUNDLED, appRoot);
  log(SHELL_PIN_CHECK, report);
  if (refusal) return refuse(refusal);
  engine.prepare();
  if (!app.requestSingleInstanceLock()) return refuse(windowRefusal("another shell uses this data folder"));
  watchHelpers();
  void app.whenReady().then(async () => {
    // First, also without a link to core: the module is read with the engine, so it can only be checked once the engine
    // is ready. The windows and the link are made only after the check, so that nothing uses the module before it, and
    // before the pages are looked for, so that a refused module opens no window.
    const loaded = await native.load();
    if (ended()) return;
    if ("refusal" in loaded) return refuse(loaded.refusal);
    // Before the first window opens, so that every page has its accessibility tree from the first query.
    engine.startAccessibility(START_MODE);
    const { windows, startLink } = connect(packageFile.version, loaded.module);
    await open({
      find: () => engine.open(MAIN_ADDRESS),
      ended,
      openMain: () => windows.openMain(() => clearTimeout(limit)),
      startLink,
      refuse,
    });
  });
}

start();
