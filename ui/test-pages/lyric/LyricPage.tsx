// SPDX-License-Identifier: GPL-3.0-or-later
// One lyric field, and what the page sees of the keys and the input method (lyricEntry.ts). The automated tests find the
// field and the readings by their ids, which UI Automation shows as automation ids. Not part of the product, so its text
// is English and not translated.
import { useEffect, useRef, useState, type ReactNode } from "react";
import type { ShellWindow } from "../../src/bridge/connectShell";
import { asJson, LyricEntry, START } from "./lyricEntry.ts";

/** A reading. An output is a polite live region; these change with the keys, so they are kept quiet. */
function Reading({ id, label, children }: { id: string; label: string; children: ReactNode }) {
  return (
    <div className="reading">
      <span>{label}</span>
      <output id={id} aria-label={label} aria-live="off">
        {children}
      </output>
    </div>
  );
}

export function LyricPage({
  shell,
  commits,
}: {
  shell: ShellWindow | null;
  commits: (event: KeyboardEvent) => boolean;
}) {
  const [view, setView] = useState(START);
  const field = useRef<HTMLInputElement>(null);
  const bridge = shell?.bridge;

  useEffect(() => {
    if (bridge === undefined) return;
    const entry = new LyricEntry(bridge, commits, setView);
    // At the document, because a key outside the field counts too, and as the browser's own events.
    const keyDown = (event: KeyboardEvent) =>
      entry.keyDown(event, event.target === field.current ? field.current : null);
    const started = () => entry.compositionStarted();
    const ended = () => entry.compositionEnded();
    const input = () => entry.textChanged(field.current?.value ?? "");
    document.addEventListener("keydown", keyDown);
    document.addEventListener("compositionstart", started);
    document.addEventListener("compositionend", ended);
    document.addEventListener("input", input);
    return () => {
      document.removeEventListener("keydown", keyDown);
      document.removeEventListener("compositionstart", started);
      document.removeEventListener("compositionend", ended);
      document.removeEventListener("input", input);
      entry.close();
    };
  }, [bridge, commits]);

  if (shell === null) return <main className="lyric">This page runs in the shell only.</main>;

  return (
    <main className="lyric">
      <p className="hint">Enter commits the text. Escape empties the field and starts the next attempt.</p>
      <div className="field">
        <label htmlFor="lyric">Lyric</label>
        <input id="lyric" ref={field} autoFocus />
        <button id="leave-field" type="button" onClick={(event) => event.currentTarget.focus()}>
          Leave the field
        </button>
      </div>
      <Reading id="attempt" label="Attempt">
        {view.attempt}
      </Reading>
      <Reading id="compositions-started" label="Compositions started">
        {view.compositionsStarted}
      </Reading>
      <Reading id="compositions-ended" label="Compositions ended">
        {view.compositionsEnded}
      </Reading>
      <Reading id="commits" label="Commits">
        {view.commits}
      </Reading>
      <Reading id="process-keys" label="Keys with the code 229">
        {view.processKeys}
      </Reading>
      <Reading id="last-key" label="Last key down">
        {view.lastKey === null ? "none" : JSON.stringify(view.lastKey)}
      </Reading>
      <Reading id="failure" label="Last failure">
        {view.failure}
      </Reading>
      {/* For a program: a reader that takes the readings one by one can get two of them from different moments. */}
      <Reading id="view" label="All of it">
        {asJson(view)}
      </Reading>
    </main>
  );
}
