// SPDX-License-Identifier: GPL-3.0-or-later
// The runtime tripwire of UI lint rule 11 (docs/dev/ui-audio-lint.md): it replaces each browser audio, media and
// speech global of rule 1, and navigator.mediaDevices, with an accessor that reports UI_AUDIO_API_ACCESS with a stack
// trace, throws in development and test builds and returns undefined in release builds. HTMLMediaElement's play()
// rejects unless the element is muted and marked as the clock slave of the exempted video module, both read through
// the native accessors taken at installation. A child window has its own globals, which this tripwire does not
// reach, so in a window the frame accessors (contentWindow, contentDocument, getSVGDocument) trip as well, and any
// frame, object or embed element that enters the document is reported and removed. The accessors cannot be
// redefined. This module has no side effects; src/tripwire/index.ts installs it, and every window entry and worker
// imports that module first (checked by tools/ci/check_ui_tripwire.py).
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

// Elements that hold a child window or document, and the members that reach into it.
export const FRAME_ELEMENTS: readonly string[] = [
  "HTMLIFrameElement",
  "HTMLFrameElement",
  "HTMLObjectElement",
  "HTMLEmbedElement",
];
export const FRAME_MEMBERS: readonly string[] = ["contentWindow", "contentDocument", "getSVGDocument"];
const FRAME_SELECTOR = "iframe, frame, frameset, object, embed";

const CLOCK_SLAVE_ATTRIBUTE = "data-utai-clock-slave";
const INSTALLED = Symbol.for("utai.tripwire.installed");

type Target = typeof globalThis & { [INSTALLED]?: true };
type Lookup = Record<string, unknown>;

interface FrameNode {
  readonly nodeType: number;
  readonly tagName: string;
  matches(selector: string): boolean;
  querySelectorAll(selector: string): ArrayLike<FrameNode>;
  remove(): void;
}

/**
 * Install the tripwire on a global object (a window or a worker scope). Installing twice on the same object does
 * nothing, so a module that is evaluated again (as in the development server's hot reload) cannot fail.
 */
export function installTripwire(target: typeof globalThis, options: TripwireOptions): void {
  const scope = target as Target;
  if (scope[INSTALLED]) {
    return;
  }
  const lookup = scope as unknown as Lookup;
  const apply = Reflect.apply;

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

  // Take the media prototype and the native accessors before any global is replaced and before page code runs, so
  // that an element's own properties cannot stand in for them.
  const mediaPrototype = prototypeOf(lookup["HTMLMediaElement"]) as HTMLMediaElement | undefined;
  const mutedGetter = mediaPrototype == null ? undefined : Object.getOwnPropertyDescriptor(mediaPrototype, "muted")?.get;
  const elementPrototype = prototypeOf(lookup["Element"]) as Element | undefined;
  const getAttribute = elementPrototype?.getAttribute;
  const framePrototypes = FRAME_ELEMENTS.map((name) => [name, prototypeOf(lookup[name])] as const);

  for (const name of GUARDED_GLOBALS) {
    guard(scope, name, name, trip, gap);
  }

  const navigatorObject = lookup["navigator"];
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
    const allowed = (element: unknown): boolean => {
      try {
        return (
          mutedGetter != null &&
          getAttribute != null &&
          apply(mutedGetter, element, []) === true &&
          apply(getAttribute, element, [CLOCK_SLAVE_ATTRIBUTE]) === "1"
        );
      } catch {
        return false;
      }
    };
    Object.defineProperty(mediaPrototype, "play", {
      configurable: false,
      enumerable: false,
      writable: false,
      value: function guardedPlay(this: HTMLMediaElement): Promise<void> {
        if (allowed(this)) {
          return apply(play, this, []) as Promise<void>;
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

  for (const [name, prototype] of framePrototypes) {
    if (prototype == null) {
      continue;
    }
    for (const member of FRAME_MEMBERS) {
      if (Object.prototype.hasOwnProperty.call(prototype, member)) {
        guard(prototype, member, `${name}.prototype.${member}`, trip, gap);
      }
    }
  }
  watchFrames(lookup, notify);

  Object.defineProperty(scope, INSTALLED, { value: true, configurable: false, enumerable: false, writable: false });
}

function prototypeOf(value: unknown): object | undefined {
  if (typeof value !== "function") {
    return undefined;
  }
  const prototype: unknown = (value as { prototype?: unknown }).prototype;
  return prototype != null && typeof prototype === "object" ? prototype : undefined;
}

// In a window, report and remove every frame, object and embed element: at installation, and whenever one enters
// the document. Code that reads window[0] or frames[0] right after inserting a frame still reaches the child window
// once; the report makes that visible, and the shell's mute (rule 12) stays the backstop. Frames inside shadow roots
// are not observed; their accessors still trip.
function watchFrames(lookup: Lookup, notify: (api: string, error: TripwireError) => void): void {
  const documentObject = lookup["document"] as (FrameNode & object) | undefined;
  const Observer = lookup["MutationObserver"] as
    | (new (callback: (records: ArrayLike<{ addedNodes: ArrayLike<FrameNode> }>) => void) => {
        observe(target: object, init: { childList: boolean; subtree: boolean }): void;
      })
    | undefined;
  if (documentObject == null || typeof documentObject !== "object" || typeof Observer !== "function") {
    return;
  }
  const remove = (element: FrameNode): void => {
    const api = `<${String(element.tagName).toLowerCase()}> element`;
    notify(api, new TripwireError(api));
    try {
      element.remove();
    } catch {
      // Removal failed; the report stands.
    }
  };
  const sweep = (root: FrameNode, self: boolean): void => {
    if (self && root.nodeType === 1 && root.matches(FRAME_SELECTOR)) {
      remove(root);
      return;
    }
    for (const element of Array.from(root.querySelectorAll(FRAME_SELECTOR))) {
      remove(element);
    }
  };
  new Observer((records) => {
    for (const record of Array.from(records)) {
      for (const node of Array.from(record.addedNodes)) {
        if (node.nodeType === 1) {
          sweep(node, true);
        }
      }
    }
  }).observe(documentObject, { childList: true, subtree: true });
  sweep(documentObject, false);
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
