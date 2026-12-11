// SPDX-License-Identifier: GPL-3.0-or-later
// Installs the runtime tripwire (UI lint rule 11) on the global object of this window or worker. Every window entry
// and every worker imports this module first. Reports go to the console and to the sink that the shell bridge sets
// (setTripwireSink); reports made before a sink exists are kept, up to a limit, and handed over when it is set.
import { installTripwire, type TripwireReport } from "./install";
import { strictFor } from "./mode";

const PENDING_LIMIT = 256;
const pending: TripwireReport[] = [];
let dropped = 0;
let sink: ((report: TripwireReport) => void) | null = null;

export function setTripwireSink(next: (report: TripwireReport) => void): void {
  sink = next;
  for (const report of pending.splice(0)) {
    next(report);
  }
  if (dropped > 0) {
    next({ code: "UI_AUDIO_API_ACCESS", api: `${dropped} further reports dropped before the sink was set`, stack: "" });
    dropped = 0;
  }
}

installTripwire(globalThis, {
  strict: strictFor(import.meta.env),
  report(report) {
    console.error(`${report.code} ${report.api}\n${report.stack}`);
    if (sink != null) {
      sink(report);
    } else if (pending.length < PENDING_LIMIT) {
      pending.push(report);
    } else {
      dropped += 1;
    }
  },
});
