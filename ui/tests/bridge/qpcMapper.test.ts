// SPDX-License-Identifier: GPL-3.0-or-later
// The mapping from performance.now() to QPC, against a simulated shell whose counter and delays are known.
import assert from "node:assert/strict";
import { test } from "node:test";
import { QpcOffsetMapper } from "../../src/bridge/qpcMapper.ts";

const FREQUENCY = 10_000_000;
/** The counter at page time 0 in the simulation: large, as after months of uptime. */
const ORIGIN = 90_000_000_000_000;

/** A shell that answers after the given delays in milliseconds: there and back, per round trip. */
function shell(delays: readonly (readonly [number, number] | "fail")[]) {
  const state = { ms: 500, asked: 0, origin: ORIGIN };
  return {
    state,
    now: () => state.ms,
    ask: async () => {
      const delay = delays[state.asked++ % delays.length]!;
      if (delay === "fail") throw new Error("shell unavailable");
      state.ms += delay[0];
      const qpc = Math.round(state.origin + (state.ms * FREQUENCY) / 1000);
      state.ms += delay[1];
      await Promise.resolve();
      return { qpc, qpcFrequency: FREQUENCY };
    },
  };
}

test("the shortest round trip decides, and the error stays within half of it", async () => {
  const simulated = shell([[9, 1], [0.1, 0.3], [4, 4], [0.2, 2]]);
  const mapper = new QpcOffsetMapper(simulated.ask, { now: simulated.now, samples: 4 });
  const mapping = await mapper.resync();
  assert.equal(simulated.state.asked, 4);
  assert.ok(Math.abs(mapping.rttUs - 400) < 0.001, String(mapping.rttUs));
  const error = Math.abs(mapper.toQpc(2000) - (ORIGIN + 2000 * (FREQUENCY / 1000)));
  assert.ok(error <= 0.2 * (FREQUENCY / 1000) + 1, `error ${error} ticks`);
  assert.ok(error > 0, "the asymmetric delay is visible");
  assert.ok(Number.isSafeInteger(mapping.offsetQpc) && Number.isSafeInteger(mapper.toQpc(2000)));
});

test("toQpc throws before the first synchronisation", async () => {
  const simulated = shell([[1, 1]]);
  const mapper = new QpcOffsetMapper(simulated.ask, { now: simulated.now });
  assert.equal(mapper.synchronised, false);
  assert.throws(() => mapper.toQpc(1), /not synchronised/);
  await mapper.resync();
  assert.equal(mapper.synchronised, true);
  assert.equal(mapper.toQpc(1000), ORIGIN + FREQUENCY);
  assert.equal(simulated.state.asked, 8, "eight round trips by default");
});

test("a resynchronisation replaces the mapping even when its round trips are longer", async () => {
  const simulated = shell([[1, 1], [50, 50]]);
  const mapper = new QpcOffsetMapper(simulated.ask, { now: simulated.now, samples: 1 });
  await mapper.resync();
  simulated.state.origin += 7 * FREQUENCY;
  await mapper.resync();
  assert.equal(mapper.toQpc(0), ORIGIN + 7 * FREQUENCY);
});

test("concurrent calls share one measurement, and a later call measures again", async () => {
  const simulated = shell([[1, 1]]);
  const mapper = new QpcOffsetMapper(simulated.ask, { now: simulated.now, samples: 3 });
  const [a, b] = await Promise.all([mapper.resync(), mapper.resync()]);
  assert.equal(a, b);
  assert.equal(simulated.state.asked, 3);
  await mapper.resync();
  assert.equal(simulated.state.asked, 6);
});

test("single failures are skipped; when every round trip fails, the old mapping stays", async () => {
  const simulated = shell(["fail", [1, 1], "fail", "fail"]);
  const mapper = new QpcOffsetMapper(simulated.ask, { now: simulated.now, samples: 2 });
  await mapper.resync();
  assert.equal(mapper.toQpc(0), ORIGIN);
  await assert.rejects(mapper.resync(), /no QPC synchronisation/);
  assert.equal(mapper.toQpc(0), ORIGIN);
  await mapper.resync();
});

test("an answer without a usable frequency is refused", async () => {
  for (const qpcFrequency of [0, -1, Number.NaN]) {
    const mapper = new QpcOffsetMapper(async () => ({ qpc: 1, qpcFrequency }), { now: () => 0, samples: 2 });
    await assert.rejects(mapper.resync(), /no QPC synchronisation/);
    assert.equal(mapper.synchronised, false);
  }
  assert.throws(() => new QpcOffsetMapper(async () => ({ qpc: 1, qpcFrequency: 1 }), { samples: 0 }), RangeError);
});
