// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import fs from "node:fs";
import net from "node:net";
import test from "node:test";
import { errorObject } from "../src/plain/errors.ts";
import { english, line, panicFields } from "../src/plain/log.ts";
import type { EventName, Head } from "../src/plain/log.ts";
import {
  METHOD_TYPES,
  SHELL_PIN_CHECK,
  SHELL_REFUSED,
  SHELL_RENDERER_GONE,
  SHELL_UI_AUDIO_EMITTED,
} from "../../../ui/src/generated/protocol/methods.ts";

const RUN = "0123456789abcdef0123456789abcdef";
const DRIVE = "X:";
const PIPE = `\\\\.\\pipe\\utai-${RUN}-core`;
const HEAD: Head = { time: Date.UTC(2026, 0, 31, 14, 35, 1, 123), pid: 7, run: RUN, role: "shell" };
process.env.TZ = "Asia/Kolkata";

/** The fields that a line has for these. */
function logged(fields: object): Record<string, unknown> {
  return JSON.parse(line(HEAD, "core.unreachable", fields)).f;
}

// The file is the guardian's: it puts every line of stdout into it.
test("events go to the file of the instance and not to stderr", () => {
  assert.equal(
    line(HEAD, "window.opened", { window: "main", kind: "\u{6df7}\n" }),
    `{"t":"2026-01-31T20:05:01.123+05:30","lvl":"info","role":"shell","pid":7,"tid":0,"run":"${RUN}",` +
      '"evt":"window.opened","msg":"A window was opened.","f":{"window":"main","kind":"\u{6df7}\\n"}}',
  );
  const error = errorObject("SHELL_WINDOW_FAILED", {}, "no window");
  const failed = JSON.parse(line(HEAD, "shell.failed", { error }));
  assert.deepEqual([failed.lvl, failed.code, failed.f], ["error", "SHELL_WINDOW_FAILED", { error }]);
  // An error that is a text has no code, and a code that is a number is none of ours.
  for (const error of ["gone", { code: 7 }]) {
    assert.ok(!("code" in JSON.parse(line(HEAD, "page.notReached", { error }))));
  }
});

test("the time is local and has the offset of its moment", () => {
  const zone = process.env.TZ;
  const july = Date.UTC(2026, 6, 31, 14, 35, 1, 123);
  for (const [name, time, t] of [
    ["America/Los_Angeles", HEAD.time, "2026-01-31T06:35:01.123-08:00"],
    ["America/Los_Angeles", july, "2026-07-31T07:35:01.123-07:00"],
    ["America/St_Johns", HEAD.time, "2026-01-31T11:05:01.123-03:30"],
    ["UTC", HEAD.time, "2026-01-31T14:35:01.123+00:00"],
    ["Australia/Darwin", HEAD.time, "2026-02-01T00:05:01.123+09:30"],
  ] as const) {
    process.env.TZ = name;
    assert.equal(JSON.parse(line({ ...HEAD, time }, "shell.policies", {})).t, t);
  }
  process.env.TZ = zone;
});

