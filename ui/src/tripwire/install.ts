// SPDX-License-Identifier: GPL-3.0-or-later
// The runtime tripwire of UI lint rule 11 (docs/dev/ui-audio-lint.md): it replaces each browser audio, media and
// speech global of rule 1, and navigator.mediaDevices, with an accessor that reports UI_AUDIO_API_ACCESS with a stack
// trace, throws in development and test builds and returns undefined in release builds. HTMLMediaElement's play()
// rejects unless the element is muted and marked as the clock slave of the exempted video module. The accessors
// cannot be redefined. This module has no side effects; src/tripwire/index.ts installs it, and every window entry
// and worker imports that module first (checked by tools/ci/check_ui_tripwire.py).
import mediaGlobals from "../../lint/media-globals.json" with { type: "json" };

export const TRIPWIRE_CODE = "UI_AUDIO_API_ACCESS";

export interface TripwireReport {
  readonly code: typeof TRIPWIRE_CODE;
  /** The API that was touched, for example "AudioContext" or "navigator.mediaDevices". */
  readonly api: string;
  readonly stack: string;
}

export interface TripwireOptions {
  /** Throw on access (development and test builds) instead of returning undefined (release builds). */
  readonly strict: boolean;
  readonly report: (report: TripwireReport) => void;
}

export class TripwireError extends Error {
  readonly code = TRIPWIRE_CODE;
  readonly api: string;

  constructor(api: string) {
    super(`${TRIPWIRE_CODE}: ${api} is blocked in UI code (ADR-0008)`);
    this.name = "TripwireError";
    this.api = api;
  }
}

export const GUARDED_GLOBALS: readonly string[] = mediaGlobals;

const INSTALLED = Symbol.for("utai.tripwire.installed");

type Target = typeof globalThis & { [INSTALLED]?: true };

/**
 * Install the tripwire on a global object (a window or a worker scope). Installing twice on the same object does
 * nothing, so a module that is evaluated again (as in the development server's hot reload) cannot fail.
 */
export function installTripwire(target: typeof globalThis, options: TripwireOptions): void {
  const scope = target as Target;
  if (scope[INSTALLED]) {
    return;
  }

  const notify = (api: string, error: TripwireError): void => {
    try {
      options.report({ code: TRIPWIRE_CODE, api, stack: error.stack ?? "" });
    } catch {
      // A failing reporter must not hide the access.
    }
  };
  const trip = (api: string): undefined => {
    const error = new TripwireError(api);
    notify(api, error);
    if (options.strict) {
      throw error;
    }
    return undefined;
  };
  // A global that cannot be replaced is reported during installation and never thrown, so that one gap cannot stop
  // the remaining globals from being guarded.
  const gap = (api: string): void => notify(`${api} (not replaceable)`, new TripwireError(`${api} (not replaceable)`));

  // Take the media prototype before its global is replaced.
  const mediaElement: unknown = (scope as unknown as Record<string, unknown>)["HTMLMediaElement"];
  const mediaPrototype =
    typeof mediaElement === "function" ? (mediaElement as { prototype: HTMLMediaElement }).prototype : undefined;

  for (const name of GUARDED_GLOBALS) {
    guard(scope, name, name, trip, gap);
  }

  const navigatorObject = (scope as unknown as Record<string, unknown>)["navigator"];
  if (navigatorObject != null && typeof navigatorObject === "object") {
    const prototype = Object.getPrototypeOf(navigatorObject) as object | null;
    if (prototype != null && Object.prototype.hasOwnProperty.call(prototype, "mediaDevices")) {
      guard(prototype, "mediaDevices", "navigator.mediaDevices", trip, gap);
    }
    guard(navigatorObject, "mediaDevices", "navigator.mediaDevices", trip, gap);
  }

  const playDescriptor = mediaPrototype == null ? undefined : Object.getOwnPropertyDescriptor(mediaPrototype, "play");
  if (mediaPrototype != null && playDescriptor?.configurable === false) {
    gap("HTMLMediaElement.prototype.play");
  } else if (mediaPrototype != null) {
    const play = mediaPrototype.play;
    Object.defineProperty(mediaPrototype, "play", {
      configurable: false,
      enumerable: false,
      writable: false,
      value: function guardedPlay(this: HTMLMediaElement): Promise<void> {
        if (this.muted === true && this.dataset?.["utaiClockSlave"] === "1") {
          return play.call(this);
        }
        try {
          trip("HTMLMediaElement.prototype.play");
        } catch (error) {
          return Promise.reject(error);
        }
        return Promise.reject(new TripwireError("HTMLMediaElement.prototype.play"));
      },
    });
  }

  Object.defineProperty(scope, INSTALLED, { value: true, configurable: false, enumerable: false, writable: false });
}

function guard(
  owner: object,
  property: string,
  api: string,
  trip: (api: string) => undefined,
  gap: (api: string) => void,
): void {
  const current = Object.getOwnPropertyDescriptor(owner, property);
  if (current != null && current.configurable === false) {
    // Cannot be replaced: report it once, so the gap is visible instead of silent.
    gap(api);
    return;
  }
  Object.defineProperty(owner, property, {
    configurable: false,
    enumerable: false,
    get: () => trip(api),
    set: () => {
      trip(api);
    },
  });
}
