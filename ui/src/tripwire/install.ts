// SPDX-License-Identifier: GPL-3.0-or-later
// The runtime tripwire of UI lint rule 11 (docs/dev/ui-audio-lint.md): it replaces each browser audio, media and
// speech global of rule 1, and navigator.mediaDevices, with an accessor that reports UI_AUDIO_API_ACCESS with a stack
// trace, throws in development and test builds and returns undefined in release builds. HTMLMediaElement's play()
// rejects unless the element is muted and marked as the clock slave of the exempted video module, both read through
// the native accessors taken at installation. A child window has its own globals, which this tripwire does not
// reach, so in a window the frame accessors (contentWindow, contentDocument, getSVGDocument) trip as well, and any
// frame, object or embed element that enters the document or a shadow root is reported and removed. The HTML
// parsing methods that can create declarative shadow roots (setHTMLUnsafe, parseHTMLUnsafe) trip too. The accessors
// cannot be redefined. This module has no side effects; src/tripwire/index.ts installs it, and every window entry and
// worker imports that module first (checked by tools/ci/check_ui_tripwire.py).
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
export const FRAME_TAGS: readonly string[] = ["iframe", "frame", "frameset", "object", "embed"];
const FRAME_SELECTOR = FRAME_TAGS.join(", ");
// HTML parsing methods that can create declarative shadow roots, which no observer sees being attached.
export const PARSING_MEMBERS: readonly (readonly [string, string, string])[] = [
  ["Element", "prototype", "setHTMLUnsafe"],
  ["ShadowRoot", "prototype", "setHTMLUnsafe"],
  ["Document", "", "parseHTMLUnsafe"],
];

const CLOCK_SLAVE_ATTRIBUTE = "data-utai-clock-slave";
const INSTALLED = Symbol.for("utai.tripwire.installed");

type Target = typeof globalThis & { [INSTALLED]?: true };
type Lookup = Record<string, unknown>;

type Method = (...args: unknown[]) => unknown;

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
  for (const [owner, member, name] of PARSING_MEMBERS) {
    const target = member === "" ? lookup[owner] : prototypeOf(lookup[owner]);
    if (target != null && (typeof target === "object" || typeof target === "function") &&
        Object.prototype.hasOwnProperty.call(target, name)) {
      guard(target, name, `${owner}${member === "" ? "" : ".prototype"}.${name}`, trip, gap);
    }
  }
  watchFrames(lookup, notify, gap);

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
// the document or a shadow root. Every shadow root that attachShadow creates, closed ones included, is observed, and
// the sweep descends into open shadow roots. The watcher reads the DOM only through the native methods and accessors
// taken at installation, so that an element's own properties cannot hide it. Code that reads window[0] or frames[0]
// right after inserting a frame still reaches the child window once; the report makes that visible, and the shell's
// mute (rule 12) stays the backstop. Not covered: declarative shadow roots that the page parser creates from the
// page's own HTML (banned by the HTML lint), and page code that replaces the DOM's own prototypes.
function watchFrames(
  lookup: Lookup,
  notify: (api: string, error: TripwireError) => void,
  gap: (api: string) => void,
): void {
  const documentObject = lookup["document"];
  const Observer = lookup["MutationObserver"] as
    | (new (callback: (records: ArrayLike<{ addedNodes: ArrayLike<unknown> }>) => void) => {
        observe(target: unknown, init: { childList: boolean; subtree: boolean }): void;
      })
    | undefined;
  const nodePrototype = prototypeOf(lookup["Node"]);
  const elementPrototype = prototypeOf(lookup["Element"]);
  if (documentObject == null || typeof documentObject !== "object" || typeof Observer !== "function" ||
      nodePrototype == null || elementPrototype == null) {
    return;
  }
  const apply = Reflect.apply;
  const toArray = Array.from as (list: ArrayLike<unknown>) => unknown[];
  const getter = (prototype: object | undefined, name: string): Method | undefined =>
    prototype == null ? undefined : (Object.getOwnPropertyDescriptor(prototype, name)?.get as Method | undefined);
  const method = (prototype: object | undefined, name: string): Method | undefined => {
    const value = prototype == null ? undefined : Object.getOwnPropertyDescriptor(prototype, name)?.value;
    return typeof value === "function" ? (value as Method) : undefined;
  };
  const nodeType = getter(nodePrototype, "nodeType");
  const tagName = getter(elementPrototype, "tagName");
  const matches = method(elementPrototype, "matches");
  const remove = method(elementPrototype, "remove");
  const shadowRoot = getter(elementPrototype, "shadowRoot");
  // querySelectorAll is defined separately on elements, documents and document fragments (shadow roots among them).
  const query = new Map<number, Method | undefined>([
    [1, method(elementPrototype, "querySelectorAll")],
    [9, method(prototypeOf(lookup["Document"]), "querySelectorAll")],
    [11, method(prototypeOf(lookup["DocumentFragment"]), "querySelectorAll")],
  ]);
  if (nodeType == null || tagName == null || matches == null || remove == null) {
    gap("frame watcher (native DOM methods missing)");
    return;
  }
  const typeOf = (node: unknown): number => {
    try {
      return apply(nodeType, node, []) as number;
    } catch {
      return 0;
    }
  };
  const all = (root: unknown, selector: string): unknown[] => {
    const select = query.get(typeOf(root));
    return select == null ? [] : toArray(apply(select, root, [selector]) as ArrayLike<unknown>);
  };
  const removeFrame = (element: unknown): void => {
    const api = `<${String(apply(tagName, element, [])).toLowerCase()}> element`;
    notify(api, new TripwireError(api));
    try {
      apply(remove, element, []);
    } catch {
      // Removal failed; the report stands.
    }
  };
  let observer: { observe(target: unknown, init: { childList: boolean; subtree: boolean }): void } | null = null;
  const observed = new WeakSet<object>();
  const watchRoot = (root: unknown): void => {
    if (root != null && typeof root === "object" && !observed.has(root)) {
      observed.add(root);
      observer?.observe(root, { childList: true, subtree: true });
      sweep(root, false);
    }
  };
  const openRoot = (element: unknown): unknown => (shadowRoot == null ? null : apply(shadowRoot, element, []));
  const sweep = (root: unknown, self: boolean): void => {
    if (self && typeOf(root) === 1) {
      if (apply(matches, root, [FRAME_SELECTOR]) === true) {
        removeFrame(root);
        return;
      }
      watchRoot(openRoot(root));
    }
    for (const element of all(root, FRAME_SELECTOR)) {
      removeFrame(element);
    }
    for (const element of all(root, "*")) {
      watchRoot(openRoot(element));
    }
  };
  observer = new Observer((records) => {
    for (const record of toArray(records) as { addedNodes: ArrayLike<unknown> }[]) {
      for (const node of toArray(record.addedNodes)) {
        if (typeOf(node) === 1) {
          sweep(node, true);
        }
      }
    }
  });
  observer.observe(documentObject, { childList: true, subtree: true });
  sweep(documentObject, false);

  const attachShadow = method(elementPrototype, "attachShadow");
  if (attachShadow != null) {
    if (Object.getOwnPropertyDescriptor(elementPrototype, "attachShadow")?.configurable === false) {
      gap("Element.prototype.attachShadow");
    } else {
      Object.defineProperty(elementPrototype, "attachShadow", {
        configurable: false,
        enumerable: false,
        writable: false,
        value: function guardedAttachShadow(this: unknown, ...args: unknown[]): unknown {
          const root = apply(attachShadow, this, args);
          watchRoot(root);
          return root;
        },
      });
    }
  }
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
