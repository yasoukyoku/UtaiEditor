// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { MAX_MESSAGE_BYTES } from "../../../ui/src/generated/protocol/constants.ts";
import type { ShellWindows } from "../../../ui/src/generated/protocol/types.ts";
import { fitting, isOnAScreen } from "../src/plain/places.ts";

test("a place beside every screen is on none", () => {
  const screens = [
    { x: 0, y: 0, width: 1920, height: 1080 },
    { x: -1280, y: 200, width: 1280, height: 720 },
  ];
  const window = { width: 800, height: 600 };
  for (const [x, y, expected] of [
    [100, 100, true],
    // Partly on a screen is enough: the user can take hold of it.
    [1919, 1079, true],
    [1920, 100, false],
    [100, 1080, false],
    [-900, 300, true],
    [-900, -700, false],
    [-2080, 300, false],
    [100, -600, false],
  ] as const) {
    assert.equal(isOnAScreen({ ...window, x, y }, screens), expected, `${x}, ${y}`);
  }
  assert.equal(isOnAScreen({ ...window, x: 0, y: 0 }, []), false);
});

test("windows that do not fit into a message lose their parameters from the last one on", () => {
  const told = (count: number): ShellWindows => ({
    // Three bytes each, so that a count of characters would be wrong.
    windows: Array.from({ length: count }, (_, at) => ({
      number: at + 1,
      kind: "main",
      params: { text: "\u20ac".repeat(5333) },
    })),
    next: count + 1,
  });
  const few = told(60);
  assert.deepEqual(fitting(few), { told: few, without: 0 });

  const { told: many, without } = fitting(told(80));
  assert.ok(Buffer.byteLength(JSON.stringify(many)) <= MAX_MESSAGE_BYTES - 1024);
  const kept = many.windows.map(({ params }) => Object.keys(params).length === 1);
  assert.deepEqual(kept, Array.from({ length: 80 }, (_, at) => at < 80 - without));
  // The windows themselves are all there, and no more than needed has lost its parameters.
  assert.deepEqual([many.windows.length, many.next], [80, 81]);
  assert.ok(without >= 14 && without < 20, `${without}`);
});
