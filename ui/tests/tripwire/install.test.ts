// SPDX-License-Identifier: GPL-3.0-or-later
// Tests of the runtime tripwire (UI lint rule 11) on fake global objects. Run with: node --test (Node strips the
// types; tsconfig.test.json checks them).
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  FRAME_ELEMENTS,
  FRAME_MEMBERS,
  GUARDED_GLOBALS,
  TRIPWIRE_CODE,
  TripwireError,
  installTripwire,
  type TripwireReport,
} from "../../src/tripwire/install.ts";

// Each scope gets its own classes, as each window and worker has its own prototypes. As in a browser, muted is an
// accessor of the media prototype and getAttribute a method of the element prototype.
function elementClasses() {
  class FakeElement {
    readonly nodeType = 1;
    readonly tagName: string = "DIV";
    readonly attributes = new Map<string, string>();
    getAttribute(name: string): string | null {
      return this.attributes.get(name) ?? null;
    }
    setAttribute(name: string, value: string): void {
      this.attributes.set(name, value);
    }
  }
  class FakeMedia extends FakeElement {
    #muted = false;
    get muted(): boolean {
      return this.#muted;
    }
    set muted(value: boolean) {
      this.#muted = value;
    }
    play(): Promise<string> {
      return Promise.resolve("played");
    }
  }
  return { FakeElement, FakeMedia };
}

function fakeScope() {
  const { FakeElement, FakeMedia } = elementClasses();
  const navigatorPrototype = {};
  Object.defineProperty(navigatorPrototype, "mediaDevices", {
    configurable: true,
    get: () => ({ real: true }),
  });
  const scope: Record<string, unknown> = {
    AudioContext: class {},
    Element: FakeElement,
    HTMLMediaElement: FakeMedia,
    navigator: Object.create(navigatorPrototype),
  };
  return { scope, navigatorPrototype, FakeMedia };
}

// A dedicated worker's scope: no DOM classes, no document, and a navigator without mediaDevices.
function workerScope() {
  const scope: Record<string, unknown> = { navigator: Object.create({ userAgent: "worker" }) };
  return scope;
}

function install(scope: Record<string, unknown>, strict: boolean) {
  const reports: TripwireReport[] = [];
  installTripwire(scope as unknown as typeof globalThis, { strict, report: (r) => reports.push(r) });
  return reports;
}

test("the guarded list is the 55 names of rule 1, without duplicates", () => {
  assert.equal(GUARDED_GLOBALS.length, 55);
  assert.equal(new Set(GUARDED_GLOBALS).size, 55);
  assert.ok(GUARDED_GLOBALS.includes("AudioContext") && GUARDED_GLOBALS.includes("RTCPeerConnection"));
});

test("strict: every guarded global throws and reports, whether it existed before or not", () => {
  const { scope } = fakeScope();
  const reports = install(scope, true);
  assert.equal(reports.length, 0, "installing reports nothing when every global is replaceable");
  for (const name of GUARDED_GLOBALS) {
    assert.throws(
      () => scope[name],
      (error: unknown) => error instanceof TripwireError && error.code === TRIPWIRE_CODE && error.api === name,
      name,
    );
  }
  assert.deepEqual(
    reports.map((r) => r.api),
    [...GUARDED_GLOBALS],
  );
  assert.ok(reports.every((r) => r.code === TRIPWIRE_CODE && r.stack.includes("TripwireError")));
});

test("release: every guarded global returns undefined and still reports", () => {
  const { scope } = fakeScope();
  const reports = install(scope, false);
  for (const name of GUARDED_GLOBALS) {
    assert.equal(scope[name], undefined, name);
  }
  assert.equal((scope["navigator"] as { mediaDevices: unknown }).mediaDevices, undefined);
  assert.deepEqual(
    reports.map((r) => r.api),
    [...GUARDED_GLOBALS, "navigator.mediaDevices"],
  );
});

