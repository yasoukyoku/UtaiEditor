// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { line } from "../src/plain/log.ts";
import type { Head } from "../src/plain/log.ts";
import { afterLoss, RendererLosses, exitCodeText, helperGone, rendererUnresponsive } from "../src/plain/losses.ts";
import type { Reason } from "../src/plain/losses.ts";
import { SHELL_RENDERER_GONE } from "../../../ui/src/generated/protocol/methods.ts";
import { project } from "../../../ui/src/generated/protocol/runtime.ts";

const HEAD: Head = { time: 0, pid: 7, run: "0123456789abcdef0123456789abcdef", role: "shell" };

/** The fields of the line that the shell writes for this report. */
function logged(report: object | null): Record<string, unknown> {
  assert.ok(report);
  return JSON.parse(line(HEAD, SHELL_RENDERER_GONE, report)).f;
}

test("a budget allows three failures within five minutes", () => {
  const losses = new RendererLosses("main");
  for (const [seconds, action] of [
    [0, "reload"],
    [1, "reload"],
    [2, "reload"],
    [3, "none"],
    [299.999, "none"],
    // The first failure is five minutes old, which makes room for one more.
    [300, "reload"],
    [300, "none"],
    [301, "reload"],
  ] as const) {
    assert.equal(losses.add("crashed", 1, 5000 + seconds * 1000).action, action, `${seconds} s`);
  }
});

test("every window has a budget of its own", () => {
  const [main, second] = [new RendererLosses("main"), new RendererLosses("w2")];
  for (let lost = 0; lost < 4; lost++) main.add("crashed", 1, 0);
  assert.equal(second.add("crashed", 1, 0).action, "reload");
});

test("no window stays without a page once its budget is spent", () => {
  for (const [windowId, last] of [["main", "end"], ["w2", "close"]] as const) {
    const losses = new RendererLosses(windowId);
    const after = [0, 1, 2, 3].map((now) => afterLoss(losses.add("crashed", 1, now)));
    assert.deepEqual(after, ["load", "load", "load", last], windowId);
  }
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
    assert.equal(new RendererLosses("main").add(reason, 1, 0).reason, name);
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
  const renderer = new RendererLosses("w2").add("killed", 1, 0);
  const expected = { kind: "renderProcessExited", reason: "terminated", exitCode: "0x00000001", action: "reload" };
  assert.deepEqual(renderer, { windowId: "w2", ...expected });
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
