// SPDX-License-Identifier: GPL-3.0-or-later
// Tests of the runtime tripwire (UI lint rule 11) on fake global objects. Run with: node --test (Node strips the
// types; tsconfig.test.json checks them).
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  FRAME_ELEMENTS,
  FRAME_MEMBERS,
  FRAME_TAGS,
  GUARDED_GLOBALS,
  TRIPWIRE_CODE,
  TripwireError,
  installTripwire,
  type TripwireReport,
} from "../../src/tripwire/install.ts";

// Each scope gets its own classes, as each window and worker has its own prototypes. As in a browser, muted is an
// accessor of the media prototype and getAttribute a method of the element prototype.
function elementClasses() {
  class FakeElement {
    readonly nodeType = 1;
    readonly tagName: string = "DIV";
    readonly attributes = new Map<string, string>();
    getAttribute(name: string): string | null {
      return this.attributes.get(name) ?? null;
    }
    setAttribute(name: string, value: string): void {
      this.attributes.set(name, value);
    }
  }
  class FakeMedia extends FakeElement {
    #muted = false;
    get muted(): boolean {
      return this.#muted;
    }
    set muted(value: boolean) {
      this.#muted = value;
    }
    play(): Promise<string> {
      return Promise.resolve("played");
    }
  }
  return { FakeElement, FakeMedia };
}

function fakeScope() {
  const { FakeElement, FakeMedia } = elementClasses();
  const navigatorPrototype = {};
  Object.defineProperty(navigatorPrototype, "mediaDevices", {
    configurable: true,
    get: () => ({ real: true }),
  });
  const scope: Record<string, unknown> = {
    AudioContext: class {},
    Element: FakeElement,
    HTMLMediaElement: FakeMedia,
    navigator: Object.create(navigatorPrototype),
  };
  return { scope, navigatorPrototype, FakeMedia };
}

// A dedicated worker's scope: no DOM classes, no document, and a navigator without mediaDevices.
function workerScope() {
  const scope: Record<string, unknown> = { navigator: Object.create({ userAgent: "worker" }) };
  return scope;
}

function install(scope: Record<string, unknown>, strict: boolean) {
  const reports: TripwireReport[] = [];
  installTripwire(scope as unknown as typeof globalThis, { strict, report: (r) => reports.push(r) });
  return reports;
}

test("the guarded list is the 55 names of rule 1, without duplicates", () => {
  assert.equal(GUARDED_GLOBALS.length, 55);
  assert.equal(new Set(GUARDED_GLOBALS).size, 55);
  assert.ok(GUARDED_GLOBALS.includes("AudioContext") && GUARDED_GLOBALS.includes("RTCPeerConnection"));
});

test("strict: every guarded global throws and reports, whether it existed before or not", () => {
  const { scope } = fakeScope();
  const reports = install(scope, true);
  assert.equal(reports.length, 0, "installing reports nothing when every global is replaceable");
  for (const name of GUARDED_GLOBALS) {
    assert.throws(
      () => scope[name],
      (error: unknown) => error instanceof TripwireError && error.code === TRIPWIRE_CODE && error.api === name,
      name,
    );
  }
  assert.deepEqual(
    reports.map((r) => r.api),
    [...GUARDED_GLOBALS],
  );
  assert.ok(reports.every((r) => r.code === TRIPWIRE_CODE && r.stack.includes("TripwireError")));
});

test("release: every guarded global returns undefined and still reports", () => {
  const { scope } = fakeScope();
  const reports = install(scope, false);
  for (const name of GUARDED_GLOBALS) {
    assert.equal(scope[name], undefined, name);
  }
  assert.equal((scope["navigator"] as { mediaDevices: unknown }).mediaDevices, undefined);
  assert.deepEqual(
    reports.map((r) => r.api),
    [...GUARDED_GLOBALS, "navigator.mediaDevices"],
  );
});

test("a guarded global cannot be assigned or redefined", () => {
  const { scope } = fakeScope();
  const reports = install(scope, false);
  scope["AudioContext"] = class {};
  assert.equal(scope["AudioContext"], undefined);
  assert.throws(() => Object.defineProperty(scope, "AudioContext", { value: 1 }), TypeError);
  assert.throws(() => delete scope["AudioContext"], TypeError);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["AudioContext", "AudioContext"],
  );
});