test("every event of the shell is described", () => {
  const folder = new URL("../src/", import.meta.url);
  const sources = fs.readdirSync(folder, { recursive: true, encoding: "utf8" }).filter((name) => name.endsWith(".ts"));
  // The sources name these by their constants.
  const names = new Set<string>([SHELL_PIN_CHECK, SHELL_REFUSED, SHELL_RENDERER_GONE, SHELL_UI_AUDIO_EMITTED]);
  for (const name of sources) {
    const text = fs.readFileSync(new URL(name.replaceAll("\\", "/"), folder), "utf8");
    for (const [, event = ""] of text.matchAll(/["'`]((?:shell|window|page|guardian|clock|core|link)\.[a-z][A-Za-z]*)["'`]/g)) {
      if (!Object.hasOwn(METHOD_TYPES, event)) names.add(event);
    }
  }
  assert.ok(names.size >= 35, [...names].join(" "));
  for (const name of names) {
    const { msg } = JSON.parse(line(HEAD, name as EventName, {}));
    assert.match(msg, /^[A-Z][\x20-\x7e]+\.$/, name);
  }
  // @ts-expect-error The compiler refuses an event that the table does not have, here one that shell B cannot log.
  assert.throws(() => line(HEAD, "core.linkNotStarted", {}));
});

test("every event has the level of its weight", () => {
  const events = {
    error: ["shell.panic", "shell.failed", "shell.refused", "shell.uiAudioEmitted", "core.linkFailed"],
    warn: [
      "shell.rendererGone",
      "window.notShown",
      "window.navigationBlocked",
      "window.popupBlocked",
      "window.permissionDenied",
      "page.messageDropped",
      "page.heldDropped",
      "page.notReached",
      "guardian.notSent",
      "clock.lost",
      "core.disabled",
      "core.unreachable",
      "core.lost",
      "core.protocolError",
      "core.notificationDropped",
      "core.requestRefused",
      "core.clockDropped",
      "core.notSent",
      "core.evicted",
    ],
    info: [
      "shell.policies",
      "shell.pinCheck",
      "shell.engineFeatures",
      "shell.accessibility",
      "shell.engineMade",
      "window.opened",
      "window.shown",
      "window.closed",
      "page.loaded",
      "page.replaced",
      "page.notificationsMissed",
      "page.answerDropped",
      "clock.connected",
      "clock.unreachable",
      "core.connected",
      "core.closed",
      "link.stats",
    ],
  } as const;
  for (const [level, names] of Object.entries(events)) {
    for (const name of names) assert.equal(JSON.parse(line(HEAD, name, {})).lvl, level, name);
  }
});

test("the accessibility features of the engine have a line of their own", () => {
  const features = ["nativeAPIs", "webContents"];
  const { lvl, evt, msg, f } = JSON.parse(line(HEAD, "shell.accessibility", { features }));
  assert.deepEqual(
    { lvl, evt, msg, f },
    {
      lvl: "info",
      evt: "shell.accessibility",
      msg: "The web engine has these accessibility features turned on.",
      f: { features },
    },
  );
});

test("no line carries the path of a pipe or a run id outside its field", () => {
  const other = "fedcba9876543210fedcba9876543210";
  const fields = {
    given: PIPE,
    error: errorObject("IPC_CONNECTION_FAILED", { component: PIPE, os_error: 2 }, `server run id ${other} differs`),
    list: [{ text: `connect ENOENT ${PIPE}` }, `//./pipe/utai-${RUN}-core then`, '{"x":"\\\\\\\\?\\\\PIPE\\\\a"}'],
  };
  assert.deepEqual(logged(fields), {
    given: "[pipe]",
    error: errorObject("IPC_CONNECTION_FAILED", { component: "[pipe]", os_error: 2 }, "server run id [run id] differs"),
    list: [{ text: "connect ENOENT [pipe]" }, "[pipe] then", '{"x":"\\\\[pipe]"}'],
  });
  // Each of them goes, in any case, and from the names of fields as well.
  const twice = { [`at ${PIPE}`]: `${PIPE} ${PIPE} ${RUN.toUpperCase()} expected ${other}`, in: { [RUN]: 1 } };
  assert.deepEqual(logged(twice), { "at [pipe]": "[pipe] [pipe] [run id] expected [run id]", in: { "[run id]": 1 } });
  // A longer number is no run id, and neither is the id of a page.
  const others = { hash: RUN + RUN, page: "01234567-89ab-cdef-0123-456789abcdef" };
  assert.deepEqual(logged(others), others);
  // Nor does a cut leave a part of one.
  assert.deepEqual(logged({ text: `${"x".repeat(2030)} ${RUN}` }), { text: `${"x".repeat(2030)} [run id]` });
});

test("the systems text is left out at any depth", async () => {
  const socket = net.connect(PIPE);
  const error = await new Promise<Error>((resolve) => socket.once("error", resolve));
  assert.ok(error.message.includes(RUN));
  assert.equal(english(error), "Error ENOENT (connect)");
  // An error among the fields has its path in `address` too.
  const text = line(HEAD, "shell.panic", { ...panicFields(error), errors: [error, { error }] });
  assert.deepEqual(JSON.parse(text).f.errors[0].address, "[pipe]");
  assert.ok(!text.includes("connect ENOENT") && text.split(RUN).length === 2, text);
});

test("an error is told in words without a path of the machine", () => {
  assert.equal(english(new RangeError("too long")), "RangeError: too long");
  assert.equal(english("thrown text"), "thrown text");
  for (const odd of [undefined, null, 7, {}]) assert.equal(english(odd), "panic without message");
  // The message of an error with a code is not ours.
  const coded = Object.assign(new TypeError("Received x"), { code: "ERR_INVALID_ARG_TYPE" });
  assert.equal(english(coded), "TypeError ERR_INVALID_ARG_TYPE");
  assert.equal(english(Object.assign(new Error("m"), { code: 7 })), "Error: m");
  for (const path of [
    `${DRIVE}\\a b (c)\\d.js`,
    `${DRIVE.toLowerCase()}/a b/c`,
    "\\\\server\\share\\a b",
    "//server/share/a b",
    `file:///${DRIVE}/a%20b.js`,
    "file://server/share/a.js",
  ]) {
    // An apostrophe can be part of a path, so the rest of the line goes with it.
    assert.equal(english(new Error(`no '${path}'s x' here\nmore`)), "Error: no '[path]\nmore");
    assert.equal(english(`no ${path}`), "no [path]");
  }
  // An address of the UI is no path.
  assert.equal(english("utai-ui://app/index.html"), "utai-ui://app/index.html");
});

test("the location is the first frame of our own code, without its folder", () => {
  const folder = `${DRIVE}\\a b (c)\\resources\\app.asar`;
  const { message, location } = panicFields(new Error("here"));
  assert.equal(message, "Error: here");
  assert.match(location ?? "", /^log\.test\.ts:\d+:\d+$/);

  const error = new Error("x");
  const foreign = [
    "Error: x",
    "    at node:internal/process/task_queues:95:5",
    "    at Socket.emit (node:events:518:28)",
    "    at WebContents.<anonymous> (node:electron/js2c/browser_init:2:87204)",
    "    at new Promise (<anonymous>)",
    "    at async node:internal/modules/run_main:1:2",
  ];
  const own = [
    `    at async Object.start (${folder}\\main.cjs:12:34)`,
    `    at ${folder}\\main.cjs:56:78`,
  ];
  error.stack = [...foreign, ...own].join("\n");
  assert.equal(panicFields(error).location, "main.cjs:12:34");
  error.stack = [...foreign, own[1]].join("\n");
  assert.equal(panicFields(error).location, "main.cjs:56:78");
  error.stack = foreign.join("\n");
  assert.equal(panicFields(error).location, null);
  assert.deepEqual(panicFields("text"), { message: "text", location: null });
  assert.deepEqual(panicFields(undefined), { message: "panic without message", location: null });
});

test("a long text is cut and says so", () => {
  const fits = "x".repeat(2048);
  assert.deepEqual(logged({ list: [{ fits, long: `${fits}y` }] }), { list: [{ fits, long: `${fits} [cut]` }] });
});

test("a line stays valid for the guardian when a text has half a character", () => {
  const texts = logged({ cut: `${"x".repeat(2047)}\u{1f3b5}`, lone: "a\ud83cb", whole: "\u{1f3b5}" });
  assert.deepEqual(texts, { cut: `${"x".repeat(2047)}\ufffd [cut]`, lone: "a\ufffdb", whole: "\u{1f3b5}" });
});

test("a line that is too long keeps its event and its code and says how much it lost", () => {
  const error = errorObject("IPC_FRAME_MALFORMED", { component: "core" }, "");
  // Characters of three bytes: the limit is one of bytes.
  const list = [...Array<string>(42).fill("\u{6df7}".repeat(2048)), "x".repeat(2048)];
  const withLast = (length: number) => ({ error, list: [...list, "x".repeat(length)] });
  const limit = 256 * 1024;
  const room = limit - Buffer.byteLength(line(HEAD, "core.protocolError", withLast(0)));
  const longest = line(HEAD, "core.protocolError", withLast(room));
  assert.equal(Buffer.byteLength(longest), limit);
  assert.deepEqual(JSON.parse(longest).f, withLast(room));

  const cut = JSON.parse(line(HEAD, "core.protocolError", withLast(room + 1)));
  assert.deepEqual(cut.f, { cutBytes: Buffer.byteLength(JSON.stringify(withLast(room + 1))) });
  assert.deepEqual([cut.lvl, cut.evt, cut.code], ["warn", "core.protocolError", "IPC_FRAME_MALFORMED"]);
});
