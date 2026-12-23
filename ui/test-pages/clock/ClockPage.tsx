// SPDX-License-Identifier: GPL-3.0-or-later
// The clock record as it reaches a page, and the controls of the drills about it. The automated tests find the buttons,
// the answer to each (<button>-answer, "<number of the press>: <answer>") and the readings by their ids, which UI
// Automation shows as automation ids. Not part of the product, so its text is English and not translated.
import { useEffect, useReducer } from "react";
import type { ClockProbe } from "./probe.ts";
import type { Reading } from "./source.ts";

/** How often the page shows the readings anew. An answer is shown at once. */
const REFRESH_MS = 250;

/** An output is a polite live region; these change all the time, so they are kept quiet. */
function Readings({ prefix = "", readings }: { prefix?: string; readings: Reading[] }) {
  return readings.map(([id, label, text]) => (
    <div className="reading" key={id}>
      <span>{label}</span>
      <output id={prefix + id} aria-label={label} aria-live="off">
        {text}
      </output>
    </div>
  ));
}

export function ClockPage({ probe }: { probe: ClockProbe | null }) {
  const [, refresh] = useReducer((count: number) => count + 1, 0);
  useEffect(() => {
    const timer = setInterval(refresh, REFRESH_MS);
    return () => clearInterval(timer);
  }, []);

  if (probe === null) return <main className="clock">This page runs in the shell only.</main>;
  return (
    <main className="clock">
      {probe.buttons.map((button) => {
        const [id, label] = button;
        return (
          <div className="reading" key={id}>
            <button id={id} onClick={() => void probe.press(button, refresh)}>
              {label}
            </button>
            <output id={`${id}-answer`} aria-label={`${label}: answer`}>
              {probe.answer(id)}
            </output>
          </div>
        );
      })}
      <Readings readings={probe.readings()} />
      {probe.sources().map(([id, title, readings]) => (
        <section key={id} aria-label={title}>
          <h2>{title}</h2>
          <Readings prefix={`${id}-`} readings={readings} />
        </section>
      ))}
    </main>
  );
}
