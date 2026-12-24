// SPDX-License-Identifier: GPL-3.0-or-later
// The main process of the Electron shell (ADR-0015). The guardian starts it, with the environment described in
// docs/dev/shell.md. It owns the windows and passes messages on; it keeps no document state.
import { ended, guardian, log, logStep, refuse, start } from "./ending.ts";
import { app } from "electron";
import net from "node:net";
import packageFile from "../../package.json";
import { SHELL_PIN_CHECK } from "../../../../ui/src/generated/protocol/methods.ts";
import { START_MODE } from "../plain/accessibility.ts";
import { QpcClock } from "../plain/clock.ts";
import { takeDataFolder } from "../plain/dataFolder.ts";
import { open } from "../plain/opening.ts";
import { checkAppRoot, checkArguments, checkEnvironment, judge } from "../plain/pins.ts";
import { pipeOpen } from "../plain/pipeOpen.ts";
import type { Pipe, PipeModule } from "../plain/pipeOpen.ts";
import { guardianConfig } from "../plain/settings.ts";
import * as engine from "./engine.ts";
import { connect } from "./messages.ts";
import * as native from "./native.ts";
import { MAIN_ADDRESS, watchHelpers } from "./windows.ts";

const BUNDLED = packageFile.devDependencies.electron;

/** Everything here happens before the engine starts. */
function begin(): void {
  log("shell.policies", { policies: [] });
  const { UTAI_APP_ROOT: appRoot = "" } = process.env;
  const wrong =
    checkEnvironment(process.env) ?? checkArguments(process.argv.slice(1), BUNDLED) ?? checkAppRoot(appRoot);
  if (wrong) return refuse(wrong);
  const { report, refusal } = judge(engine.describe(), BUNDLED, appRoot);
  log(SHELL_PIN_CHECK, report);
  guardian.tell(SHELL_PIN_CHECK, report);
  if (refusal) return refuse(refusal);
  engine.prepare();
  const held = takeDataFolder({
    take: () => app.requestSingleInstanceLock(),
    log: (fields) => log("shell.engineBusy", fields),
    // The thread stands still, because the engine starts in the folder as soon as this script lets it. Nothing else
    // waits for this thread yet: there is no window and no link.
    wait: (ms) => Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, ms),
  });
  if (held) return refuse(held);
  watchHelpers();
  start.enter("engine");
  void app.whenReady().then(async () => {
    logStep("shell.engineMade", {}, "window");
    // First, also without a link to core: the module is read with the engine, so it can only be checked once the engine
    // is ready. The windows and the links are made only after the check, so that nothing uses the module before it,
    // and before the pages are looked for, so that a refused module opens no window.
    const loaded = await native.load();
    if (ended()) return;
    if ("refusal" in loaded) return refuse(loaded.refusal);
    await openWindows(loaded.module);
  });
}

/** `pipe` opens the pipes with the checks of utai-ipc, and a socket of Node does the reading and writing. */
async function openWindows(pipe: PipeModule): Promise<void> {
  const makeSocket = (fd: number) => new net.Socket({ fd, readable: true, writable: true });
  const clock = new QpcClock(() => process.hrtime.bigint());
  const { frequency: qpcFrequency } = clock;
  const own = { pid: process.pid, buildId: packageFile.version, qpcFrequency, processStartTime: pipe.processStartTime() };
  const way = guardianConfig(process.env, own);
  if (way && "refusal" in way) return refuse(way.refusal);
  const lost = await guardian.connect(
    way && { ...way, clock, open: () => pipeOpen(pipe.connect(way.run, "guardian"), makeSocket) },
  );
  if (ended()) return;
  if (lost) return refuse(lost);
  const before = await guardian.windowsBefore();
  if (ended()) return;
  // Before the first window opens, so that every page has its accessibility tree from the first query.
  engine.startAccessibility(START_MODE);
  const openPipe = (run: string, name: Pipe) => pipeOpen(pipe.connect(run, name), makeSocket);
  const { windows, startLink } = connect(own, clock, openPipe, before);
  await open({
    find: () => engine.open(MAIN_ADDRESS),
    ended,
    openMain: () => windows.openMain(),
    startLink,
    refuse,
  });
}

begin();
