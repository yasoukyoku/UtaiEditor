// SPDX-License-Identifier: GPL-3.0-or-later
// The shared buffer of shell A in a page: which one is read, and that each one is released once and not read after that.
import assert from "node:assert/strict";
import { test } from "node:test";
import { ClockRecordReader } from "../../src/bridge/clockReader.ts";
import { WebView2Clock } from "../../src/bridge/webView2Clock.ts";
import type { SharedBufferEvent } from "../../src/bridge/webView2Clock.ts";
import { DISTINCT, numbered, write } from "./records.ts";

/** A page with its web view. The events of both are called by hand. */
function fixture() {
  const listeners: ((event: SharedBufferEvent) => void)[] = [];
  const hide: (() => void)[] = [];
  const frames = new Map<number, () => void>();
  const released: ArrayBuffer[] = [];
  let asked = 0;
  const page = {
    addEventListener: (type: string, listener: () => void) => {
      assert.equal(type, "pagehide");
      hide.push(listener);
    },
    requestAnimationFrame: (callback: () => void) => {
      frames.set(++asked, callback);
      return asked;
    },
    cancelAnimationFrame: (id: number) => void frames.delete(id),
  };
  const webview = {
    addEventListener: (type: string, listener: (event: SharedBufferEvent) => void) => {
      assert.equal(type, "sharedbufferreceived");
      listeners.push(listener);
    },
    // As the engine does: the buffer is detached, so its length is 0 and a read of a view on it throws.
    releaseBuffer: (buffer: ArrayBuffer) => {
      released.push(buffer);
      structuredClone(buffer, { transfer: [buffer] });
    },
  };
  const reader = new ClockRecordReader(() => 0);
  const clock = new WebView2Clock(webview, reader, page as unknown as Window);
  return {
    clock,
    reader,
    released,
    frames,
    /** The shell posts a buffer; it is longer than a record, as with a second record behind the first. */
    post(record: DataView<ArrayBuffer>, additionalData: unknown = { utai: "clock" }) {
      const bytes = new Uint8Array(256);
      bytes.set(new Uint8Array(record.buffer));
      for (const listener of listeners) listener({ additionalData, getBuffer: () => bytes.buffer });
      return bytes;
    },
    frame() {
      const due = [...frames.values()];
      frames.clear();
      for (const callback of due) callback();
    },
    pagehide: () => hide.forEach((listener) => listener()),
  };
}
const tick = (reader: ClockRecordReader) => reader.latest()?.publisherTick;

test("each frame reads the shared buffer of the shell and announces what is new in it", () => {
  const { clock, reader, frames, post, frame } = fixture();
  const seen: number[] = [];
  reader.onChange((record) => seen.push(record.publisherTick));
  assert.equal(clock.buffer(), null);
  assert.equal(frames.size, 0, "no frame is asked for before there is a buffer");
  const bytes = post(numbered(1));
  assert.equal(clock.buffer(), bytes.buffer);
  frame();
  bytes.set(new Uint8Array(numbered(2).buffer));
  frame();
  frame();
  assert.deepEqual(seen, [1, 2]);
});

test("a new buffer takes the place of the old one, which is released once", () => {
  const { clock, reader, released, frames, post, frame } = fixture();
  const first = post(numbered(1)).buffer;
  frame();
  const second = post(numbered(2)).buffer;
  assert.deepEqual([released.length, released[0] === first, first.byteLength], [1, true, 0]);
  assert.equal(clock.buffer(), second);
  assert.equal(tick(reader), 2);
  assert.equal(frames.size, 1, "one loop goes on, not one for each buffer");
  frame();
  assert.equal(released.length, 1);
});

test("a page that goes away releases its buffer, which is not read after that", () => {
  const { clock, reader, released, frames, post, frame, pagehide } = fixture();
  const { buffer } = post(numbered(1));
  frame();
  pagehide();
  assert.equal(released[0], buffer);
  assert.equal(clock.buffer(), null);
  // A read of the released buffer would throw.
  reader.poll();
  assert.equal(tick(reader), 1, "the last good record stays");
  assert.equal(frames.size, 0, "the loop has ended");
  pagehide();
  assert.equal(released.length, 1);
});

test("a buffer that comes after a release is read again", () => {
  const { clock, reader, released, post, frame } = fixture();
  post(numbered(1));
  frame();
  clock.release();
  post(numbered(2));
  frame();
  assert.equal(tick(reader), 2);
  assert.equal(released.length, 1);
});

test("a listener of the reader may release the buffer, which ends the loop too", () => {
  const { clock, reader, frames, post, frame } = fixture();
  reader.onChange(() => clock.release());
  post(numbered(1));
  frame();
  assert.equal(frames.size, 0);
});

test("a new buffer with an older record of the same epoch does not take the page back", () => {
  const { reader, post, frame } = fixture();
  const seen: number[] = [];
  reader.onChange((record) => seen.push(record.publisherTick));
  post(numbered(7));
  frame();
  const bytes = post(numbered(6));
  frame();
  assert.equal(tick(reader), 7);
  bytes.set(new Uint8Array(numbered(8).buffer));
  frame();
  // A new writer begins at 1 again, with another epoch.
  post(write({ ...DISTINCT, epoch: DISTINCT.epoch + 1, seqBegin: 1, publisherTick: 1 }));
  frame();
  assert.deepEqual(seen, [7, 8, 1]);
});

test("a shared buffer for something else is not taken", () => {
  const { clock, released, frames, post } = fixture();
  for (const other of [null, "clock", {}, { utai: "tiles" }]) post(numbered(1), other);
  assert.equal(clock.buffer(), null);
  assert.deepEqual([released.length, frames.size], [0, 0]);
});
