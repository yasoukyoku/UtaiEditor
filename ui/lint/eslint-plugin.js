// SPDX-License-Identifier: GPL-3.0-or-later
// Local ESLint rules of the UI lint (docs/dev/ui-audio-lint.md; ADR-0023 item 3). This module imports nothing; the
// lists they need come through their options from lint/rules.js and ui/eslint.config.js.
//
// utai/ime-safe-enter (rule 17): a keydown or keypress handler that compares the key with Enter must first check
// both the composition flag and keyCode 229. Handlers passed as React props (JSX attributes and object properties
// named onKeyDown, onKeyPress and their Capture forms) receive React's synthetic event, which has no isComposing;
// there the flag must be read from the native event (e.nativeEvent.isComposing, or isComposing destructured from
// it). Handlers added with addEventListener("keydown" | "keypress") or assigned to .onkeydown or .onkeypress receive
// the native event and read e.isComposing. A function that is not attached in the file is checked when its type
// says it is a keyboard handler: its first parameter is typed as a keyboard event, or the function gets a handler
// type from its context (a declarator's annotation, `satisfies`, `as`, or the type argument of a wrapper such as
// useCallback). The type name is resolved through its binding: KeyboardEvent or KeyboardEventHandler imported from
// "react" (under any local name, or through a React namespace) is React's, the global KeyboardEvent is the DOM's, and
// a type that cannot be resolved accepts either form of the flag. "First" means earlier in the source text of the
// same handler.
//
// utai/silent-notification (rule 8): every `new Notification(...)` passes an object literal whose last silent
// property is the literal true, with no spread or computed key after it that could override it.
//
// utai/no-notification-sound (rule 8, Tauri): a sendNotification call passes a string or an object literal without
// a sound property, a spread or a computed key.
//
// utai/worker-form (rule 11): a worker is started only as `new Worker(new URL("<string>", import.meta.url), ...)` or
// the same with SharedWorker, written in that form, or through Vite's ?worker and ?sharedworker imports, so that
// tools/ci/check_ui_tripwire.py finds every worker and checks that it imports the tripwire first. Every other value
// reference to the Worker and SharedWorker globals (window.Worker, an alias, Reflect.construct, new Worker(url)),
// import.meta.glob calls that name workers, and service workers are reported.
//
// utai/colour-literals (ADR-0023 item 3): colour literals in script strings. Any string holding a colour function
// (rgb(, oklch(, ...), and any string that is a whole hexadecimal colour except in selector and id positions
// (querySelector("#add"), href="#top"). In colour positions (style objects, element.style assignments,
// style.setProperty, canvas fillStyle, strokeStyle and shadowColor, addColorStop, and the JSX colour attributes) a
// hexadecimal colour anywhere in the value is reported, and so is a CSS named colour in a colour-bearing property.
// Options: { namedColours, message }.
//
// utai/css-variable-defined (ADR-0023 item 3): every var(--name) in a script string names a custom property that
// the token source, a style sheet of the UI, or the same file defines (a "--name" key, setProperty("--name"), or
// "--name:" in a CSS text). Options: { defined }.

const REACT_HANDLERS = new Set(["onKeyDown", "onKeyDownCapture", "onKeyPress", "onKeyPressCapture"]);
const NATIVE_HANDLERS = new Set(["onkeydown", "onkeypress"]);
const EVENT_TYPES = new Set(["keydown", "keypress"]);
const ENTER_KEYS = new Set(["Enter", "NumpadEnter"]);
const KEY_PROPS = new Set(["key", "code"]);
const KEYCODE_PROPS = new Set(["keyCode", "which", "charCode"]);
const EQUALITY = new Set(["===", "==", "!==", "!="]);
const REACT_SOURCES = new Set(["react"]);
const KEYBOARD_EVENT = "KeyboardEvent";
const KEYBOARD_HANDLER = "KeyboardEventHandler";

const RULE8 = "UI lint rule 8: the shell stays silent and starts no process (ADR-0015 item 12).";
const RULE11 = "UI lint rule 11:";

function isFunctionNode(node) {
  return (
    node != null &&
    (node.type === "ArrowFunctionExpression" ||
      node.type === "FunctionExpression" ||
      node.type === "FunctionDeclaration")
  );
}

function staticName(node) {
  if (node == null) {
    return null;
  }
  if (node.type === "Identifier" || node.type === "JSXIdentifier") {
    return node.name;
  }
  if (node.type === "Literal" && typeof node.value === "string") {
    return node.value;
  }
  return null;
}

function literalValue(node) {
  if (node == null) {
    return undefined;
  }
  if (node.type === "Literal") {
    return node.value;
  }
  if (node.type === "TemplateLiteral" && node.expressions.length === 0) {
    return node.quasis[0].value.cooked;
  }
  return undefined;
}

