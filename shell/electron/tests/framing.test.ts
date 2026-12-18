// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import test from "node:test";
import { setImmediate } from "node:timers/promises";
import { setFlagsFromString } from "node:v8";
import { runInNewContext } from "node:vm";
import { CLOCK_CONTENT_TYPE, JSON_CONTENT_TYPE } from "../../../ui/src/generated/protocol/constants.ts";
import { Endpoint } from "../src/plain/endpoint.ts";
import { Decoder, encodeFrame } from "../src/plain/framing.ts";
import type { Frame } from "../src/plain/framing.ts";

const VECTORS = new URL("../../../protocol/vectors/", import.meta.url);
const GOOD = encodeFrame("{}");
const MALFORMED = "IPC_FRAME_MALFORMED";
const TOO_LARGE = "IPC_MESSAGE_TOO_LARGE";

const bytes = (...parts: (string | Buffer)[]) => Buffer.concat(parts.map((part) => Buffer.from(part)));

function chunks(wire: Buffer, width: number): Buffer[] {
  const parts: Buffer[] = [];
  for (let at = 0; at < wire.length; at += width) parts.push(wire.subarray(at, at + width));
  return parts;
}

/** Frees what nothing holds any more. */
function collect(): void {
  setFlagsFromString("--expose-gc");
  (runInNewContext("gc") as () => void)();
}

/** A body that arrived, or the code of an error, with a mark for a fatal one. */
function outcome(frame: Frame): string {
  if (frame.kind === "error") return frame.fatal ? `fatal ${frame.code}` : frame.code;
  return `${frame.kind} ${frame.body.toString("latin1")}`;
}
const decode = (decoder: Decoder, parts: Buffer[]) => parts.flatMap((part) => decoder.feed(part)).map(outcome);

/** The one error about this header, which every split of the stream must give. */
function headerFault(header: string | Buffer): string {
  const [frame, ...more] = new Decoder(128).feed(bytes(header, "\r\n\r\n", GOOD));
  assert.ok(frame?.kind === "error" && frame.fatal && frame.code === MALFORMED && more.length === 0, String(header));
  return frame.detail;
}

test("a frame counts its body in bytes and is one buffer", () => {
  assert.equal(encodeFrame('{"a":"\u20ac"}').toString(), 'Content-Length: 11\r\n\r\n{"a":"\u20ac"}');
});

test("framing positive controls and all chunk boundaries", () => {
  for (let split = 0; split <= GOOD.length; split++) {
    const decoder = new Decoder(20);
    assert.deepEqual(decode(decoder, [GOOD.subarray(0, split), GOOD.subarray(split)]), ["json {}"], `split ${split}`);
    assert.equal(decoder.finish(), undefined);
  }
  const typed = (type: string) => bytes(`content-TYPE:  ${type} \r\nX-Other: 1\r\nCONTENT-length: 0002\r\n\r\n{}`);
  for (const type of ["application/json", JSON_CONTENT_TYPE]) {
    assert.deepEqual(decode(new Decoder(20), [typed(type)]), ["json {}"], type);
  }
  for (const type of ["Application/json", "", "application/json; charset=utf-8"]) {
    assert.deepEqual(decode(new Decoder(20), [typed(type)]), [MALFORMED], type);
  }
});

test("checked in vectors match writer and all decoders", () => {
  const names = readdirSync(VECTORS).filter((name) => /^(frame|binary)-.*\.bin$/.test(name));
  assert.equal(names.length, 8);
  for (const name of names) {
    const wire = readFileSync(new URL(name, VECTORS));
    const expected = JSON.parse(readFileSync(new URL(name.replace(".bin", ".json"), VECTORS), "utf8")) as {
      maxBytes: number;
      results: string[];
    };
    for (const width of [1, 7, 1024]) {
      const decoder = new Decoder(expected.maxBytes);
      const results = chunks(wire, width)
        .flatMap((chunk) => decoder.feed(chunk))
        .map((frame) => (frame.kind === "error" ? frame.code : frame.kind));
      if (decoder.finish() !== undefined) results.push(MALFORMED);
      assert.deepEqual(results, expected.results, `${name}, width ${width}`);
    }
  }
});

test("fatal headers stop at every chunk boundary", () => {
  const cases = [
    "Content-Length: no\r\n\r\n",
    "Content-Length: 4294967296\r\n\r\n",
    "Content-Length: 18446744073709551616\r\n\r\n",
    "X: value\r\n\r\n",
    "Content-Length: 1\r\nContent-Length: 1\r\n\r\n",
    "Content-Length: 1\r\nBad Header: value\r\n\r\n",
    "x".repeat(8193),
  ];
  let exercised = 0;
  for (const header of cases) {
    const wire = bytes(header, GOOD);
    for (let split = 0; split <= wire.length; split++) {
      const decoder = new Decoder(128);
      const parts = [wire.subarray(0, split), wire.subarray(split), GOOD];
      assert.deepEqual(decode(decoder, parts), [`fatal ${MALFORMED}`], `${header.slice(0, 40)}, split ${split}`);
      // The position is lost, so the end of the stream cuts nothing off and nothing more is read.
      assert.equal(decoder.finish(), undefined);
      assert.deepEqual(decoder.feed(GOOD), []);
      exercised++;
    }
  }
  assert.ok(exercised > 8000);
});

