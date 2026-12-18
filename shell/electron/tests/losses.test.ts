// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { RendererLosses, exitCodeText, helperGone, rendererUnresponsive } from "../src/plain/losses.ts";
import type { Reason } from "../src/plain/losses.ts";
import { project } from "../../../ui/src/generated/protocol/runtime.ts";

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