// The static name of a member: x.name, x["name"] or x[`name`].
function memberPropName(node) {
  if (node == null || node.type !== "MemberExpression") {
    return null;
  }
  if (!node.computed) {
    return node.property.type === "Identifier" ? node.property.name : null;
  }
  const value = literalValue(node.property);
  return value === undefined || value === null ? null : String(value);
}

// The key of an object property when it can be read statically; null for a computed key that is not a literal.
function propertyKey(property) {
  if (property.computed) {
    const value = literalValue(property.key);
    return value === undefined || value === null ? null : String(value);
  }
  return staticName(property.key);
}

function unwrap(node) {
  // TypeScript wrappers such as `x as KeyboardEvent` or `x!` keep the same value.
  let current = node;
  while (
    current != null &&
    (current.type === "TSAsExpression" ||
      current.type === "TSNonNullExpression" ||
      current.type === "TSSatisfiesExpression" ||
      current.type === "TSTypeAssertion" ||
      current.type === "ChainExpression")
  ) {
    current = current.expression;
  }
  return current;
}

// The name a key value is read under: e.key (a member) or key (a destructured parameter or local).
function keyName(node) {
  if (node?.type === "Identifier") {
    return node.name;
  }
  return memberPropName(node);
}

function comparesMember(node, props, accept) {
  if (node.type !== "BinaryExpression" || !EQUALITY.has(node.operator)) {
    return false;
  }
  const pairs = [
    [unwrap(node.left), unwrap(node.right)],
    [unwrap(node.right), unwrap(node.left)],
  ];
  return pairs.some(([a, b]) => props.has(keyName(a)) && accept(literalValue(b)));
}

function isEnterComparison(node) {
  return (
    comparesMember(node, KEY_PROPS, (v) => ENTER_KEYS.has(v)) ||
    comparesMember(node, KEYCODE_PROPS, (v) => v === 13)
  );
}

function isEnterSwitchCase(node, parent) {
  return (
    node.type === "SwitchCase" &&
    parent != null &&
    parent.type === "SwitchStatement" &&
    (KEY_PROPS.has(keyName(unwrap(parent.discriminant))) || KEYCODE_PROPS.has(keyName(unwrap(parent.discriminant)))) &&
    (ENTER_KEYS.has(literalValue(node.test)) || literalValue(node.test) === 13)
  );
}

function is229Check(node) {
  return comparesMember(node, KEYCODE_PROPS, (v) => v === 229);
}

function findVariable(scope, name) {
  for (let s = scope; s != null; s = s.upper) {
    const variable = s.set.get(name);
    if (variable) {
      return variable;
    }
  }
  return null;
}

// Where a binding identifier comes from: the property keys it was destructured through, outermost first, and the
// value the pattern was taken from (a declarator's init; null for a parameter). `const { isComposing } =
// e.nativeEvent` gives keys ["isComposing"] and init e.nativeEvent; the parameter `({ nativeEvent: { isComposing } })`
// gives keys ["nativeEvent", "isComposing"] and no init. Null when a key cannot be read statically.
function bindingPath(id) {
  const keys = [];
  let node = id;
  for (;;) {
    let parent = node.parent;
    if (parent?.type === "AssignmentPattern" && parent.left === node) {
      node = parent;
      parent = node.parent;
    }
    if (parent?.type === "Property" && parent.value === node && parent.parent?.type === "ObjectPattern") {
      const key = propertyKey(parent);
      if (key == null) {
        return null;
      }
      keys.unshift(key);
      node = parent.parent;
      continue;
    }
    if (parent?.type === "VariableDeclarator" && parent.id === node) {
      return { keys, init: parent.init };
    }
    return { keys, init: null };
  }
}

// Whether a value is the native event of a React event: e.nativeEvent, a destructured nativeEvent, or a local that
// holds one.
function isNativeEventValue(node, sourceCode, depth = 0) {
  const value = unwrap(node);
  if (value == null || depth > 4) {
    return false;
  }
  if (value.type === "MemberExpression") {
    return memberPropName(value) === "nativeEvent";
  }
  if (value.type !== "Identifier") {
    return false;
  }
  const variable = findVariable(sourceCode.getScope(value), value.name);
  if (variable == null) {
    return value.name === "nativeEvent";
  }
  for (const def of variable.defs) {
    const path = def.name ? bindingPath(def.name) : null;
    if (path == null) {
      continue;
    }
    if (path.keys.at(-1) === "nativeEvent") {
      return true;
    }
    if (path.keys.length === 0 && path.init != null && isNativeEventValue(path.init, sourceCode, depth + 1)) {
      return true;
    }
  }
  return false;
}