test("a guarded global cannot be assigned or redefined", () => {
  const { scope } = fakeScope();
  const reports = install(scope, false);
  scope["AudioContext"] = class {};
  assert.equal(scope["AudioContext"], undefined);
  assert.throws(() => Object.defineProperty(scope, "AudioContext", { value: 1 }), TypeError);
  assert.throws(() => delete scope["AudioContext"], TypeError);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["AudioContext", "AudioContext"],
  );
});

test("navigator.mediaDevices trips on the prototype and on the instance", () => {
  const { scope, navigatorPrototype } = fakeScope();
  const reports = install(scope, true);
  assert.throws(() => (scope["navigator"] as { mediaDevices: unknown }).mediaDevices, TripwireError);
  assert.throws(() => Reflect.get(navigatorPrototype, "mediaDevices"), TripwireError);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["navigator.mediaDevices", "navigator.mediaDevices"],
  );
});

test("a worker scope installs without reports, and every guarded name and navigator.mediaDevices trip", () => {
  const scope = workerScope();
  const reports = install(scope, true);
  assert.equal(reports.length, 0);
  for (const name of GUARDED_GLOBALS) {
    assert.throws(() => scope[name], TripwireError, name);
  }
  assert.throws(() => (scope["navigator"] as { mediaDevices: unknown }).mediaDevices, TripwireError);
  assert.equal(reports.length, GUARDED_GLOBALS.length + 1);
});

test("play() rejects unless the element is muted and marked as the clock slave", async () => {
  for (const strict of [true, false]) {
    const { scope, FakeMedia } = fakeScope();
    const reports = install(scope, strict);
    const plain = new FakeMedia();
    await assert.rejects(plain.play(), TripwireError);
    const mutedOnly = new FakeMedia();
    mutedOnly.muted = true;
    await assert.rejects(mutedOnly.play(), TripwireError);
    const markedOnly = new FakeMedia();
    markedOnly.setAttribute("data-utai-clock-slave", "1");
    await assert.rejects(markedOnly.play(), TripwireError);
    const slave = new FakeMedia();
    slave.muted = true;
    slave.setAttribute("data-utai-clock-slave", "1");
    assert.equal(await slave.play(), "played");
    assert.equal(reports.filter((r) => r.api === "HTMLMediaElement.prototype.play").length, 3, `strict ${strict}`);
  }
});

test("play() reads muted and the clock-slave mark through the native accessors, not the element's own", async () => {
  const { scope, FakeMedia } = fakeScope();
  const reports = install(scope, false);
  const shadowedMuted = new FakeMedia();
  Object.defineProperty(shadowedMuted, "muted", { value: true });
  shadowedMuted.setAttribute("data-utai-clock-slave", "1");
  await assert.rejects(shadowedMuted.play(), TripwireError);
  const shadowedMark = new FakeMedia();
  shadowedMark.muted = true;
  Object.defineProperty(shadowedMark, "getAttribute", { value: () => "1" });
  await assert.rejects(shadowedMark.play(), TripwireError);
  assert.equal(reports.length, 2);
});

test("play() of a strict build rejects instead of throwing synchronously", () => {
  const { scope, FakeMedia } = fakeScope();
  install(scope, true);
  const result = new FakeMedia().play();
  assert.ok(result instanceof Promise);
  result.catch(() => undefined);
});

test("installing twice changes nothing", () => {
  const { scope } = fakeScope();
  const reports = install(scope, true);
  assert.doesNotThrow(() => install(scope, true));
  assert.throws(() => scope["AudioContext"], TripwireError);
  assert.equal(reports.length, 1);
});

test("a global that cannot be replaced is reported during installation, and the others are still guarded", () => {
  const { scope } = fakeScope();
  Object.defineProperty(scope, "AudioContext", { value: "locked", configurable: false });
  const reports = install(scope, true);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["AudioContext (not replaceable)"],
  );
  assert.equal(scope["AudioContext"], "locked");
  assert.throws(() => scope["OfflineAudioContext"], TripwireError);
});

test("a failing reporter does not hide the access", () => {
  const { scope } = fakeScope();
  installTripwire(scope as unknown as typeof globalThis, {
    strict: true,
    report: () => {
      throw new Error("reporter failed");
    },
  });
  assert.throws(() => scope["AudioContext"], TripwireError);
});

