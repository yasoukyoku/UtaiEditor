// SPDX-License-Identifier: GPL-3.0-or-later
// Whether core has a document, what the user has to know about its file, and what the user chose while there is none
// (docs/dev/core.md, "The document at work"). DocumentPanel.tsx only draws this state.
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import type { DocRecoverChoice, DocSetAside, ErrorObject } from "../../src/generated/protocol/types.ts";
import { coded, explain } from "./errors.ts";
import type { Texts } from "./texts.ts";

export interface DocumentState {
  /** Null without a document, and as long as core has not said whether there is one. */
  readonly revision: number | null;
  /** Why there is no document, or why this window does not know; the next answer of core ends it. */
  readonly error: ErrorObject | null;
  readonly setAside: DocSetAside | null;
  /** The window asks whether the user really wants a new document. */
  readonly asking: boolean;
  /** What the user has chosen and core has not answered yet. */
  readonly asked: DocRecoverChoice | null;
  /** Why core did not put another document in the place of the file; the next choice or the next document ends it. */
  readonly refused: ErrorObject | null;
}
export const OPENING: DocumentState = {
  revision: null,
  error: null,
  setAside: null,
  asking: false,
  asked: null,
  refused: null,
};

/** "yes" and "no" answer the question that "new" leads to. */
export type Button = "again" | "before" | "new" | "yes" | "no";

/** Whether core has said something about the file. After any other error this window does not know how things are. */
const ofFile = ({ code }: ErrorObject) => code.startsWith("STORAGE_") || code.startsWith("JOURNAL_NOT_");

/** Whether core said that there is no document. Only then the user has a choice. */
export const isClosed = ({ error }: DocumentState) => error !== null && ofFile(error);

/** Whether the user can choose the document without its last changes. */
export const hasBefore = ({ error }: DocumentState) => error?.params.before === true;

/** Keeps `show` told about the document until `stop`. The last answer of core is right, as with the language. */
export function followDocument(
  bridge: Pick<ShellBridge, "request" | "onNotification">,
  show: (state: DocumentState) => void,
): { press(button: Button): void; stop(): void } {
  let state = OPENING;
  let stopped = false;
  let unread = false;
  const update = (change: Partial<DocumentState>) => {
    state = { ...state, ...change };
    if (!stopped) show(state);
  };
  const read = () => {
    if (stopped) return;
    unread = false;
    bridge.request("doc.getSnapshot", {}).then(
      ({ revision, setAside }) =>
        update({ revision, error: null, setAside: setAside ?? null, asking: false, refused: null }),
      (reason: unknown) => {
        const error = coded(reason);
        unread = !ofFile(error);
        update({ revision: null, error, setAside: null, asking: false });
        // Core tells nobody of a long opening that ended like the one before, so the window goes on asking. With the
        // limit 0 core answers at once, because too much waits already.
        if (error.code === "IPC_TIMEOUT" && error.params.timeout_ms !== 0) read();
      },
    );
  };
  const recover = (choice: DocRecoverChoice) => {
    update({ asking: false, asked: choice, refused: null });
    const ended = (refused: ErrorObject | null) => {
      update({ asked: null, refused });
      // Core may still be at it, another window may have been faster, and a doc.changed can get lost on its way.
      read();
    };
    bridge.request("doc.recover", { choice }).then(
      () => ended(null),
      (reason: unknown) => {
        const error = coded(reason);
        ended(choice !== "again" && ofFile(error) ? error : null);
      },
    );
  };
  const stops = [
    bridge.onNotification("doc.changed", ({ revision, refetch }) => {
      if (refetch === true) read();
      // Before the first answer it is in the snapshot that is on its way.
      else if (state.revision !== null) update({ revision });
    }),
    // Core sends it to every shell that connects, so a window that asked before core was there asks again.
    bridge.onNotification("engine.status", () => {
      if (unread) read();
    }),
  ];
  read();
  return {
    press(button) {
      if (button === "again" || button === "before") recover(button);
      else if (button === "yes") recover("new");
      else update({ asking: button === "new" });
    },
    stop() {
      stopped = true;
      for (const stop of stops) stop();
    },
  };
}

/** The text for an error where the general ones would send the user the wrong way. Its action is all there is to do. */
function special({ code, params }: ErrorObject): string | undefined {
  if (code === "STORAGE_FORMAT_NEWER") return "document-newer";
  if (code !== "STORAGE_CANNOT_READ") return undefined;
  // The file is gone (docs/dev/core.md, "The document at work").
  if (params.os_error === 2) return "document-gone";
  // Only another UtaiEditor keeps the lock.
  if (params.os_error === 32 && String(params.path).endsWith("\\lock")) return "document-running";
  return undefined;
}

/** What the window says about the document, one paragraph each; nothing while all is well. */
export function notice(state: DocumentState, text: Texts): string[] {
  const { error, refused, setAside } = state;
  const lines: string[] = [];
  // Only "before" gets this one: core cannot say what to leave out.
  if (refused?.code === "JOURNAL_NOT_REPLAYED") lines.push(text("document-no-before", refused.params));
  else if (refused !== null) {
    if (refused.code !== "JOURNAL_NOT_KEPT") lines.push(text("document-not-begun"));
    lines.push(...explain(refused, text, special(refused)));
  }
  // An opening can take long, and the user has nothing to do.
  if (error?.code === "IPC_TIMEOUT") lines.push(text("document-opening"), text("document-opening.action"));
  else if (error !== null) {
    const instead = special(error);
    lines.push(...explain(error, text, instead));
    if (error.code === "STORAGE_CANNOT_READ") lines.push(text("document-held"));
    if (hasBefore(state)) lines.push(text("document-without-last"));
    if (isClosed(state)) lines.push(text("document-closed"));
    // The action of JOURNAL_NOT_REPLAYED says all that there is to do too.
    const general = instead === undefined && error.code !== "JOURNAL_NOT_REPLAYED";
    if (isClosed(state) && general) lines.push(text("document-closed.action"));
  }
  if (setAside !== null) {
    const { reason, path, keptAs } = setAside;
    const params = { path, kept_as: keptAs };
    const id = keptAs === undefined ? "document-damaged-held" : `document-${reason}`;
    lines.push(text(id, params), text(`${id}.action`, params));
  }
  // The reason against a new document is often also the one why there is none.
  return [...new Set(lines)];
}