test("each rule of a header has its text", () => {
  for (const [header, detail] of [
    ["", "header requires colon"],
    ["Content-Length: 2\r\nno colon", "header requires colon"],
    [Buffer.from("Content-Length: 2\r\nX: \xe9", "latin1"), "header is not ASCII"],
    ["Content-Length:", "invalid or duplicate content length"],
    ["Content-Length: -1", "invalid or duplicate content length"],
    ["Content-Length: 1.0", "invalid or duplicate content length"],
    ["Content-Length: 0x2", "invalid or duplicate content length"],
    ["Content-Length: +2", "invalid or duplicate content length"],
    ["Content-Length: 2\r\ncontent-length: 2", "invalid or duplicate content length"],
    ["Content-Length: 4294967296", "content length overflow"],
    ["Content-Length : 2", "invalid header name"],
    ["Content-Length: 2\r\n: x", "invalid header name"],
    ["Content-Length: 2\r\nX_Y: x", "invalid header name"],
    ["Content-Type: application/json", "missing content length"],
    ["x".repeat(8193), "header exceeds limit"],
  ] as const) {
    assert.equal(headerFault(header), detail, String(header));
  }
});

test("usable lengths recover and truncations remain errors", () => {
  for (const [broken, code] of [
    [encodeFrame("x".repeat(129)), TOO_LARGE],
    [bytes("Content-Length: 1\r\nContent-Type: unknown\r\n\r\nx"), MALFORMED],
    [bytes(`Content-Length: 1\r\nContent-Type: ${CLOCK_CONTENT_TYPE}\r\n\r\nx`), MALFORMED],
  ] as const) {
    for (const width of [1, 7, 1024]) {
      const decoder = new Decoder(128);
      assert.deepEqual(decode(decoder, chunks(bytes(broken, GOOD), width)), [code, "json {}"], `width ${width}`);
      assert.equal(decoder.finish(), undefined);
    }
  }
  const detail = "truncated frame at end of stream";
  for (const [cut, received] of [
    ["Content-Length: 4\r\n\r\n{}", 2],
    ["Content-Length: 4\r\n\r\n", 0],
    ["Content-Length: ", 0],
    // Its error has already spoken for the whole frame.
    ["Content-Length: 4294967295\r\n\r\nxx", undefined],
  ] as const) {
    const decoder = new Decoder(128);
    assert.deepEqual(decode(decoder, [bytes(cut)]), received === undefined ? [TOO_LARGE] : []);
    assert.deepEqual(decoder.finish(), { detail, received }, cut);
    assert.equal(decoder.finish(), undefined, "a frame is cut off once");
  }
});

test("an error about a body has its size", () => {
  const sizes = (wire: Buffer) => new Decoder(128).feed(wire).map((frame) => frame.bytes);
  assert.deepEqual(sizes(bytes("Content-Length: 4294967295\r\n\r\n")), [4294967295]);
  assert.deepEqual(sizes(bytes("Content-Length: 3\r\nContent-Type: unknown\r\n\r\nabc", GOOD)), [3, 2]);
  assert.deepEqual(sizes(bytes("Content-Length: 3\r\nBroken\r\n\r\nabc")), [0]);
});

test("decoder bounds are exact", () => {
  const body = " ".repeat(10);
  // A body of exactly the limit is a frame; one byte more is skipped and reported.
  assert.deepEqual(decode(new Decoder(10), [bytes(encodeFrame(body), GOOD)]), [`json ${body}`, "json {}"]);
  assert.deepEqual(decode(new Decoder(9), [bytes(encodeFrame(body), GOOD)]), [TOO_LARGE, "json {}"]);
  // A header of 8192 bytes is read, one of 8193 bytes is fatal, in any chunking.
  for (const [total, expected] of [
    [8192, "json {}"],
    [8193, `fatal ${MALFORMED}`],
  ] as const) {
    const header = `${"Content-Length: 2\r\nX-Padding: ".padEnd(total - 4, "p")}\r\n\r\n`;
    assert.equal(header.length, total);
    const wire = bytes(header, "{}");
    for (const width of [1, 7, 4096, wire.length]) {
      assert.deepEqual(decode(new Decoder(128), chunks(wire, width)), [expected], `${total} bytes, width ${width}`);
    }
  }
});

