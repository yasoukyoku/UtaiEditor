// SPDX-License-Identifier: GPL-3.0-or-later
// Local ESLint rules of the UI lint (docs/dev/ui-audio-lint.md). This module imports nothing.
//
// utai/ime-safe-enter (rule 17): a keydown or keypress handler that compares the key with Enter must first check
// both the composition flag and keyCode 229. Handlers passed as React props (JSX attributes and object properties
// named onKeyDown, onKeyPress and their Capture forms) receive React's synthetic event, which has no isComposing;
// there the flag must be read from the native event (e.nativeEvent.isComposing). Handlers added with
// addEventListener("keydown" | "keypress") or assigned to .onkeydown or .onkeypress receive the native event and
// read e.isComposing. "First" means earlier in the source text of the same handler.
//
// utai/silent-notification (rule 8, Electron): every `new Notification(...)` passes an object literal with
// `silent: true`.
//
// utai/no-notification-sound (rule 8, Tauri): a sendNotification call passes a string or an object literal without
// a `sound` property.

const REACT_HANDLERS = new Set(["onKeyDown", "onKeyDownCapture", "onKeyPress", "onKeyPressCapture"]);
const NATIVE_HANDLERS = new Set(["onkeydown", "onkeypress"]);
const EVENT_TYPES = new Set(["keydown", "keypress"]);
const ENTER_KEYS = new Set(["Enter", "NumpadEnter"]);
const KEY_PROPS = new Set(["key", "code"]);
const KEYCODE_PROPS = new Set(["keyCode", "which", "charCode"]);
const EQUALITY = new Set(["===", "==", "!==", "!="]);

const RULE8 = "UI lint rule 8: the shell stays silent and starts no process (ADR-0015 item 12).";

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

function memberPropName(node) {
  if (node == null || node.type !== "MemberExpression") {
    return null;
  }
  if (!node.computed) {
    return node.property.type === "Identifier" ? node.property.name : null;
  }
  return node.property.type === "Literal" ? String(node.property.value) : null;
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

// The composition flag as React handlers must read it: <anything>.nativeEvent.isComposing, or
// nativeEvent.isComposing after destructuring nativeEvent.
function isNativeEventComposing(node) {
  return (
    node.type === "MemberExpression" &&
    memberPropName(node) === "isComposing" &&
    keyName(unwrap(node.object)) === "nativeEvent"
  );
}

// The composition flag of a native event: <anything>.isComposing, but not through nativeEvent, or a destructured
// isComposing.
function isDirectComposing(node, parent) {
  if (node.type === "MemberExpression") {
    return memberPropName(node) === "isComposing" && !isNativeEventComposing(node);
  }
  // A read of a destructured isComposing; not a destructuring pattern, an object literal entry or a property name.
  return (
    node.type === "Identifier" &&
    node.name === "isComposing" &&
    parent?.type !== "Property" &&
    !(parent?.type === "MemberExpression" && parent.property === node && !parent.computed)
  );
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
    },
  },
  create(context) {
    const sourceCode = context.sourceCode;
    const checked = new WeakSet();

    // A handler given by a name that does not resolve here (an import, a prop passed through) is checked where it
    // is defined: by its attachment there, or by the KeyboardEvent annotation of its first parameter (below).
    function checkHandler(valueNode, kind, react) {
      const fn = resolveHandler(valueNode, sourceCode);
      if (fn != null) {
        checkFunction(fn, kind, react);
      }
    }

    function checkFunction(fn, kind, react) {
      if (checked.has(fn)) {
        return;
      }
      checked.add(fn);
      const enters = [];
      const composingChecks = [];
      const keyCodeChecks = [];
      const composing = react ? isNativeEventComposing : isDirectComposing;
      walk(fn.body, fn, sourceCode.visitorKeys, (node, parent) => {
        if (isEnterComparison(node) || isEnterSwitchCase(node, parent)) {
          enters.push(node);
        }
        if (composing(node, parent)) {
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
          context.report({ node: enter, messageId: react ? "react" : "native", data: { kind } });
          return;
        }
      }
    }

    // Any function whose first parameter is annotated as a keyboard event is a handler, wherever it is attached.
    // React's type (React.KeyboardEvent, or KeyboardEvent<...> imported from react) means the synthetic event.
    function typedHandler(fn) {
      const annotation = fn.params[0]?.typeAnnotation?.typeAnnotation;
      if (annotation == null) {
        return;
      }
      const text = sourceCode.getText(annotation);
      if (!/\bKeyboardEvent\b/.test(text)) {
        return;
      }
      const react = /\bReact\.KeyboardEvent\b|\bKeyboardEvent\s*</.test(text);
      checkFunction(fn, react ? "React keyboard event" : "keyboard event", react);
    }

    return {
      FunctionDeclaration: typedHandler,
      FunctionExpression: typedHandler,
      ArrowFunctionExpression: typedHandler,
      JSXAttribute(node) {
        const name = staticName(node.name);
        if (REACT_HANDLERS.has(name) || NATIVE_HANDLERS.has(name)) {
          if (node.value == null) {
            return;
          }
          // JSX handler props always receive React's synthetic event, whatever their spelling.
          checkHandler(node.value, name, true);
        }
      },
      Property(node) {
        if (node.parent?.type !== "ObjectExpression") {
          return;
        }
        const name = staticName(node.key);
        if (REACT_HANDLERS.has(name)) {
          checkHandler(node.value, name, true);
        } else if (NATIVE_HANDLERS.has(name)) {
          checkHandler(node.value, name, false);
        }
      },
      CallExpression(node) {
        if (memberPropName(unwrap(node.callee)) !== "addEventListener") {
          return;
        }
        const type = literalValue(node.arguments[0]);
        if (EVENT_TYPES.has(type)) {
          checkHandler(node.arguments[1], type, false);
        }
      },
      AssignmentExpression(node) {
        const name = memberPropName(unwrap(node.left));
        if (NATIVE_HANDLERS.has(name)) {
          checkHandler(node.right, name, false);
        }
      },
    };
  },
};