test("navigator.mediaDevices trips on the prototype and on the instance", () => {
  const { scope, navigatorPrototype } = fakeScope();
  const reports = install(scope, true);
  assert.throws(() => (scope["navigator"] as { mediaDevices: unknown }).mediaDevices, TripwireError);
  assert.throws(() => Reflect.get(navigatorPrototype, "mediaDevices"), TripwireError);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["navigator.mediaDevices", "navigator.mediaDevices"],
  );
});

test("a worker scope installs without reports, and every guarded name and navigator.mediaDevices trip", () => {
  const scope = workerScope();
  const reports = install(scope, true);
  assert.equal(reports.length, 0);
  for (const name of GUARDED_GLOBALS) {
    assert.throws(() => scope[name], TripwireError, name);
  }
  assert.throws(() => (scope["navigator"] as { mediaDevices: unknown }).mediaDevices, TripwireError);
  assert.equal(reports.length, GUARDED_GLOBALS.length + 1);
});

test("play() rejects unless the element is muted and marked as the clock slave", async () => {
  for (const strict of [true, false]) {
    const { scope, FakeMedia } = fakeScope();
    const reports = install(scope, strict);
    const plain = new FakeMedia();
    await assert.rejects(plain.play(), TripwireError);
    const mutedOnly = new FakeMedia();
    mutedOnly.muted = true;
    await assert.rejects(mutedOnly.play(), TripwireError);
    const markedOnly = new FakeMedia();
    markedOnly.setAttribute("data-utai-clock-slave", "1");
    await assert.rejects(markedOnly.play(), TripwireError);
    const slave = new FakeMedia();
    slave.muted = true;
    slave.setAttribute("data-utai-clock-slave", "1");
    assert.equal(await slave.play(), "played");
    assert.equal(reports.filter((r) => r.api === "HTMLMediaElement.prototype.play").length, 3, `strict ${strict}`);
  }
});

test("play() reads muted and the clock-slave mark through the native accessors, not the element's own", async () => {
  const { scope, FakeMedia } = fakeScope();
  const reports = install(scope, false);
  const shadowedMuted = new FakeMedia();
  Object.defineProperty(shadowedMuted, "muted", { value: true });
  shadowedMuted.setAttribute("data-utai-clock-slave", "1");
  await assert.rejects(shadowedMuted.play(), TripwireError);
  const shadowedMark = new FakeMedia();
  shadowedMark.muted = true;
  Object.defineProperty(shadowedMark, "getAttribute", { value: () => "1" });
  await assert.rejects(shadowedMark.play(), TripwireError);
  assert.equal(reports.length, 2);
});

test("play() of a strict build rejects instead of throwing synchronously", () => {
  const { scope, FakeMedia } = fakeScope();
  install(scope, true);
  const result = new FakeMedia().play();
  assert.ok(result instanceof Promise);
  result.catch(() => undefined);
});

test("installing twice changes nothing", () => {
  const { scope } = fakeScope();
  const reports = install(scope, true);
  assert.doesNotThrow(() => install(scope, true));
  assert.throws(() => scope["AudioContext"], TripwireError);
  assert.equal(reports.length, 1);
});

test("a global that cannot be replaced is reported during installation, and the others are still guarded", () => {
  const { scope } = fakeScope();
  Object.defineProperty(scope, "AudioContext", { value: "locked", configurable: false });
  const reports = install(scope, true);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["AudioContext (not replaceable)"],
  );
  assert.equal(scope["AudioContext"], "locked");
  assert.throws(() => scope["OfflineAudioContext"], TripwireError);
});

test("a failing reporter does not hide the access", () => {
  const { scope } = fakeScope();
  installTripwire(scope as unknown as typeof globalThis, {
    strict: true,
    report: () => {
      throw new Error("reporter failed");
    },
  });
  assert.throws(() => scope["AudioContext"], TripwireError);
});

