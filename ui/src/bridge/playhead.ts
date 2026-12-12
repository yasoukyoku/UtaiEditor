// SPDX-License-Identifier: GPL-3.0-or-later
// Where the playhead is now, from the engine's clock record alone (ADR-0008 item 19). The caller passes the current
// system counter (QpcMapper); this module has no clock of its own and keeps no state, so a window that lost records
// shows the right position again with the next good one.
import { FLAGS_LOOP_ENABLED } from "../generated/protocol/clock.ts";
import type { ClockRecord } from "../generated/protocol/clock.ts";

/** The generated constant is the number of the bit. */
const LOOP_ENABLED = 1 << FLAGS_LOOP_ENABLED;

/**
 * The timeline frame that is audible at the given counter value, with its fraction. The record says which frame is
 * audible at its anchor, output latency included, and how many frames pass per second; the rate is 0 whenever the
 * transport does not move. Before the anchor the result lies before the anchor frame: just after a start, that sound
 * is still on its way to the listener.
 */
export function playheadFrame(record: ClockRecord, nowQpc: number): number {
  const anchor = Number(record.anchorTimelineFrame);
  const ticks = Number(BigInt(Math.round(nowQpc)) - record.anchorQpc);
  const frame = anchor + (ticks / Number(record.qpcFrequency)) * record.rate;
  if ((record.flags & LOOP_ENABLED) === 0) return frame;
  const start = Number(record.loopStartFrame);
  const end = Number(record.loopEndFrame);
  // Playback that starts at or behind the loop's end never reaches it, so it does not jump back.
  if (end <= start || anchor >= end || frame < end) return frame;
  return start + ((frame - start) % (end - start));
}
