// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { line } from "../src/plain/log.ts";
import type { Head } from "../src/plain/log.ts";
import { exitCodeText, helperGone, PageLosses, rendererGone, rendererUnresponsive } from "../src/plain/losses.ts";
import type { Reason } from "../src/plain/losses.ts";
import { SHELL_RENDERER_GONE } from "../../../ui/src/generated/protocol/methods.ts";
import { project } from "../../../ui/src/generated/protocol/runtime.ts";

const HEAD: Head = { time: 0, pid: 7, run: "0123456789abcdef0123456789abcdef", role: "shell" };

/** The fields of the line that the shell writes for this report. */
function logged(report: object | null): Record<string, unknown> {
  assert.ok(report);
  return JSON.parse(line(HEAD, SHELL_RENDERER_GONE, report)).f;
}

test("a budget allows three losses within five minutes, and no window stays without a page once it is spent", () => {
  for (const [windowId, last] of [["main", "end"], ["w2", "close"]] as const) {
    const losses = new PageLosses(windowId);
    for (const [seconds, after] of [
      [0, "load"],
      [1, "load"],
      [2, "load"],
      [3, last],
      [299.999, last],
      // The first loss is five minutes old, which makes room for one more.
      [300, "load"],
      [300, last],
      [301, "load"],
    ] as const) {
      assert.equal(losses.add(5000 + seconds * 1000), after, `${windowId} ${seconds} s`);
    }
  }
});

test("every window has a budget of its own", () => {
  const [main, second] = [new PageLosses("main"), new PageLosses("w2")];
  for (let lost = 0; lost < 4; lost++) main.add(0);
  assert.equal(second.add(0), "load");
});

test("every failure has the name of its constant", () => {
  const reasons: [Reason, string][] = [
    ["abnormal-exit", "unexpected"],
    ["killed", "terminated"],
    ["crashed", "crashed"],
    ["launch-failed", "launchFailed"],
    ["oom", "outOfMemory"],
    ["clean-exit", "normalExit"],
    ["integrity-failure", "integrityFailure"],
    ["memory-eviction", "memoryEviction"],
  ];
  for (const [reason, name] of reasons) {
    assert.equal(rendererGone("main", reason, 1, "load").reason, name);
  }
  for (const [type, kind] of [
    ["GPU", "gpuProcessExited"],
    ["Utility", "utilityProcessExited"],
    ["Sandbox helper", "sandboxHelperProcessExited"],
    ["Zygote", "unknownProcessExited"],
    ["Unknown", "unknownProcessExited"],
  ] as const) {
    assert.equal(helperGone(type, "crashed", 1)?.kind, kind);
  }
});

test("a report has the fields of shell.rendererGone", () => {
  const renderer = rendererGone("w2", "killed", 1, "load");
  const expected = { kind: "renderProcessExited", reason: "terminated", exitCode: "0x00000001", action: "reload" };
  assert.deepEqual(renderer, { windowId: "w2", ...expected });
  for (const last of ["close", "end"] as const) assert.equal(rendererGone("w2", "killed", 1, last).action, "none");
  // Electron does not say which window used the helper, and the engine starts it again itself.
  const helper = helperGone("GPU", "crashed", -1073741819);
  assert.deepEqual(helper, {
    windowId: "",
    kind: "gpuProcessExited",
    reason: "crashed",
    exitCode: "0xC0000005",
    action: "none",
  });
  const silent = rendererUnresponsive("main");
  assert.deepEqual(silent, {
    windowId: "main",
    kind: "renderProcessUnresponsive",
    reason: "unresponsive",
    action: "none",
  });
  for (const report of [renderer, helper, silent]) assert.deepEqual(project("RendererGone", report), report);
});

test("a utility helper with a service name and a name logs both", () => {
  const names = { serviceName: "network.mojom.NetworkService", name: "Network Service" };
  const helper = helperGone("Utility", "crashed", -1073741819, names);
  const expected = {
    windowId: "",
    kind: "utilityProcessExited",
    reason: "crashed",
    exitCode: "0xC0000005",
    action: "none",
    ...names,
  };
  assert.deepEqual(helper, expected);
  assert.deepEqual(project("RendererGone", helper), expected);
  assert.deepEqual(logged(helper), expected);
});

test("a utility helper with empty names logs neither field", () => {
  const kind = "utilityProcessExited";
  const bare = { windowId: "", kind, reason: "crashed", exitCode: "0x00000001", action: "none" };
  for (const names of [{ serviceName: "", name: "" }, {}]) {
    const helper = helperGone("Utility", "crashed", 1, names);
    assert.deepEqual(helper, bare);
    assert.deepEqual(logged(helper), bare);
  }
  // Each of them on its own: an empty one is absent, and the other one stays.
  const serviceName = "network.mojom.NetworkService";
  const service = helperGone("Utility", "crashed", 1, { serviceName, name: "" });
  assert.deepEqual(logged(service), { ...bare, serviceName });
  const named = helperGone("Utility", "crashed", 1, { serviceName: "", name: "Network Service" });
  assert.deepEqual(logged(named), { ...bare, name: "Network Service" });
});

test("a helper that ended in order is no loss", () => {
  assert.equal(helperGone("Utility", "clean-exit", 0), null);
});

test("an exit code is eight digits of its 32 bits", () => {
  for (const [code, text] of [
    [0, "0x00000000"],
    [1, "0x00000001"],
    [-1073741819, "0xC0000005"],
    [-1, "0xFFFFFFFF"],
    [0x20550001, "0x20550001"],
    [0x80000003, "0x80000003"],
  ] as const) {
    assert.equal(exitCodeText(code), text);
  }
});
