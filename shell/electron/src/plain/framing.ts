// SPDX-License-Identifier: GPL-3.0-or-later
// The frames of a pipe: a header with Content-Length, an empty line, and the body (docs/dev/protocol.md).
import { checkRecord } from "../../../../ui/src/bridge/clockRecord.ts";
import type { RecordCheck } from "../../../../ui/src/bridge/clockRecord.ts";
import { RECORD_BYTES } from "../../../../ui/src/generated/protocol/clock.ts";
import {
  CLOCK_CONTENT_TYPE,
  IPC_FRAME_MALFORMED,
  IPC_MESSAGE_TOO_LARGE,
  JSON_CONTENT_TYPE,
} from "../../../../ui/src/generated/protocol/constants.ts";

/** With the empty line. */
const MAX_HEADER_BYTES = 8192;
/** The Rust processes read the length into 32 bits. */
const MAX_LENGTH = 2 ** 32 - 1;
/** A part can be one byte of a chunk and keeps the whole chunk, so this many parts of a body are joined. */
const MAX_PARTS = 1024;
const HEADER_END = "\r\n\r\n";
const NOTHING = Buffer.alloc(0);

/** The names that the Rust processes give the checks of a clock record. */
const CLOCK_FAULTS: Record<Exclude<RecordCheck, "ok">, string> = {
  magic: "Magic",
  version: "Version",
  size: "Size",
  sequence: "Sequence",
  reserved: "Reserved",
  checksum: "Crc",
};

export interface FramingError {
  readonly kind: "error";
  readonly code: typeof IPC_FRAME_MALFORMED | typeof IPC_MESSAGE_TOO_LARGE;
  readonly detail: string;
  /** The position in the stream is lost, so nothing that follows can be read. */
  readonly fatal: boolean;
  /** Bytes of the body, received or announced; 0 when the header is broken. */
  readonly bytes: number;
}
export type Frame =
  | { readonly kind: "json" | "clock"; readonly body: Buffer; readonly bytes: number }
  | FramingError;

/** The error about a body of so many bytes, which is not read. */
export function tooLarge(bytes: number): FramingError {
  return { ...framingError("message exceeds configured maximum", bytes), code: IPC_MESSAGE_TOO_LARGE };
}

/** Header and body in one buffer, so that one write stands for one frame. */
export function encodeFrame(body: string): Buffer {
  return Buffer.from(`Content-Length: ${Buffer.byteLength(body)}${HEADER_END}${body}`);
}

interface Body {
  readonly size: number;
  readonly contentType: string | undefined;
  remaining: number;
  /** Undefined for a body that is too large: it is skipped and not kept. */
  parts: Buffer[] | undefined;
}

/** Cuts a stream into frames. It keeps parts of the chunks until their frame is whole, so a chunk must not be reused. */
export class Decoder {
  readonly #maxBytes: number;
  #header: Buffer = NOTHING;
  #body: Body | undefined;
  #stopped = false;

  constructor(maxBytes: number) {
    this.#maxBytes = maxBytes;
  }

  /** The frames that this chunk completes; the stream may be split anywhere. */
  feed(chunk: Buffer): Frame[] {
    const frames: Frame[] = [];
    let rest = chunk;
    while (rest.length > 0 && !this.#stopped) {
      rest = this.#body === undefined ? this.#readHeader(rest, frames) : this.#readBody(this.#body, rest, frames);
    }
    return frames;
  }

