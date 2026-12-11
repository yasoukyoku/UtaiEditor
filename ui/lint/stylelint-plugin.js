// SPDX-License-Identifier: GPL-3.0-or-later
// Local Stylelint rules of the UI lint (ADR-0023 item 3).
//
// utai/colour-literal-outside-token-source: a colour literal (hexadecimal colour, colour function or system colour
// keyword) may appear only in a custom property definition (--name: value) of a token source: a file named in the
// tokenSources option whose first comment is a generator header ("GENERATED ... Source: tokens.json"). Named colours
// are rejected everywhere by Stylelint's own color-named rule.
//
// utai/custom-property-defined: every var(--name) reads a custom property that the token sources or the same file
// define (as a declaration or with @property).
import fs from "node:fs";
import path from "node:path";
import stylelint from "stylelint";

const {
  createPlugin,
  utils: { report, ruleMessages, validateOptions },
} = stylelint;

const HEADER = /\bGENERATED\b[\s\S]*\bSource:\s*tokens\.json\b/;
const HEX = /(^|[^\w#&-])#(?:[0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})(?![\w-])/i;
const COLOUR_FUNCTION = /(^|[^\w-])(rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\(/i;
// CSS system colours (current and deprecated), checked in colour-bearing properties and in custom properties whose
// names look like colours (the --c- tokens), because the same words can be custom identifiers elsewhere (an
// animation called "highlight", a grid area called "menu", "background" in a transition list).
const SYSTEM_COLOURS = [
  "AccentColor", "AccentColorText", "ActiveText", "ButtonBorder", "ButtonFace", "ButtonText", "Canvas", "CanvasText",
  "Field", "FieldText", "GrayText", "Highlight", "HighlightText", "LinkText", "Mark", "MarkText", "SelectedItem",
  "SelectedItemText", "VisitedText", "ActiveBorder", "ActiveCaption", "AppWorkspace", "Background", "ButtonHighlight",
  "ButtonShadow", "CaptionText", "InactiveBorder", "InactiveCaption", "InactiveCaptionText", "InfoBackground",
  "InfoText", "Menu", "MenuText", "Scrollbar", "ThreeDDarkShadow", "ThreeDFace", "ThreeDHighlight",
  "ThreeDLightShadow", "ThreeDShadow", "Window", "WindowFrame", "WindowText",
];
const SYSTEM_COLOUR = new RegExp(`(^|[\\s,(/])(${SYSTEM_COLOURS.join("|")})(?=$|[\\s,)/])`, "i");
const COLOUR_PROPERTY = /color|background|border|outline|fill|stroke|shadow|caret|accent|column-rule|text-decoration|scrollbar/i;
const COLOUR_TOKEN = /^--c-/;
const VAR_USE = /var\(\s*(--[A-Za-z0-9_-]+)/g;
const VAR_DEF = /(--[A-Za-z0-9_-]+)\s*:/g;

// url(...) and quoted strings are opaque: a "#" in a fragment or a word in a font name is not a colour.
function opaque(value) {
  return value
    .replace(/url\(\s*(?:"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|[^)]*)\s*\)/gi, "url()")
    .replace(/"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'/g, '""');
}

const normalise = (file) => {
  const resolved = path.resolve(file);
  return process.platform === "win32" ? resolved.toLowerCase() : resolved;
};

function firstComment(root) {
  const first = root.first;
  return first?.type === "comment" ? first.text : "";
}

function stripComments(text) {
  return text.replace(/\/\*[\s\S]*?\*\//g, "");
}

const definitionCache = new Map();
function definitionsOf(file) {
  const key = normalise(file);
  if (!definitionCache.has(key)) {
    let names;
    try {
      names = new Set([...stripComments(fs.readFileSync(file, "utf8")).matchAll(VAR_DEF)].map((m) => m[1]));
    } catch {
      names = null;
    }
    definitionCache.set(key, names);
  }
  return definitionCache.get(key);
}

const secondary = {
  tokenSources: [(value) => typeof value === "string" && path.isAbsolute(value)],
};

const COLOUR_RULE = "utai/colour-literal-outside-token-source";
const colourMessages = ruleMessages(COLOUR_RULE, {
  rejected: (literal) =>
    `UI lint colour literals: "${literal}" is a colour literal outside the token source; use a variable generated from tokens.json (ADR-0023 item 3).`,
  header: () =>
    "UI lint colour literals: a file listed as a token source must start with its generator header (GENERATED ... Source: tokens.json).",
});

const colourRule = (primary, options) => (root, result) => {
  if (!validateOptions(result, COLOUR_RULE, { actual: primary, possible: [true] }, { actual: options, possible: secondary })) {
    return;
  }
  const file = root.source?.input?.file;
  const listed = file != null && (options?.tokenSources ?? []).some((source) => normalise(source) === normalise(file));
  const hasHeader = HEADER.test(firstComment(root));
  if (listed && !hasHeader) {
    report({ ruleName: COLOUR_RULE, result, node: root, message: colourMessages.header() });
  }
  const tokenSource = listed && hasHeader;
  root.walkDecls((decl) => {
    if (tokenSource && decl.prop.startsWith("--")) {
      return;
    }
    const value = opaque(decl.value);
    const found =
      value.match(HEX)?.[0]?.trim() ??
      value.match(COLOUR_FUNCTION)?.[0]?.trim() ??
      (COLOUR_PROPERTY.test(decl.prop) || COLOUR_TOKEN.test(decl.prop) ? value.match(SYSTEM_COLOUR)?.[2] : undefined);
    if (found != null) {
      report({ ruleName: COLOUR_RULE, result, node: decl, message: colourMessages.rejected(found), word: found });
    }
  });
};
colourRule.ruleName = COLOUR_RULE;
colourRule.messages = colourMessages;
colourRule.meta = { url: "docs/adr/0023-ui-framework-and-build-tool.md" };

const VAR_RULE = "utai/custom-property-defined";
const varMessages = ruleMessages(VAR_RULE, {
  undefined: (name) =>
    `UI lint CSS variables: ${name} is not defined by the token source or this file (ADR-0023 item 3).`,
  missing: (file) => `UI lint CSS variables: the token source ${path.basename(file)} cannot be read.`,
});

const varRule = (primary, options) => (root, result) => {
  if (!validateOptions(result, VAR_RULE, { actual: primary, possible: [true] }, { actual: options, possible: secondary })) {
    return;
  }
  const defined = new Set();
  for (const source of options?.tokenSources ?? []) {
    const names = definitionsOf(source);
    if (names == null) {
      report({ ruleName: VAR_RULE, result, node: root, message: varMessages.missing(source) });
      return;
    }
    names.forEach((name) => defined.add(name));
  }
  root.walkDecls((decl) => {
    if (decl.prop.startsWith("--")) {
      defined.add(decl.prop);
    }
  });
  root.walkAtRules("property", (rule) => defined.add(rule.params.trim()));
  root.walkDecls((decl) => {
    for (const match of decl.value.matchAll(VAR_USE)) {
      if (!defined.has(match[1])) {
        report({ ruleName: VAR_RULE, result, node: decl, message: varMessages.undefined(match[1]), word: match[1] });
      }
    }
  });
};
varRule.ruleName = VAR_RULE;
varRule.messages = varMessages;
varRule.meta = { url: "docs/adr/0023-ui-framework-and-build-tool.md" };

export default [createPlugin(COLOUR_RULE, colourRule), createPlugin(VAR_RULE, varRule)];