test("a play() that cannot be replaced is reported during installation", () => {
  const { scope, FakeMedia } = fakeScope();
  Object.defineProperty(FakeMedia.prototype, "play", { configurable: false, value: () => Promise.resolve("raw") });
  const reports = install(scope, true);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["HTMLMediaElement.prototype.play (not replaceable)"],
  );
  assert.throws(() => scope["AudioContext"], TripwireError);
});

interface DomState {
  readonly type: number;
  readonly tag: string;
  readonly children: object[];
  parent: object | null;
  shadow: object | null;
  shadowMode: string;
}

// A small DOM in which, as in a browser, nodeType, tagName and shadowRoot are accessors and matches,
// querySelectorAll, remove and attachShadow methods of the prototypes. querySelectorAll does not enter shadow roots.
function fakeDom() {
  const states = new WeakMap<object, DomState>();
  const removed: string[] = [];
  const state = (node: object): DomState => {
    const value = states.get(node);
    assert.ok(value != null, "a node of this fake DOM");
    return value;
  };
  const select = (root: object, selector: string): object[] => {
    const names = selector.split(", ");
    const found: object[] = [];
    const walk = (parent: object): void => {
      for (const child of state(parent).children) {
        if (selector === "*" || names.includes(state(child).tag.toLowerCase())) {
          found.push(child);
        }
        walk(child);
      }
    };
    walk(root);
    return found;
  };
  const append = (parent: object, child: object): void => {
    state(parent).children.push(child);
    state(child).parent = parent;
  };
  class FakeNodeBase {
    get nodeType(): number {
      return state(this).type;
    }
  }
  class FakeDocumentFragment extends FakeNodeBase {
    querySelectorAll(selector: string): object[] {
      return select(this, selector);
    }
  }
  class FakeShadowRoot extends FakeDocumentFragment {
    setHTMLUnsafe(): void {}
  }
  class FakeDomElement extends FakeNodeBase {
    get tagName(): string {
      return state(this).tag;
    }
    get shadowRoot(): object | null {
      const own = state(this);
      return own.shadowMode === "open" ? own.shadow : null;
    }
    matches(selector: string): boolean {
      return selector.split(", ").includes(state(this).tag.toLowerCase());
    }
    querySelectorAll(selector: string): object[] {
      return select(this, selector);
    }
    remove(): void {
      const own = state(this);
      removed.push(own.tag);
      if (own.parent != null) {
        const siblings = state(own.parent).children;
        siblings.splice(siblings.indexOf(this), 1);
        own.parent = null;
      }
    }
    attachShadow(init: { mode: string }): object {
      const root = make(new FakeShadowRoot(), 11, "#shadow-root");
      const own = state(this);
      own.shadow = root;
      own.shadowMode = init.mode;
      return root;
    }
    setHTMLUnsafe(): void {}
  }
  class FakeDocument extends FakeNodeBase {
    querySelectorAll(selector: string): object[] {
      return select(this, selector);
    }
    static parseHTMLUnsafe(): object {
      return {};
    }
  }
  const make = <T extends object>(node: T, type: number, tag: string, children: object[] = []): T => {
    states.set(node, { type, tag, children: [], parent: null, shadow: null, shadowMode: "open" });
    for (const child of children) {
      append(node, child);
    }
    return node;
  };
  const element = (tag: string, children: object[] = []): FakeDomElement =>
    make(new FakeDomElement(), 1, tag, children);
  const body = element("BODY");
  const documentNode = make(new FakeDocument(), 9, "#document", [element("HTML", [body])]);
  const classes = {
    Node: FakeNodeBase,
    Element: FakeDomElement,
    Document: FakeDocument,
    DocumentFragment: FakeDocumentFragment,
    ShadowRoot: FakeShadowRoot,
  };
  return { classes, element, append, body, documentNode, removed };
}