// An identifier that is read, not declared or used as a property name.
function isRead(node, parent) {
  return (
    parent?.type !== "Property" &&
    !(parent?.type === "MemberExpression" && parent.property === node && !parent.computed) &&
    !(parent?.type === "VariableDeclarator" && parent.id === node) &&
    !(parent?.type === "AssignmentPattern" && parent.left === node)
  );
}

// A read of a composition flag: "react" for the native event's flag (e.nativeEvent.isComposing and its destructured
// forms), "native" for an event's own flag (e.isComposing, or a destructured isComposing), else null.
function composingRead(node, parent, sourceCode, depth = 0) {
  if (depth > 4) {
    return null;
  }
  if (node.type === "MemberExpression" && memberPropName(node) === "isComposing") {
    return isNativeEventValue(node.object, sourceCode) ? "react" : "native";
  }
  if (node.type !== "Identifier" || !isRead(node, parent)) {
    return null;
  }
  const variable = findVariable(sourceCode.getScope(node), node.name);
  for (const def of variable?.defs ?? []) {
    const path = def.name ? bindingPath(def.name) : null;
    if (path == null) {
      continue;
    }
    if (path.keys.at(-1) === "isComposing") {
      const fromNative =
        path.keys.at(-2) === "nativeEvent" || (path.keys.length === 1 && isNativeEventValue(path.init, sourceCode));
      return fromNative ? "react" : "native";
    }
    const init = unwrap(path.init);
    if (path.keys.length === 0 && init?.type === "MemberExpression") {
      // const flag = e.nativeEvent.isComposing;
      const read = composingRead(init, path.init.parent, sourceCode, depth + 1);
      if (read != null) {
        return read;
      }
    }
  }
  // A variable named isComposing that is not traced further counts as the event's own flag.
  return node.name === "isComposing" ? "native" : null;
}

// The import that binds a name: { source, imported } ("default" or "*" for those imports), or null.
function importOf(variable) {
  for (const def of variable?.defs ?? []) {
    if (def.type === "ImportBinding") {
      const spec = def.node;
      const imported =
        spec.type === "ImportSpecifier"
          ? staticName(spec.imported)
          : spec.type === "ImportDefaultSpecifier"
            ? "default"
            : "*";
      return { source: def.parent?.source?.value, imported };
    }
  }
  return null;
}

// What a type annotation names: { what: "event" | "handler", mode: "react" | "native" | "either" }, or null.
function typeKind(node, sourceCode, depth = 0) {
  if (node == null || depth > 4) {
    return null;
  }
  switch (node.type) {
    case "TSTypeReference":
      return referenceKind(node, sourceCode, depth);
    case "TSUnionType":
    case "TSIntersectionType": {
      const kinds = node.types.map((type) => typeKind(type, sourceCode, depth + 1)).filter(Boolean);
      if (kinds.length === 0) {
        return null;
      }
      const [first] = kinds;
      const same = kinds.every((kind) => kind.what === first.what && kind.mode === first.mode);
      return same ? first : { what: first.what, mode: "either" };
    }
    case "TSFunctionType": {
      // (e: KeyboardEvent) => void is a handler of that event.
      let param = node.params?.[0];
      if (param?.type === "AssignmentPattern") {
        param = param.left;
      }
      const kind = typeKind(param?.typeAnnotation?.typeAnnotation, sourceCode, depth + 1);
      return kind?.what === "event" ? { what: "handler", mode: kind.mode } : null;
    }
    default:
      return null;
  }
}

function referenceKind(node, sourceCode, depth) {
  const typeName = node.typeName;
  const scope = sourceCode.getScope(node);
  const whatOf = (name) => (name === KEYBOARD_EVENT ? "event" : name === KEYBOARD_HANDLER ? "handler" : null);
  if (typeName.type === "Identifier") {
    const variable = findVariable(scope, typeName.name);
    if (variable == null || variable.defs.length === 0) {
      // A global of the DOM library.
      return typeName.name === KEYBOARD_EVENT ? { what: "event", mode: "native" } : null;
    }
    const binding = importOf(variable);
    if (binding != null) {
      const what = whatOf(binding.imported);
      return what == null ? null : { what, mode: REACT_SOURCES.has(binding.source) ? "react" : "either" };
    }
    for (const def of variable.defs) {
      if (def.node?.type === "TSTypeAliasDeclaration") {
        return typeKind(def.node.typeAnnotation, sourceCode, depth + 1);
      }
    }
    return null;
  }
  if (typeName.type === "TSQualifiedName" && typeName.left.type === "Identifier") {
    const what = whatOf(typeName.right.name);
    if (what == null) {
      return null;
    }
    const variable = findVariable(scope, typeName.left.name);
    const binding = importOf(variable);
    if (binding != null) {
      return { what, mode: REACT_SOURCES.has(binding.source) ? "react" : "either" };
    }
    // The global React namespace of @types/react.
    if ((variable == null || variable.defs.length === 0) && typeName.left.name === "React") {
      return { what, mode: "react" };
    }
    return { what, mode: "either" };
  }
  return null;
}