  /**
   * The stream has ended. Gives what it cut off, once: `received` are the bytes of the body that came, and undefined for
   * a body that was too large, whose error has already spoken for the whole frame.
   */
  finish(): { readonly detail: string; readonly received: number | undefined } | undefined {
    const body = this.#body;
    if (this.#stopped || (body === undefined && this.#header.length === 0)) return undefined;
    this.#header = NOTHING;
    this.#body = undefined;
    let received: number | undefined = 0;
    if (body !== undefined) received = body.parts === undefined ? undefined : body.size - body.remaining;
    return { detail: "truncated frame at end of stream", received };
  }

  #readHeader(chunk: Buffer, frames: Frame[]): Buffer {
    const held = this.#header.length;
    const room = chunk.subarray(0, MAX_HEADER_BYTES - held);
    const header = held === 0 ? room : Buffer.concat([this.#header, room]);
    const end = header.indexOf(HEADER_END);
    if (end < 0) {
      if (held + chunk.length > MAX_HEADER_BYTES) return this.#stop("header exceeds limit", frames);
      this.#header = header;
      return NOTHING;
    }
    const parsed = parseHeader(header.subarray(0, end));
    if (typeof parsed === "string") return this.#stop(parsed, frames);
    this.#header = NOTHING;
    const { size, contentType } = parsed;
    if (size === 0) {
      frames.push(toFrame(NOTHING, contentType));
    } else {
      const skipped = size > this.#maxBytes;
      if (skipped) frames.push(tooLarge(size));
      this.#body = { size, contentType, remaining: size, parts: skipped ? undefined : [] };
    }
    return chunk.subarray(end + HEADER_END.length - held);
  }

  #readBody(body: Body, chunk: Buffer, frames: Frame[]): Buffer {
    const part = chunk.subarray(0, body.remaining);
    body.remaining -= part.length;
    body.parts?.push(part);
    if (body.parts?.length === MAX_PARTS) body.parts = [Buffer.concat(body.parts)];
    if (body.remaining === 0) {
      this.#body = undefined;
      if (body.parts !== undefined) frames.push(toFrame(Buffer.concat(body.parts), body.contentType));
    }
    return chunk.subarray(part.length);
  }

  #stop(detail: string, frames: Frame[]): Buffer {
    this.#stopped = true;
    frames.push({ ...framingError(detail, 0), fatal: true });
    return NOTHING;
  }
}

function framingError(detail: string, bytes: number): FramingError {
  return { kind: "error", code: IPC_FRAME_MALFORMED, detail, fatal: false, bytes };
}

/** Reads the lines of a header, without the empty one. A text says what is wrong with it. */
function parseHeader(header: Buffer): Pick<Body, "size" | "contentType"> | string {
  if (header.some((byte) => byte > 0x7f)) return "header is not ASCII";
  let size: number | undefined;
  let contentType: string | undefined;
  for (const line of header.toString("latin1").split("\r\n")) {
    const colon = line.indexOf(":");
    if (colon < 0) return "header requires colon";
    const name = line.slice(0, colon).toLowerCase();
    const value = line.slice(colon + 1).trim();
    if (name === "content-length") {
      if (size !== undefined || !/^[0-9]+$/.test(value)) return "invalid or duplicate content length";
      size = Number(value);
      if (size > MAX_LENGTH) return "content length overflow";
    } else if (name === "content-type") {
      if (contentType !== undefined) return "duplicate content type";
      contentType = value;
    } else if (!/^[a-z0-9-]+$/.test(name)) {
      return "invalid header name";
    }
  }
  return size === undefined ? "missing content length" : { size, contentType };
}

function toFrame(body: Buffer, contentType: string | undefined): Frame {
  if (contentType === CLOCK_CONTENT_TYPE) {
    if (body.length !== RECORD_BYTES) return framingError("clock frame must contain 128 bytes", body.length);
    const check = checkRecord(new DataView(body.buffer, body.byteOffset, body.length));
    if (check !== "ok") return framingError(`invalid clock snapshot: ${CLOCK_FAULTS[check]}`, body.length);
    return { kind: "clock", body, bytes: body.length };
  }
  if (contentType !== undefined && contentType !== "application/json" && contentType !== JSON_CONTENT_TYPE) {
    return framingError("unsupported content type", body.length);
  }
  if (body.toString("latin1", 0, 4) === "UTCK") {
    return framingError("binary clock has wrong content type", body.length);
  }
  return { kind: "json", body, bytes: body.length };
}