// A window with frame element classes (functions with a prototype, as in a browser), the fake DOM, and a
// MutationObserver that records what it observes and whose callback the test calls.
function windowScope() {
  const { scope } = fakeScope();
  const framePrototypes = new Map<string, object>();
  for (const name of FRAME_ELEMENTS) {
    const FrameClass = class {};
    const prototype = FrameClass.prototype as object;
    Object.defineProperty(prototype, "contentWindow", { configurable: true, get: () => ({ AudioContext: class {} }) });
    Object.defineProperty(prototype, "contentDocument", { configurable: true, get: () => ({}) });
    Object.defineProperty(prototype, "getSVGDocument", { configurable: true, writable: true, value: () => ({}) });
    framePrototypes.set(name, prototype);
    scope[name] = FrameClass;
  }
  const dom = fakeDom();
  Object.assign(scope, dom.classes);
  scope["document"] = dom.documentNode;
  const observed: unknown[] = [];
  let callback: ((records: { addedNodes: unknown[] }[]) => void) | null = null;
  scope["MutationObserver"] = class {
    constructor(observer: (records: { addedNodes: unknown[] }[]) => void) {
      callback = observer;
    }
    observe(target: unknown, init: { childList: boolean; subtree: boolean }) {
      assert.deepEqual(init, { childList: true, subtree: true });
      observed.push(target);
    }
  };
  const added = (nodes: unknown[]): void => {
    assert.ok(callback != null, "the tripwire created an observer");
    callback([{ addedNodes: nodes }]);
  };
  return { scope, framePrototypes, dom, observed, added };
}

test("the frame accessors trip, because the tripwire does not reach a child window", () => {
  for (const strict of [true, false]) {
    const { scope, framePrototypes } = windowScope();
    const reports = install(scope, strict);
    for (const name of FRAME_ELEMENTS) {
      const prototype = framePrototypes.get(name);
      assert.ok(prototype != null, name);
      for (const member of FRAME_MEMBERS) {
        const read = (): unknown => Reflect.get(prototype, member);
        if (strict) {
          assert.throws(read, TripwireError, `${name}.${member}`);
        } else {
          assert.equal(read(), undefined, `${name}.${member}`);
        }
      }
    }
    const frameReports = reports.filter((r) => r.api.startsWith("HTML") && r.api.includes(".prototype."));
    assert.equal(frameReports.length, FRAME_ELEMENTS.length * FRAME_MEMBERS.length, `strict ${strict}`);
    assert.equal(reports.length, frameReports.length, "installing a window reports nothing else");
  }
});

test("the HTML parsing methods that create declarative shadow roots trip", () => {
  for (const strict of [true, false]) {
    const { scope, dom } = windowScope();
    const reports = install(scope, strict);
    const reads: [string, () => unknown][] = [
      ["Element.prototype.setHTMLUnsafe", () => Reflect.get(dom.classes.Element.prototype, "setHTMLUnsafe")],
      ["ShadowRoot.prototype.setHTMLUnsafe", () => Reflect.get(dom.classes.ShadowRoot.prototype, "setHTMLUnsafe")],
      ["Document.parseHTMLUnsafe", () => Reflect.get(dom.classes.Document, "parseHTMLUnsafe")],
    ];
    for (const [api, read] of reads) {
      if (strict) {
        assert.throws(read, TripwireError, api);
      } else {
        assert.equal(read(), undefined, api);
      }
    }
    assert.deepEqual(
      reports.map((r) => r.api),
      reads.map(([api]) => api),
    );
  }
});

test("frame elements are reported and removed at installation and when they enter the document", () => {
  const { scope, dom, observed, added } = windowScope();
  dom.append(dom.body, dom.element("IFRAME"));
  const reports = install(scope, true);
  assert.deepEqual(dom.removed, ["IFRAME"], "the frame that was there before installation");
  assert.deepEqual(observed, [dom.documentNode]);
  added([
    dom.element("FRAME"),
    dom.element("DIV", [dom.element("SECTION", [dom.element("EMBED")]), dom.element("OBJECT")]),
    dom.element("FRAMESET", [dom.element("FRAME")]),
    dom.element("SPAN"),
  ]);
  added([{ nodeType: 3 }, null]);
  assert.deepEqual(dom.removed, ["IFRAME", "FRAME", "EMBED", "OBJECT", "FRAMESET"]);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["<iframe> element", "<frame> element", "<embed> element", "<object> element", "<frameset> element"],
  );
});