function parameterAnnotation(fn) {
  let param = fn.params[0];
  if (param?.type === "AssignmentPattern") {
    param = param.left;
  }
  return param?.typeAnnotation?.typeAnnotation ?? null;
}

// The type a function gets from its context: `fn as T`, `fn satisfies T`, the type argument of a wrapper call such as
// useCallback<T>(fn, deps), or the annotation of the declarator it initialises (directly or through such a call).
function contextualType(fn) {
  let node = fn;
  let parent = fn.parent;
  while (parent?.type === "TSNonNullExpression") {
    node = parent;
    parent = parent.parent;
  }
  if (parent?.type === "TSAsExpression" || parent?.type === "TSSatisfiesExpression") {
    return parent.typeAnnotation;
  }
  if (parent?.type === "CallExpression" && parent.arguments[0] === node) {
    const typeArgument = (parent.typeArguments ?? parent.typeParameters)?.params?.[0];
    if (typeArgument != null) {
      return typeArgument;
    }
    node = parent;
    parent = parent.parent;
  }
  if (parent?.type === "VariableDeclarator" && parent.init === node) {
    return parent.id.typeAnnotation?.typeAnnotation ?? null;
  }
  return null;
}

function resolveHandler(node, sourceCode) {
  const value = unwrap(node);
  if (value == null) {
    return null;
  }
  if (value.type === "JSXExpressionContainer") {
    return resolveHandler(value.expression, sourceCode);
  }
  if (isFunctionNode(value)) {
    return value;
  }
  if (value.type === "CallExpression") {
    // useCallback(fn, deps) and similar wrappers.
    const first = unwrap(value.arguments[0]);
    return isFunctionNode(first) ? first : null;
  }
  if (value.type === "Identifier") {
    const variable = findVariable(sourceCode.getScope(value), value.name);
    if (variable == null) {
      return null;
    }
    for (const def of variable.defs) {
      if (isFunctionNode(def.node)) {
        return def.node;
      }
      if (def.node.type === "VariableDeclarator") {
        const resolved = resolveHandler(def.node.init, sourceCode);
        if (resolved) {
          return resolved;
        }
      }
    }
  }
  return null;
}

function walk(node, parent, visitorKeys, visit) {
  visit(node, parent);
  const keys = visitorKeys[node.type] ?? [];
  for (const key of keys) {
    const child = node[key];
    if (Array.isArray(child)) {
      for (const item of child) {
        if (item && typeof item.type === "string") {
          walk(item, node, visitorKeys, visit);
        }
      }
    } else if (child && typeof child.type === "string") {
      walk(child, node, visitorKeys, visit);
    }
  }
}

