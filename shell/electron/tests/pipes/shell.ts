// SPDX-License-Identifier: GPL-3.0-or-later
// The program that guardian.test.ts lets the guardian start as its shell: the link to the guardian as src/main wires it,
// in plain Node and without a window. The argument is the file of the pipe module.
import net from "node:net";
import {
  SESSION_DONE,
  SHELL_PIN_CHECK,
  SHELL_READY,
} from "../../../../ui/src/generated/protocol/methods.ts";
import { QpcClock } from "../../src/plain/clock.ts";
import { finish } from "../../src/plain/finish.ts";
import { GuardianLink } from "../../src/plain/guardian.ts";
import { judge } from "../../src/plain/pins.ts";
import { pipeOpen } from "../../src/plain/pipeOpen.ts";
import { guardianConfig } from "../../src/plain/settings.ts";
import { pipeModule } from "./native.ts";

/** Longer than the time between two heartbeats. */
const SHOWN_MS = 1500;
/** What a test finds as the exit code when something went wrong. */
const FAILED = 3;

const module = pipeModule(process.argv[2] ?? "");
const clock = new QpcClock(() => process.hrtime.bigint());
const { frequency: qpcFrequency } = clock;
const processStartTime = module.processStartTime();
const way = guardianConfig(process.env, { pid: process.pid, buildId: "pipe-test", qpcFrequency, processStartTime });
if (way === null || "refusal" in way) process.exit(FAILED);

const guardian = new GuardianLink(
  (event, fields) => console.error(event, JSON.stringify(fields)),
  () => process.exit(FAILED),
);
guardian.tell(SHELL_PIN_CHECK, judge({ version: "1", userDataFolder: "x", crashFolder: "y" }, "1", "z").report);
const makeSocket = (fd: number) => new net.Socket({ fd, readable: true, writable: true });
const lost = await guardian.connect({ ...way, clock, open: () => pipeOpen(module.connect(way.run, "guardian"), makeSocket) });
if (lost !== null) {
  console.error(JSON.stringify(lost));
  process.exit(FAILED);
}
guardian.tell(SHELL_READY, {});
setTimeout(() => {
  finish({
    writeLines: () => {},
    closeLink: () => {},
    sayLast: (said) => {
      guardian.tell(SESSION_DONE, {});
      guardian.end(said);
    },
    exit: () => process.exit(0),
  });
}, SHOWN_MS);