test("every frame tag is removed, whatever its case", () => {
  const { scope, dom, added } = windowScope();
  install(scope, false);
  for (const tag of FRAME_TAGS) {
    added([dom.element(tag.toUpperCase())]);
    added([dom.element(tag)]);
  }
  assert.deepEqual(
    dom.removed.map((tag) => tag.toLowerCase()),
    FRAME_TAGS.flatMap((tag) => [tag, tag]),
  );
});

test("the frame watcher reads the DOM through the native accessors, not a node's own properties", () => {
  const { scope, dom, added } = windowScope();
  dom.append(dom.body, dom.element("IFRAME"));
  Object.defineProperty(dom.documentNode, "querySelectorAll", { value: () => [] });
  const reports = install(scope, true);
  const disguised = dom.element("IFRAME");
  Object.defineProperty(disguised, "nodeType", { value: 3 });
  Object.defineProperty(disguised, "tagName", { value: "DIV" });
  Object.defineProperty(disguised, "matches", { value: () => false });
  Object.defineProperty(disguised, "remove", { value: () => undefined });
  const host = dom.element("DIV", [dom.element("EMBED")]);
  Object.defineProperty(host, "querySelectorAll", { value: () => [] });
  added([disguised, host]);
  assert.deepEqual(dom.removed, ["IFRAME", "IFRAME", "EMBED"]);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["<iframe> element", "<iframe> element", "<embed> element"],
  );
});

test("frames in shadow roots are removed, and every shadow root attached after installation is observed", () => {
  const { scope, dom, observed, added } = windowScope();
  // An open root attached before installation, in the document, holding an object element.
  const early = dom.element("DIV");
  const earlyRoot = early.attachShadow({ mode: "open" });
  dom.append(earlyRoot, dom.element("OBJECT"));
  dom.append(dom.body, early);
  // An open root attached before installation to an element that enters the document later.
  const later = dom.element("SPAN");
  const laterRoot = later.attachShadow({ mode: "open" });
  dom.append(laterRoot, dom.element("EMBED"));
  const reports = install(scope, true);
  assert.deepEqual(dom.removed, ["OBJECT"]);
  assert.ok(observed.includes(earlyRoot));
  added([dom.element("SECTION", [later])]);
  assert.deepEqual(dom.removed, ["OBJECT", "EMBED"]);
  assert.ok(observed.includes(laterRoot));
  // Roots attached after installation, closed ones included, are observed as they are created.
  const closedRoot = dom.element("DIV").attachShadow({ mode: "closed" });
  const openRoot = dom.element("DIV").attachShadow({ mode: "open" });
  assert.ok(observed.includes(closedRoot) && observed.includes(openRoot));
  assert.throws(
    () => Object.defineProperty(dom.classes.Element.prototype, "attachShadow", { value: () => null }),
    TypeError,
  );
  assert.deepEqual(
    reports.map((r) => r.api),
    ["<object> element", "<embed> element"],
  );
});

test("the frame watcher keeps the Array.from and Reflect.apply it found at installation", () => {
  const { scope, dom, added } = windowScope();
  const reports = install(scope, true);
  const host = dom.element("DIV", [dom.element("IFRAME")]);
  const from = Array.from;
  const apply = Reflect.apply;
  try {
    Array.from = (() => []) as typeof Array.from;
    Reflect.apply = (() => {
      throw new Error("replaced after installation");
    }) as typeof Reflect.apply;
    added([host]);
  } finally {
    Array.from = from;
    Reflect.apply = apply;
  }
  assert.deepEqual(dom.removed, ["IFRAME"]);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["<iframe> element"],
  );
});

test("an inserted node that is itself a shadow host has its open root observed and swept", () => {
  const { scope, dom, observed, added } = windowScope();
  // A root that the wrapped attachShadow did not create (attached before installation, as a clone's would be).
  const host = dom.element("DIV");
  const root = host.attachShadow({ mode: "open" });
  dom.append(root, dom.element("IFRAME"));
  const reports = install(scope, true);
  assert.deepEqual(dom.removed, []);
  added([host]);
  assert.ok(observed.includes(root));
  assert.deepEqual(dom.removed, ["IFRAME"]);
  assert.deepEqual(
    reports.map((r) => r.api),
    ["<iframe> element"],
  );
});