/** @type {import("eslint").Rule.RuleModule} */
const imeSafeEnter = {
  meta: {
    type: "problem",
    docs: {
      description: "Require an IME composition check before Enter in keydown and keypress handlers (UI lint rule 17)",
    },
    schema: [],
    messages: {
      react:
        "UI lint rule 17: this {{kind}} handler receives React's synthetic event and compares the key with Enter without first checking e.nativeEvent.isComposing and keyCode === 229 (IME-safe Enter).",
      native:
        "UI lint rule 17: this {{kind}} handler compares the key with Enter without first checking e.isComposing and keyCode === 229 (IME-safe Enter).",
      either:
        "UI lint rule 17: this {{kind}} handler compares the key with Enter without first checking the composition flag (e.isComposing, or e.nativeEvent.isComposing on React's event) and keyCode === 229 (IME-safe Enter).",
    },
  },
  create(context) {
    const sourceCode = context.sourceCode;
    // Handlers attached in this file, with the event each attachment delivers, and functions typed as handlers.
    // Both are checked at the end of the file, so that the order in which they are visited does not matter: an
    // attachment decides the event; the type decides only for a function that is not attached here.
    const attached = new Map();
    const typed = new Map();

    function attach(valueNode, kind, mode) {
      const fn = resolveHandler(valueNode, sourceCode);
      if (fn == null) {
        // A name that does not resolve here (an import, a prop passed through) is checked where it is defined.
        return;
      }
      const modes = attached.get(fn) ?? new Map();
      attached.set(fn, modes);
      if (!modes.has(mode)) {
        modes.set(mode, kind);
      }
    }

    function noteTyped(fn) {
      const annotation = parameterAnnotation(fn);
      const param = typeKind(annotation, sourceCode);
      if (param?.what === "event") {
        typed.set(fn, { mode: param.mode, kind: param.mode === "react" ? "React keyboard event" : "keyboard event" });
        return;
      }
      const context = typeKind(contextualType(fn), sourceCode);
      if (context?.what === "handler") {
        typed.set(fn, { mode: context.mode, kind: context.mode === "react" ? "React keyboard event" : "keyboard event" });
        return;
      }
      // An annotation that names a keyboard event in a form not resolved above is still checked, with either flag.
      if (param == null && annotation != null && /KeyboardEvent/.test(sourceCode.getText(annotation))) {
        typed.set(fn, { mode: "either", kind: "keyboard event" });
      }
    }

    function checkFunction(fn, kind, mode) {
      const enters = [];
      const composingChecks = [];
      const keyCodeChecks = [];
      walk(fn.body, fn, sourceCode.visitorKeys, (node, parent) => {
        if (isEnterComparison(node) || isEnterSwitchCase(node, parent)) {
          enters.push(node);
        }
        const read = composingRead(node, parent, sourceCode);
        if (read != null && (mode === "either" || read === mode)) {
          composingChecks.push(node.range[0]);
        }
        if (is229Check(node)) {
          keyCodeChecks.push(node.range[0]);
        }
      });
      for (const enter of enters) {
        const at = enter.range[0];
        const guarded = composingChecks.some((p) => p < at) && keyCodeChecks.some((p) => p < at);
        if (!guarded) {
          context.report({ node: enter, messageId: mode, data: { kind } });
          return true;
        }
      }
      return false;
    }

    return {
      FunctionDeclaration: noteTyped,
      FunctionExpression: noteTyped,
      ArrowFunctionExpression: noteTyped,
      JSXAttribute(node) {
        const name = staticName(node.name);
        if ((REACT_HANDLERS.has(name) || NATIVE_HANDLERS.has(name)) && node.value != null) {
          // JSX handler props always receive React's synthetic event, whatever their spelling.
          attach(node.value, name, "react");
        }
      },
      Property(node) {
        if (node.parent?.type !== "ObjectExpression") {
          return;
        }
        const name = propertyKey(node);
        if (REACT_HANDLERS.has(name)) {
          attach(node.value, name, "react");
        } else if (NATIVE_HANDLERS.has(name)) {
          attach(node.value, name, "native");
        }
      },
      CallExpression(node) {
        const callee = unwrap(node.callee);
        const name = callee?.type === "Identifier" ? callee.name : memberPropName(callee);
        if (name !== "addEventListener") {
          return;
        }
        const type = literalValue(node.arguments[0]);
        if (EVENT_TYPES.has(type)) {
          attach(node.arguments[1], type, "native");
        }
      },
      AssignmentExpression(node) {
        const name = memberPropName(unwrap(node.left));
        if (NATIVE_HANDLERS.has(name)) {
          attach(node.right, name, "native");
        }
      },
      "Program:exit"() {
        for (const fn of new Set([...attached.keys(), ...typed.keys()])) {
          const modes = attached.get(fn) ?? new Map([[typed.get(fn).mode, typed.get(fn).kind]]);
          for (const [mode, kind] of modes) {
            if (checkFunction(fn, kind, mode)) {
              break;
            }
          }
        }
      },
    };
  },
};

/** @type {import("eslint").Rule.RuleModule} */
const silentNotification = {
  meta: {
    type: "problem",
    docs: { description: "Require silent: true in every new Notification(...) of UI and shell code (UI lint rule 8)" },
    schema: [],
    messages: {
      missing: `${RULE8} Every new Notification(...) passes an options object literal whose last silent property is the literal true, with no spread or computed key after it.`,
    },
  },
  create(context) {
    // Properties are applied in order, so the last silent property wins, and a later spread or computed key may
    // override it.
    function silentIsTrue(object) {
      let silent = false;
      for (const property of object.properties) {
        if (property.type !== "Property") {
          silent = false;
          continue;
        }
        const key = propertyKey(property);
        if (key == null) {
          silent = false;
        } else if (key === "silent") {
          silent = property.kind === "init" && property.value.type === "Literal" && property.value.value === true;
        }
      }
      return silent;
    }
    return {
      NewExpression(node) {
        if (staticName(unwrap(node.callee)) !== "Notification" && memberPropName(unwrap(node.callee)) !== "Notification") {
          return;
        }
        const silent = node.arguments.some((arg) => unwrap(arg)?.type === "ObjectExpression" && silentIsTrue(unwrap(arg)));
        if (!silent) {
          context.report({ node, messageId: "missing" });
        }
      },
    };
  },
};

