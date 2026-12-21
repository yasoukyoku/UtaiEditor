// SPDX-License-Identifier: GPL-3.0-or-later
// The language of the interface, which core keeps with the settings (docs/dev/core.md, "Settings"): what a window shows
// before, with and without an answer, and what it says when something is wrong with the settings.
import { ShellError } from "../../src/bridge/rpcClient.ts";
import { errorCodes } from "../../src/generated/error-codes.ts";
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import type { ErrorObject, JsonValue, SettingsSetAside } from "../../src/generated/protocol/types.ts";
import type { Texts } from "./texts.ts";

export const LANGUAGES = ["en", "ja", "zh"] as const;
export type Language = (typeof LANGUAGES)[number];
/**
 * "system" is the language of Windows, the default (ADR-0016 item 17). It is a value and not only the absence of one,
 * because the contract has no way to remove a setting.
 */
export type Choice = Language | "system";

const KEY = "ui.language";
/** ERROR_FILE_TOO_LARGE of Windows, with which core refuses a settings file above its limit. */
const FILE_TOO_LARGE = 223;

export interface LanguageState {
  readonly choice: Choice;
  /** Whether the settings hold this choice; otherwise it is the default. */
  readonly known: boolean;
  /** What the user has chosen and core has not answered yet. */
  readonly asked: Choice | null;
  /** Why it is not known what the settings hold; the next answer of core ends it. */
  readonly error: ErrorObject | null;
  /** Why core did not write a choice; the next choice that it writes ends it. */
  readonly refused: ErrorObject | null;
  readonly setAside: SettingsSetAside | null;
}
export const DEFAULTS: LanguageState = {
  choice: "system",
  known: false,
  asked: null,
  error: null,
  refused: null,
  setAside: null,
};

/** The language to show. Any other language of Windows gives English. Which Chinese it is makes no difference yet. */
export function languageOf(choice: Choice, system: string): Language {
  if (choice !== "system") return choice;
  const primary = system.toLowerCase().split("-")[0];
  return LANGUAGES.find((language) => language === primary) ?? "en";
}

/** A person can write anything into the file; what is not a choice counts as none. */
function chosen(value: JsonValue | undefined): Pick<LanguageState, "choice" | "known"> {
  const choice = (["system", ...LANGUAGES] as const).find((known) => known === value);
  return { choice: choice ?? "system", known: choice !== undefined };
}

function coded(error: unknown): ErrorObject {
  if (error instanceof ShellError) return error.error;
  throw error;
}

/**
 * Keeps `show` told about the language of this window until `stop`. Answers and notifications come in the order in which
 * core made them, so the last one is right.
 */
export function followLanguage(
  bridge: Pick<ShellBridge, "request" | "onNotification">,
  show: (state: LanguageState) => void,
): { choose(choice: Choice): void; stop(): void } {
  let state = DEFAULTS;
  let stopped = false;
  let unread = false;
  let sets = 0;
  const update = (change: Partial<LanguageState>) => {
    state = { ...state, ...change };
    if (!stopped) show(state);
  };
  const read = () => {
    unread = false;
    bridge.request("settings.get", { key: KEY }).then(
      ({ values, setAside }) => update({ ...chosen(values[KEY]), error: null, setAside: setAside ?? null }),
      (error: unknown) => {
        unread = true;
        update({ error: coded(error) });
      },
    );
  };
  const stops = [
    bridge.onNotification("settings.changed", ({ key, value }) => {
      if (key === KEY) update({ ...chosen(value), error: null });
      // Core may have found a bad file when it wrote this, and says so only in an answer.
      read();
    }),
    // Core sends it to every shell that connects, so a window that asked before core was there asks again.
    bridge.onNotification("engine.status", () => {
      if (unread) read();
    }),
  ];
  read();
  return {
    choose(choice) {
      const set = ++sets;
      const answered = () => (set === sets ? { asked: null } : {});
      update({ asked: choice });
      bridge.request("settings.set", { key: KEY, value: choice }).then(
        () => update({ ...answered(), choice, known: true, error: null, refused: null }),
        (error: unknown) => {
          const why = coded(error);
          // With an error of the connection core may have written the choice all the same.
          update({ ...answered(), ...(why.code.startsWith("IPC_") ? { error: why } : { refused: why }) });
          // Tells which, and whether core found a bad file. If core is gone, engine.status leads to the next try.
          read();
        },
      );
    },
    stop() {
      stopped = true;
      for (const stop of stops) stop();
    },
  };
}

/** The text for an error, or undefined for a code of a later version. */
function textOf({ code, params }: ErrorObject): string | undefined {
  // The advice for a file that cannot be read or written would not help here.
  if (/^STORAGE_CANNOT_(READ|WRITE)$/.test(code) && params.os_error === FILE_TOO_LARGE) return "settings-too-large";
  return (errorCodes as Record<string, { fluentId: string } | undefined>)[code]?.fluentId;
}

/** What the window says about the settings, one paragraph each; nothing while all is well. */
export function notice({ error, refused, setAside, known }: LanguageState, text: Texts): string[] {
  const lines: string[] = [];
  const wrong = error ?? refused;
  if (wrong !== null) {
    const id = textOf(wrong);
    if (id === undefined) lines.push(`${wrong.code}: ${wrong.englishDetail}`);
    else lines.push(text(id, wrong.params), text(`${id}.action`, wrong.params));
  }
  if (setAside !== null) {
    lines.push(
      text("settings-set-aside", { path: setAside.path, kept_as: setAside.keptAs }),
      text("settings-set-aside.action"),
    );
  }
  if (lines.length > 0 && !known) lines.push(text("settings-defaults"));
  return lines;
}
