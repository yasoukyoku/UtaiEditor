// SPDX-License-Identifier: GPL-3.0-or-later
// Tests of the runtime tripwire (UI lint rule 11) on fake global objects. Run with: node --test (Node strips the
// types; tsconfig.test.json checks them).
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  GUARDED_GLOBALS,
  TRIPWIRE_CODE,
  TripwireError,
  installTripwire,
  type TripwireReport,
} from "../../src/tripwire/install.ts";

// Each scope gets its own media class, as each window and worker has its own prototypes.
function mediaClass() {
  return class FakeMedia {
    muted = false;
    dataset: Record<string, string> = {};
    play(): Promise<string> {
      return Promise.resolve("played");
    }
  };
}

function fakeScope() {
  const FakeMedia = mediaClass();
  const navigatorPrototype = {};
  Object.defineProperty(navigatorPrototype, "mediaDevices", {
    configurable: true,
    get: () => ({ real: true }),
  });
  const scope: Record<string, unknown> = {
    AudioContext: class {},
    HTMLMediaElement: FakeMedia,
    navigator: Object.create(navigatorPrototype),
  };
  return { scope, navigatorPrototype, FakeMedia };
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

test("release: access returns undefined and still reports", () => {
  const { scope } = fakeScope();
  const reports = install(scope, false);
  assert.equal(scope["AudioContext"], undefined);
  assert.equal(scope["speechSynthesis"], undefined);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["AudioContext", "speechSynthesis"],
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
    markedOnly.dataset["utaiClockSlave"] = "1";
    await assert.rejects(markedOnly.play(), TripwireError);
    const slave = new FakeMedia();
    slave.muted = true;
    slave.dataset["utaiClockSlave"] = "1";
    assert.equal(await slave.play(), "played");
    assert.equal(reports.filter((r) => r.api === "HTMLMediaElement.prototype.play").length, 3, `strict ${strict}`);
  }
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