/** @type {import("eslint").Rule.RuleModule} */
const noNotificationSound = {
  meta: {
    type: "problem",
    docs: { description: "Reject a sound property in Tauri notification options (UI lint rule 8)" },
    schema: [],
    messages: {
      sound: `${RULE8} Tauri notification options carry no sound property.`,
      unverifiable: `${RULE8} pass sendNotification a string or an object literal without spreads or computed keys, so the absence of a sound property can be checked.`,
    },
  },
  create(context) {
    return {
      CallExpression(node) {
        const callee = unwrap(node.callee);
        if (staticName(callee) !== "sendNotification" && memberPropName(callee) !== "sendNotification") {
          return;
        }
        for (const raw of node.arguments) {
          const arg = unwrap(raw);
          if (arg.type === "ObjectExpression") {
            const keys = arg.properties.map((p) => (p.type === "Property" ? propertyKey(p) : null));
            if (keys.includes("sound")) {
              context.report({ node: arg, messageId: "sound" });
            } else if (keys.includes(null)) {
              context.report({ node: arg, messageId: "unverifiable" });
            }
          } else if (!(arg.type === "Literal" && typeof arg.value === "string") && arg.type !== "TemplateLiteral") {
            context.report({ node: arg, messageId: "unverifiable" });
          }
        }
      },
    };
  },
};

