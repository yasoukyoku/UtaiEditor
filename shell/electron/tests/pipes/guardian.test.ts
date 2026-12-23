// SPDX-License-Identifier: GPL-3.0-or-later
// The link of the shell with the real guardian, which knows a child by its process id and its start time and takes no
// other: what the guardian logs of a shell from its start to its goodbye.
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { SHELL_PIN_CHECK } from "../../../../ui/src/generated/protocol/methods.ts";
import { atEnd, MODULE, program, underGuardian, until } from "./harness.ts";

test("the real guardian hears the pin check, the readiness, the heartbeats and the goodbye of a shell", async (t) => {
  const script = fileURLToPath(new URL("shell.ts", import.meta.url));
  const child = { role: "shell", instance: "shell", exe: process.execPath, args: [script, program(MODULE)] };
  const { logged } = await underGuardian(atEnd(t), child);
  const lines = () => logged("guardian");
  await until(() => lines().some(({ evt }) => evt === "proc.ended"), lines);
  const found = lines().flatMap(({ evt, f }) => {
    const { method, count, exitCode, endClass } = f as Record<string, unknown>;
    if (evt === "session.reported") return [`${evt} ${method}`];
    if (evt === "session.beats") return [`${evt} ${Number(count) > 0}`];
    if (evt === "proc.ended") return [`${evt} ${exitCode} ${endClass}`];
    return evt === "proc.ready" ? [evt] : [];
  });
  assert.deepEqual(
    found,
    [`session.reported ${SHELL_PIN_CHECK}`, "proc.ready", "session.beats true", "proc.ended 0x00000000 cleanExit"],
    JSON.stringify(lines()),
  );
});