function objectHasProperty(node, name, accept = () => true) {
  return (
    node?.type === "ObjectExpression" &&
    node.properties.some((p) => p.type === "Property" && staticName(p.key) === name && accept(p.value))
  );
}

/** @type {import("eslint").Rule.RuleModule} */
const silentNotification = {
  meta: {
    type: "problem",
    docs: { description: "Require silent: true in every new Notification(...) of UI and shell code (UI lint rule 8)" },
    schema: [],
    messages: {
      missing: `${RULE8} Every new Notification(...) passes an options object literal with silent: true.`,
    },
  },
  create(context) {
    return {
      NewExpression(node) {
        if (staticName(unwrap(node.callee)) !== "Notification" && memberPropName(unwrap(node.callee)) !== "Notification") {
          return;
        }
        const silent = node.arguments.some((arg) =>
          objectHasProperty(unwrap(arg), "silent", (value) => value.type === "Literal" && value.value === true),
        );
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
      unverifiable: `${RULE8} pass sendNotification a string or an object literal, so the absence of a sound property can be checked.`,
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
            if (objectHasProperty(arg, "sound") || arg.properties.some((p) => p.type === "SpreadElement")) {
              context.report({ node: arg, messageId: objectHasProperty(arg, "sound") ? "sound" : "unverifiable" });
            }
          } else if (!(arg.type === "Literal" && typeof arg.value === "string") && arg.type !== "TemplateLiteral") {
            context.report({ node: arg, messageId: "unverifiable" });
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
    "syntax-base": selectorRule("Rules 2, 4, 5, 7 and 16 of the UI lint"),
    "syntax-module-loads": selectorRule("Rule 6 of the UI lint: dynamic import() and require()"),
    "syntax-popout": selectorRule("Rule 15 of the UI lint"),
    "syntax-clock": selectorRule("Rule 3 of the UI lint"),
    "syntax-form-controls": selectorRule("Native form controls outside the control kit"),
    "syntax-colour-literals": selectorRule("Colour literals outside the token source"),
    "syntax-shell": selectorRule("Rule 8 of the UI lint"),
  },
};