const WORKER_GLOBALS = new Set(["Worker", "SharedWorker"]);
const GLOBAL_OBJECTS = new Set(["window", "self", "globalThis"]);
// The text form that tools/ci/check_ui_tripwire.py recognises.
const WORKER_TEXT = /^new\s+(?:Shared)?Worker\s*\(\s*new\s+URL\s*\(\s*(['"])[^'"]+\1\s*,\s*import\.meta\.url\s*\)/;

function isImportMeta(node) {
  return node?.type === "MetaProperty" && node.meta.name === "import" && node.property.name === "meta";
}

/** @type {import("eslint").Rule.RuleModule} */
const workerForm = {
  meta: {
    type: "problem",
    docs: { description: "Start workers only in the form whose tripwire import CI checks (UI lint rule 11)" },
    schema: [],
    messages: {
      form: `${RULE11} start a worker only as new Worker(new URL("./file", import.meta.url), ...) or new SharedWorker in the same form, or through a ?worker or ?sharedworker import, so that CI can check that the worker imports the tripwire first.`,
      glob: `${RULE11} import.meta.glob does not load workers; import each worker with ?worker or new Worker(new URL(...)).`,
      service: `${RULE11} service workers are banned; CI cannot check that they import the tripwire.`,
    },
  },
  create(context) {
    const sourceCode = context.sourceCode;

    function allowed(identifier) {
      const construction = identifier.parent;
      if (construction?.type !== "NewExpression" || construction.callee !== identifier) {
        return false;
      }
      const url = construction.arguments[0];
      if (url?.type !== "NewExpression" || url.callee.type !== "Identifier" || url.callee.name !== "URL") {
        return false;
      }
      const [spec, base] = url.arguments;
      const literal = spec?.type === "Literal" && typeof spec.value === "string";
      const importMetaUrl = base?.type === "MemberExpression" && isImportMeta(base.object) && memberPropName(base) === "url";
      return literal && importMetaUrl && WORKER_TEXT.test(sourceCode.getText(construction));
    }

    function references(scope, name) {
      return [
        ...(scope.set.get(name)?.references ?? []),
        ...scope.through.filter((reference) => reference.identifier.name === name),
      ];
    }

    return {
      "Program:exit"(program) {
        const globalScope = sourceCode.getScope(program);
        for (const name of WORKER_GLOBALS) {
          for (const reference of references(globalScope, name)) {
            if (reference.isTypeReference === true && reference.isValueReference !== true) {
              continue;
            }
            if (!allowed(reference.identifier)) {
              context.report({ node: reference.identifier, messageId: "form" });
            }
          }
        }
        for (const name of GLOBAL_OBJECTS) {
          for (const reference of references(globalScope, name)) {
            const member = reference.identifier.parent;
            if (member?.type === "MemberExpression" && member.object === reference.identifier &&
                WORKER_GLOBALS.has(memberPropName(member))) {
              context.report({ node: member, messageId: "form" });
            }
          }
        }
      },
      MemberExpression(node) {
        if (memberPropName(node) === "serviceWorker") {
          context.report({ node, messageId: "service" });
        }
      },
      CallExpression(node) {
        const callee = unwrap(node.callee);
        if (callee?.type === "MemberExpression" && isImportMeta(callee.object) && memberPropName(callee) === "glob" &&
            /worker/i.test(node.arguments.map((arg) => sourceCode.getText(arg)).join(" "))) {
          context.report({ node, messageId: "glob" });
        }
      },
    };
  },
};

const COLOUR_FUNCTION = /(?:^|[^\w-])(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\(/i;
const HEX_WHOLE = /^\s*#(?:[0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})\s*$/i;
const HEX_ANY = /(?:^|[^\w#&-])#(?:[0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})(?![\w-])/i;
// Style properties that carry colours (camelCase and kebab-case).
const COLOUR_KEY = /colou?r|background|border|outline|fill|stroke|shadow|caret|accent|column-?rule|text-?decoration|scrollbar/i;
const CANVAS_COLOURS = new Set(["fillStyle", "strokeStyle", "shadowColor"]);
const JSX_COLOUR_ATTRIBUTES = new Set(["fill", "stroke", "color", "stopColor", "floodColor", "lightingColor"]);
const SELECTOR_CALLS = new Set(["querySelector", "querySelectorAll", "closest", "matches", "getElementById"]);
const ID_ATTRIBUTES = new Set(["href", "id", "htmlFor", "xlinkHref"]);

// url(...) and quoted strings inside a CSS value are opaque: "#abc" in url(#abc) is a fragment, not a colour.
function opaque(value) {
  return value
    .replace(/url\(\s*(?:"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|[^)]*)\s*\)/gi, "url()")
    .replace(/"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'/g, '""');
}

// The strings of a Literal or a TemplateLiteral.
function stringsOf(node) {
  if (node.type === "Literal") {
    return typeof node.value === "string" ? [node.value] : [];
  }
  return node.quasis.map((quasi) => quasi.value.cooked ?? quasi.value.raw);
}

// Where a string literal is used, through value-preserving wrappers: { kind: "style", key } in a colour position, or
// { kind: "selector" } where a "#..." string is a selector or an id; otherwise null.
function stringPosition(node) {
  let value = node;
  let parent = node.parent;
  while (
    parent != null &&
    (parent.type === "TSAsExpression" ||
      parent.type === "TSSatisfiesExpression" ||
      parent.type === "TSNonNullExpression" ||
      (parent.type === "ConditionalExpression" && parent.test !== value) ||
      parent.type === "LogicalExpression")
  ) {
    value = parent;
    parent = parent.parent;
  }
  if (parent?.type === "JSXExpressionContainer") {
    value = parent;
    parent = parent.parent;
  }
  if (parent?.type === "Property" && parent.value === value && parent.parent?.type === "ObjectExpression") {
    const key = propertyKey(parent);
    const object = parent.parent;
    const holder = object.parent;
    const styleObject =
      (holder?.type === "JSXExpressionContainer" && holder.parent?.type === "JSXAttribute" &&
        staticName(holder.parent.name) === "style") ||
      (holder?.type === "Property" && holder.value === object && propertyKey(holder) === "style");
    if (styleObject && key != null) {
      return { kind: "style", key };
    }
    return ID_ATTRIBUTES.has(key) ? { kind: "selector" } : null;
  }
  if (parent?.type === "AssignmentExpression" && parent.right === value) {
    const left = unwrap(parent.left);
    const name = memberPropName(left);
    if (CANVAS_COLOURS.has(name)) {
      return { kind: "style", key: "color" };
    }
    if (left?.type === "MemberExpression" && memberPropName(unwrap(left.object)) === "style" && name != null) {
      return { kind: "style", key: name };
    }
    return null;
  }
  if (parent?.type === "CallExpression") {
    const callee = unwrap(parent.callee);
    const name = callee?.type === "Identifier" ? callee.name : memberPropName(callee);
    const index = parent.arguments.indexOf(value);
    if (name === "setProperty" && index === 1) {
      return { kind: "style", key: String(literalValue(parent.arguments[0]) ?? "") };
    }
    if (name === "addColorStop" && index === 1) {
      return { kind: "style", key: "color" };
    }
    if (SELECTOR_CALLS.has(name) && index === 0) {
      return { kind: "selector" };
    }
    return null;
  }
  if (parent?.type === "JSXAttribute" && parent.value === value) {
    const name = staticName(parent.name);
    if (JSX_COLOUR_ATTRIBUTES.has(name)) {
      return { kind: "style", key: "color" };
    }
    return ID_ATTRIBUTES.has(name) ? { kind: "selector" } : null;
  }
  return null;
}

/** @type {import("eslint").Rule.RuleModule} */
const colourLiterals = {
  meta: {
    type: "problem",
    docs: { description: "Reject colour literals in script strings outside the token source (ADR-0023 item 3)" },
    schema: [
      {
        type: "object",
        properties: {
          namedColours: { type: "array", items: { type: "string" } },
          message: { type: "string" },
        },
        required: ["namedColours", "message"],
        additionalProperties: false,
      },
    ],
  },
  create(context) {
    const { namedColours, message } = context.options[0];
    const named = new RegExp(`(?:^|[\\s,(/])(?:${namedColours.join("|")})(?=$|[\\s,)/;])`, "i");
    function check(node) {
      const position = stringPosition(node);
      for (const text of stringsOf(node)) {
        const css = opaque(text);
        const found =
          COLOUR_FUNCTION.test(text) ||
          (position?.kind !== "selector" && HEX_WHOLE.test(text)) ||
          (position?.kind === "style" && (HEX_ANY.test(css) || (COLOUR_KEY.test(position.key) && named.test(css))));
        if (found) {
          context.report({ node, message });
          return;
        }
      }
    }
    return { Literal: check, TemplateLiteral: check };
  },
};

const VAR_USE = /var\(\s*(--[A-Za-z0-9_-]+)/g;
const VAR_DEF = /(--[A-Za-z0-9_-]+)\s*:/g;

/** @type {import("eslint").Rule.RuleModule} */
const cssVariableDefined = {
  meta: {
    type: "problem",
    docs: { description: "Require var(--name) in script strings to name a defined custom property (ADR-0023 item 3)" },
    schema: [
      {
        type: "object",
        properties: { defined: { type: "array", items: { type: "string" } } },
        required: ["defined"],
        additionalProperties: false,
      },
    ],
    messages: {
      undefined:
        "UI lint CSS variables: {{name}} is not defined by the token source, a style sheet of the UI or this file (ADR-0023 item 3).",
    },
  },
  create(context) {
    const defined = new Set(context.options[0].defined);
    const uses = [];
    function strings(node) {
      for (const text of stringsOf(node)) {
        for (const match of text.matchAll(VAR_DEF)) {
          defined.add(match[1]);
        }
        for (const match of text.matchAll(VAR_USE)) {
          uses.push({ node, name: match[1] });
        }
      }
    }
    return {
      Literal: strings,
      TemplateLiteral: strings,
      Property(node) {
        const key = propertyKey(node);
        if (key?.startsWith("--")) {
          defined.add(key);
        }
      },
      CallExpression(node) {
        const callee = unwrap(node.callee);
        const first = literalValue(node.arguments[0]);
        if (memberPropName(callee) === "setProperty" && typeof first === "string" && first.startsWith("--")) {
          defined.add(first);
        }
      },
      "Program:exit"() {
        for (const { node, name } of uses) {
          if (!defined.has(name)) {
            context.report({ node, messageId: "undefined", data: { name } });
          }
        }
      },
    };
  },
};

// A copy of what ESLint's no-restricted-syntax does, under several names (utai/syntax-*): each kind of selector
// check is its own rule, so that a group of files can switch one kind off without replacing the options of the
// others (see the selector lists in lint/rules.js). Options: objects { selector, message }.
function selectorRule(description) {
  return {
    meta: {
      type: "problem",
      docs: { description },
      schema: {
        type: "array",
        items: {
          type: "object",
          properties: { selector: { type: "string" }, message: { type: "string" } },
          required: ["selector", "message"],
          additionalProperties: false,
        },
      },
    },
    create(context) {
      const visitors = {};
      for (const { selector, message } of context.options) {
        const previous = visitors[selector];
        visitors[selector] = (node) => {
          previous?.(node);
          context.report({ node, message });
        };
      }
      return visitors;
    },
  };
}

export default {
  meta: { name: "utai-ui-lint", version: "0.0.0" },
  rules: {
    "ime-safe-enter": imeSafeEnter,
    "silent-notification": silentNotification,
    "no-notification-sound": noNotificationSound,
    "worker-form": workerForm,
    "colour-literals": colourLiterals,
    "css-variable-defined": cssVariableDefined,
    "syntax-base": selectorRule("Rules 2, 4, 5, 7, 11 and 16 of the UI lint"),
    "syntax-module-loads": selectorRule("Rule 6 of the UI lint: dynamic import() and require()"),
    "syntax-popout": selectorRule("Rule 15 of the UI lint"),
    "syntax-clock": selectorRule("Rule 3 of the UI lint"),
    "syntax-form-controls": selectorRule("Native form controls outside the control kit"),
    "syntax-shell": selectorRule("Rule 8 of the UI lint"),
  },
};