test("oversized bodies are skipped without buffering", async () => {
  const step = 2 ** 16;
  const decoder = new Decoder(1024);
  const results = decode(decoder, [bytes(`Content-Length: ${17 * step}\r\n\r\n`)]);
  const memory = Array.from({ length: 16 }, () => {
    const chunk = Buffer.alloc(step, " ");
    results.push(...decode(decoder, [chunk]));
    return new WeakRef(chunk.buffer);
  });
  // A weak reference holds its target until the running job ends. The body is not finished yet: then it would be freed.
  await setImmediate();
  collect();
  assert.equal(memory.filter((chunk) => chunk.deref() !== undefined).length, 0, "chunks of the body that are kept");
  results.push(...decode(decoder, [Buffer.alloc(step, " "), GOOD]));
  assert.deepEqual(results, [TOO_LARGE, "json {}"]);
  // Nor are there copies of the chunks.
  decode(decoder, [bytes(`Content-Length: ${257 * step}\r\n\r\n`)]);
  const chunk = Buffer.alloc(step, " ");
  collect();
  const before = process.memoryUsage().arrayBuffers;
  for (let at = 0; at < 256; at++) decoder.feed(chunk);
  collect();
  assert.ok(process.memoryUsage().arrayBuffers - before < 16 * step);
});

test("a body in small parts does not keep all their chunks", async () => {
  const size = 3000;
  const decoder = new Decoder(size);
  decoder.feed(bytes(`Content-Length: ${size}\r\n\r\n`));
  const body = Buffer.from("abcdefghij".repeat(size / 10));
  const memory = Array.from(body.subarray(1), (_, at) => {
    const chunk = Buffer.from(new Uint8Array([body.readUInt8(at)]).buffer);
    assert.deepEqual(decoder.feed(chunk), []);
    return new WeakRef(chunk.buffer);
  });
  await setImmediate();
  collect();
  const kept = memory.filter((chunk) => chunk.deref() !== undefined).length;
  assert.ok(kept < 1024, `${kept} chunks are kept`);
  assert.deepEqual(decode(decoder, [body.subarray(size - 1)]), [`json ${body}`]);
});

test("duplicate content type is fatal", () => {
  const twice = "Content-Length: 2\r\nContent-Type: application/json\r\ncontent-type: application/json";
  assert.equal(headerFault(twice), "duplicate content type");
});

test("empty body is complete without another byte", () => {
  const wire = bytes("Content-Length: 0\r\n\r\n");
  for (let split = 0; split < wire.length; split++) {
    const decoder = new Decoder(128);
    assert.deepEqual(decoder.feed(wire.subarray(0, split)), []);
    assert.deepEqual(decode(decoder, [wire.subarray(split)]), ["json "], `split ${split}`);
    assert.equal(decoder.finish(), undefined);
  }
  // The endpoint answers it at once as unparsable.
  const [reply, error, ...more] = new Endpoint(128, () => 0, "core", "shell").feed(wire);
  assert.ok(reply?.kind === "reply" && reply.reply.kind === "error" && reply.reply.error.code === -32700);
  assert.deepEqual([error?.kind, more], ["protocolError", []]);
});

test("a clock record is told from JSON and must pass its checks", () => {
  const record = readFileSync(new URL("clock-good.bin", VECTORS));
  const frame = (type: string, body: Buffer) =>
    bytes(`Content-Length: ${body.length}\r\nContent-Type: ${type}\r\n\r\n`, body);
  const detail = (type: string, body: Buffer) => {
    const [result] = new Decoder(1024).feed(frame(type, body));
    assert.equal(result?.bytes, body.length);
    return result?.kind === "error" ? result.detail : result?.kind;
  };
  assert.equal(detail(CLOCK_CONTENT_TYPE, record), "clock");
  assert.equal(detail(CLOCK_CONTENT_TYPE, record.subarray(1)), "clock frame must contain 128 bytes");
  for (const [name, fault] of [
    ["clock-crc", "Crc"],
    ["clock-magic", "Magic"],
    ["clock-sequence", "Sequence"],
  ] as const) {
    const broken = readFileSync(new URL(`${name}.bin`, VECTORS));
    assert.equal(detail(CLOCK_CONTENT_TYPE, broken), `invalid clock snapshot: ${fault}`);
  }
  // No byte can change unnoticed, and the check of its field comes before the one of the sum.
  const changed = Array.from(record, (byte, at) => {
    const broken = Buffer.from(record);
    broken.writeUInt8(byte ^ 0xff, at);
    return detail(CLOCK_CONTENT_TYPE, broken);
  });
  const names = ["Crc", "Magic", "Reserved", "Sequence", "Size", "Version"];
  assert.deepEqual([...new Set(changed)].sort(), names.map((name) => `invalid clock snapshot: ${name}`));
  assert.equal(detail("application/json", record), "binary clock has wrong content type");
  assert.equal(detail("text/plain", record), "unsupported content type");
});
