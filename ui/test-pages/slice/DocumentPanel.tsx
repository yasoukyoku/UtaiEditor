// SPDX-License-Identifier: GPL-3.0-or-later
// Whether there is a document, what the user has to know about its file, and the choice while there is none. The notices
// are in the language of the window; the reading and the buttons are English, like the rest of the page.
import { useEffect, useRef, useState } from "react";
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import { followDocument, hasBefore, isClosed, notice, OPENING } from "./document.ts";
import type { Button, DocumentState } from "./document.ts";
import { Reading } from "./Reading";
import type { Texts } from "./texts.ts";

export function DocumentPanel({ bridge, text }: { bridge: ShellBridge; text: Texts }) {
  const [state, setState] = useState(OPENING);
  const press = useRef<(button: Button) => void>(() => {});
  useEffect(() => {
    const followed = followDocument(bridge, setState);
    press.current = followed.press;
    return followed.stop;
  }, [bridge]);
  return <DocumentView state={state} text={text} press={(button) => press.current(button)} />;
}

interface ViewProps {
  state: DocumentState;
  text: Texts;
  press: (button: Button) => void;
}

export function DocumentView({ state, text, press }: ViewProps) {
  const { asked, asking, error, revision } = state;
  const closed = isClosed(state);
  const without = error === null ? "not known yet" : `${closed ? "none" : "not known"}: ${error.code}`;
  return (
    <>
      {/* Always there, like the notices of the settings. */}
      <div id="document-notice" className="notice" role="status">
        {notice(state, text).map((line) => (
          <p key={line}>{line}</p>
        ))}
      </div>
      {closed && !asking && (
        <div className="actions" lang="en">
          <button id="doc-again" disabled={asked !== null} onClick={() => press("again")}>
            Try again
          </button>
          {hasBefore(state) && (
            <button id="doc-before" disabled={asked !== null} onClick={() => press("before")}>
              Open without the last changes
            </button>
          )}
          <button id="doc-new" disabled={asked !== null} onClick={() => press("new")}>
            Start a new project
          </button>
        </div>
      )}
      {closed && asking && (
        <div className="actions" lang="en">
          <span>Start a new project? The file with the earlier work stays, under another name.</span>
          <button id="doc-new-no" autoFocus onClick={() => press("no")}>
            No
          </button>
          <button id="doc-new-yes" onClick={() => press("yes")}>
            Yes, start a new project
          </button>
        </div>
      )}
      <Reading id="document" label="Document">
        {revision === null ? without : `open at revision ${revision}`}
      </Reading>
    </>
  );
}