test("a play() that cannot be replaced is reported during installation", () => {
  const { scope, FakeMedia } = fakeScope();
  Object.defineProperty(FakeMedia.prototype, "play", { configurable: false, value: () => Promise.resolve("raw") });
  const reports = install(scope, true);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["HTMLMediaElement.prototype.play (not replaceable)"],
  );
  assert.throws(() => scope["AudioContext"], TripwireError);
});

interface FakeNode {
  readonly nodeType: number;
  readonly tagName: string;
  matches(selector: string): boolean;
  querySelectorAll(selector: string): FakeNode[];
  remove(): void;
}

// A window with frame element classes (functions with a prototype, as in a browser), a document and a
// MutationObserver whose callback the test calls.
function windowScope() {
  const { scope } = fakeScope();
  const framePrototypes = new Map<string, object>();
  for (const name of FRAME_ELEMENTS) {
    const FrameClass = class {};
    const prototype = FrameClass.prototype as object;
    Object.defineProperty(prototype, "contentWindow", { configurable: true, get: () => ({ AudioContext: class {} }) });
    Object.defineProperty(prototype, "contentDocument", { configurable: true, get: () => ({}) });
    Object.defineProperty(prototype, "getSVGDocument", { configurable: true, writable: true, value: () => ({}) });
    framePrototypes.set(name, prototype);
    scope[name] = FrameClass;
  }
  const removed: string[] = [];
  const node = (tagName: string, children: FakeNode[] = []): FakeNode => ({
    nodeType: 1,
    tagName,
    matches: (selector: string) => selector.split(", ").includes(tagName.toLowerCase()),
    querySelectorAll(selector: string): FakeNode[] {
      return children.flatMap((child) => [...(child.matches(selector) ? [child] : []), ...child.querySelectorAll(selector)]);
    },
    remove: () => removed.push(tagName),
  });
  const initialFrame = node("IFRAME");
  const documentNode = { ...node("#document", [node("BODY", [initialFrame])]), nodeType: 9 };
  let callback: ((records: { addedNodes: unknown[] }[]) => void) | null = null;
  scope["document"] = documentNode;
  scope["MutationObserver"] = class {
    constructor(observer: (records: { addedNodes: unknown[] }[]) => void) {
      callback = observer;
    }
    observe(target: unknown, init: { childList: boolean; subtree: boolean }) {
      assert.equal(target, documentNode);
      assert.deepEqual(init, { childList: true, subtree: true });
    }
  };
  return { scope, framePrototypes, node, removed, added: (nodes: unknown[]) => callback?.([{ addedNodes: nodes }]) };
}

test("the frame accessors trip, because the tripwire does not reach a child window", () => {
  for (const strict of [true, false]) {
    const { scope, framePrototypes } = windowScope();
    const reports = install(scope, strict);
    for (const name of FRAME_ELEMENTS) {
      const prototype = framePrototypes.get(name);
      assert.ok(prototype != null, name);
      for (const member of FRAME_MEMBERS) {
        const read = (): unknown => Reflect.get(prototype, member);
        if (strict) {
          assert.throws(read, TripwireError, `${name}.${member}`);
        } else {
          assert.equal(read(), undefined, `${name}.${member}`);
        }
      }
    }
    const frameReports = reports.filter((r) => r.api.includes(".prototype."));
    assert.equal(frameReports.length, FRAME_ELEMENTS.length * FRAME_MEMBERS.length, `strict ${strict}`);
  }
});

test("frame elements are reported and removed at installation and when they enter the document", () => {
  const { scope, node, removed, added } = windowScope();
  const reports = install(scope, true);
  assert.deepEqual(removed, ["IFRAME"], "the frame that was there before installation");
  added([node("FRAME"), node("DIV", [node("SECTION", [node("EMBED")])]), node("SPAN")]);
  added([{ nodeType: 3 }]);
  assert.deepEqual(removed, ["IFRAME", "FRAME", "EMBED"]);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["<iframe> element", "<frame> element", "<embed> element"],
  );
});
