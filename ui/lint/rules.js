// SPDX-License-Identifier: GPL-3.0-or-later
// The rule data of the UI lint (docs/dev/ui-audio-lint.md and ADR-0023 item 3). This module imports no package, so the
// shell packages can build their ESLint configuration from the same lists. Every message starts with a tag that
// names its rule ("UI lint rule 1:", "UI lint form controls:", ...); scripts/check-lint-controls.js matches on it.
// It imports only its own JSON data.

import audioPackages from "./audio-packages.json" with { type: "json" };
import mediaGlobals from "./media-globals.json" with { type: "json" };
import namedColours from "./named-colours.json" with { type: "json" };
import systemColours from "./system-colours.json" with { type: "json" };

export const MEDIA_TAGS = ["audio", "video", "source", "track", "object", "embed", "bgsound"];

// Rule 11: frames. A child window has its own globals, which the tripwire of this window does not reach.
export const FRAME_TAGS = ["iframe", "frame", "frameset"];

// The CSS named colours (the list of Stylelint's color-named rule), for the colour-literal rules.
export const NAMED_COLOURS = namedColours;
// CSS system colours (current and deprecated), shared with the Stylelint plugin.
export const SYSTEM_COLOURS = systemColours;

// Native form controls (ADR-0016 item 5: the control kit replaces them; the list of docs/design/design-direction.md).
export const FORM_CONTROLS = ["select", "input", "textarea", "button", "progress", "meter"];

// Rule 1. The runtime tripwire replaces the same list (rule 11, src/tripwire/install.ts).
export const MEDIA_GLOBALS = mediaGlobals;

// Rule 16 (globals part).
export const STORAGE_GLOBALS = ["localStorage", "sessionStorage", "indexedDB", "caches"];

// Rule 2 (member names).
export const MEDIA_MEMBERS = [
  "decodeAudioData",
  "createMediaElementSource",
  "createMediaStreamSource",
  "createMediaStreamDestination",
  "createOscillator",
  "createBufferSource",
  "createBuffer",
  "createGain",
  "createAnalyser",
  "audioWorklet",
  "setSinkId",
  "sinkId",
  "captureStream",
  "getUserMedia",
  "getDisplayMedia",
  "enumerateDevices",
  "selectAudioOutput",
  "baseLatency",
  "outputLatency",
  "getOutputTimestamp",
];

// Rule 6. tools/ci/check_locks.py reads the same file for the package denylist.
export const AUDIO_PACKAGES = audioPackages.names;
export const AUDIO_PACKAGE_PATTERNS = audioPackages.patterns;
// original-fs is Electron's name for fs without its changes for archives.
export const FILE_ACCESS_PACKAGES = ["@tauri-apps/plugin-fs", "node:fs", "fs", "original-fs", "node:original-fs"];
export const CHILD_PROCESS_PACKAGES = ["child_process", "node:child_process"];

// Files that the rules exempt. Each list is reviewed; keep them narrow.
// Rule 6: the one settings import and export module that may read and write files (none exists yet).
export const FILE_ACCESS_ALLOWED = [];
// Rule 3: the ClockReader module is exempt from the whole rule; the ClockSlave of the exempted video module only
// from the currentTime and playbackRate ban. The list for the ClockReader is empty because the module lies in src/bridge,
// outside the folders that the rule covers, and the ClockSlave does not exist yet.
export const CLOCK_READER = [];
export const CLOCK_SLAVE = [];
// Rule 15: the shell's window-manager bridge (does not exist yet).
export const POPOUT_ALLOWED = [];
// Form controls: the control kit and the test pages that need a native control.
export const CONTROL_KIT = ["src/kit/**"];
export const FORM_CONTROL_ALLOWED = ["test-pages/slice/**", "test-pages/log/**", "test-pages/clock/**", "test-pages/lyric/**"];

const alternation = (names) => names.map((name) => name.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")).join("|");
const MEDIA = alternation(MEDIA_TAGS);
const FRAMES = alternation(FRAME_TAGS);
const CONTROLS = alternation(FORM_CONTROLS);
// Selectors for a string test at `path`, written as a string literal or as a template literal without
// substitutions (`audio`), which has no .value of its own.
const strings = (prefix, path, pattern, message) => [
  { selector: `${prefix}[${path}.value=${pattern}]`, message },
  {
    selector: `${prefix}[${path}.type='TemplateLiteral'][${path}.expressions.length=0][${path}.quasis.0.value.cooked=${pattern}]`,
    message,
  },
];
// createElement and createElementNS with one of the tags, as a member or as a function imported under its own name.
const tagFactories = (tags, message) => [
  ...strings("CallExpression[callee.property.name=/^createElement(NS)?$/]", "arguments.0", `/^(${tags})$/i`, message),
  ...strings("CallExpression[callee.name='createElement']", "arguments.0", `/^(${tags})$/i`, message),
  ...strings("CallExpression[callee.property.name='createElementNS']", "arguments.1", `/^(${tags})$/i`, message),
];
// A module specifier pattern for esquery: the names (a "*" in a name matches anything) and their subpaths.
const MODULE_PATTERN = (names) =>
  `/^(?:${alternation(names).replace(/\\\*/g, ".*").replace(/\//g, "\\/")})(?:\\/.*)?$/`;

export const MESSAGES = {
  rule1: "UI lint rule 1: browser audio, media and speech APIs are banned in UI code (ADR-0008).",
  rule2: "UI lint rule 2: media creation and use are banned in UI code (ADR-0008).",
  rule3: "UI lint rule 3: audio time comes only from the engine clock record (ADR-0008).",
  rule4: "UI lint rule 4: media elements are banned in JSX (ADR-0008).",
  rule5: "UI lint rule 5: media tags in string content are banned (ADR-0008).",
  rule6: "UI lint rule 6: audio libraries and direct file access are banned in UI code (ADR-0003, ADR-0008).",
  rule7: "UI lint rule 7: nothing updates itself (ADR-0019).",
  rule8: "UI lint rule 8: the shell stays silent and starts no process (ADR-0015 item 12).",
  rule9: "UI lint rule 9: media tags and media attributes are banned in UI HTML (ADR-0008).",
  rule11: "UI lint rule 11: frames are banned in UI code; the tripwire cannot reach the globals of a child window (ADR-0008).",
  rule11ShadowRoot:
    "UI lint rule 11: declarative shadow roots are banned in pages; the tripwire does not see the shadow roots that the page parser creates, so a frame inside one would escape it (ADR-0008).",
  rule15: "UI lint rule 15: no same-heap pop-outs; the shell opens detached panels (ADR-0015 item 5).",
  rule16: "UI lint rule 16: no browser storage; settings and layouts live in config/ through core (ADR-0015 item 4).",
  formControls:
    "UI lint form controls: native form controls are used only inside the control kit (ADR-0016 item 5, ADR-0023 item 3).",
  colourLiterals:
    "UI lint colour literals: colours come from the token source, through CSS variables or the generated palette (ADR-0023 item 3).",
};

// Rules 1 and 16, and the global open() of rule 15, through no-restricted-globals with checkGlobalObject.
export function restrictedGlobals({ popout = true } = {}) {
  return {
    globals: [
      ...MEDIA_GLOBALS.map((name) => ({ name, message: MESSAGES.rule1 })),
      ...STORAGE_GLOBALS.map((name) => ({ name, message: MESSAGES.rule16 })),
      ...(popout ? [{ name: "open", message: MESSAGES.rule15 }] : []),
    ],
    checkGlobalObject: true,
  };
}

// Rule 6 (and rule 8's child_process ban for shell code) through no-restricted-imports. Dynamic import() and
// require() are covered by the selectors of moduleLoadSelectors().
export function restrictedImports({ fileAccess = true, childProcess = false } = {}) {
  const paths = [...AUDIO_PACKAGES, ...(fileAccess ? FILE_ACCESS_PACKAGES : [])].map((name) => ({
    name,
    message: MESSAGES.rule6,
  }));
  const patterns = [
    {
      group: [
        ...AUDIO_PACKAGE_PATTERNS,
        ...AUDIO_PACKAGES.map((name) => `${name}/*`),
        ...(fileAccess ? FILE_ACCESS_PACKAGES.map((name) => `${name}/*`) : []),
      ],
      message: MESSAGES.rule6,
    },
  ];
  if (childProcess) {
    paths.push(...CHILD_PROCESS_PACKAGES.map((name) => ({ name, message: MESSAGES.rule8 })));
    patterns.push({ group: CHILD_PROCESS_PACKAGES.map((name) => `${name}/*`), message: MESSAGES.rule8 });
  }
  return { paths, patterns };
}

export function moduleLoadSelectors(names, message) {
  const pattern = MODULE_PATTERN(names);
  return [
    ...strings("ImportExpression", "source", pattern, message),
    ...strings("CallExpression[callee.name='require']", "arguments.0", pattern, message),
  ];
}

// Selector lists, one per local selector rule (utai/syntax-*, see lint/eslint-plugin.js). Each kind of check has its
// own rule name, so that a group of files can switch one kind off or on without replacing the others: ESLint replaces
// a rule's options, rather than merging them, when a later configuration object matches the same file.

// Rules 2, 4, 5, 7, the frame part of rule 11 and the member part of rule 16: all UI code. Every string test also
// matches a template literal without substitutions.
export function syntaxBase() {
  const navigatorMedia = "/^(mediaDevices|mediaSession|audioSession)$/";
  return [
    // Rule 2.
    { selector: "NewExpression[callee.name='Audio']", message: MESSAGES.rule2 },
    ...tagFactories(MEDIA, MESSAGES.rule2),
    { selector: `MemberExpression[property.name=/^(${alternation(MEDIA_MEMBERS)})$/]`, message: MESSAGES.rule2 },
    ...strings("MemberExpression[computed=true]", "property", `/^(${alternation(MEDIA_MEMBERS)})$/`, MESSAGES.rule2),
    { selector: `MemberExpression[object.name='navigator'][property.name=${navigatorMedia}]`, message: MESSAGES.rule2 },
    ...strings("MemberExpression[object.name='navigator'][computed=true]", "property", navigatorMedia, MESSAGES.rule2),
    // Rule 4. eslint-plugin-react's react/forbid-elements does not install with ESLint 10 (ADR-0023).
    { selector: `JSXOpeningElement[name.name=/^(${MEDIA})$/]`, message: MESSAGES.rule4 },
    // Rule 5.
    { selector: `Literal[value=/<\\s*(${MEDIA})\\b/i]`, message: MESSAGES.rule5 },
    { selector: `TemplateElement[value.raw=/<\\s*(${MEDIA})\\b/i]`, message: MESSAGES.rule5 },
    // Rule 7.
    { selector: "MemberExpression[object.name='autoUpdater']", message: MESSAGES.rule7 },
    { selector: "MemberExpression[property.name='autoUpdater']", message: MESSAGES.rule7 },
    ...strings("MemberExpression[computed=true]", "property", "'autoUpdater'", MESSAGES.rule7),
    { selector: "ImportSpecifier[imported.name='autoUpdater']", message: MESSAGES.rule7 },
    { selector: "ObjectPattern > Property[key.name='autoUpdater']", message: MESSAGES.rule7 },
    // Rule 11: frames, in JSX, from the element factories and in string content.
    { selector: `JSXOpeningElement[name.name=/^(${FRAMES})$/]`, message: MESSAGES.rule11 },
    ...tagFactories(FRAMES, MESSAGES.rule11),
    { selector: `Literal[value=/<\\s*(${FRAMES})\\b/i]`, message: MESSAGES.rule11 },
    { selector: `TemplateElement[value.raw=/<\\s*(${FRAMES})\\b/i]`, message: MESSAGES.rule11 },
    // Rule 16 (member part).
    { selector: "MemberExpression[object.name='document'][property.name='cookie']", message: MESSAGES.rule16 },
    ...strings("MemberExpression[object.name='document'][computed=true]", "property", "'cookie'", MESSAGES.rule16),
    { selector: "MemberExpression[object.name='navigator'][property.name='storage']", message: MESSAGES.rule16 },
    ...strings("MemberExpression[object.name='navigator'][computed=true]", "property", "'storage'", MESSAGES.rule16),
  ];
}

// Rule 6: dynamic import() and require() of the banned modules, which no-restricted-imports does not see.
export function syntaxModuleLoads({ fileAccess = true } = {}) {
  return moduleLoadSelectors(
    [...AUDIO_PACKAGES, ...AUDIO_PACKAGE_PATTERNS, ...(fileAccess ? FILE_ACCESS_PACKAGES : [])],
    MESSAGES.rule6,
  );
}

// Rule 15 (syntax part; the global open() is in restrictedGlobals).
export function syntaxPopout() {
  return [
    {
      selector: "CallExpression[callee.object.name='window'][callee.property.name='open']",
      message: MESSAGES.rule15,
    },
    { selector: "MemberExpression[property.name='addPopoutGroup']", message: MESSAGES.rule15 },
  ];
}

// Rule 3: the modules that draw the playhead, meters or audition state. media: false leaves out the currentTime and
// playbackRate ban, for the ClockSlave.
export function syntaxClock({ media = true } = {}) {
  return [
    { selector: "MemberExpression[object.name='performance'][property.name='now']", message: MESSAGES.rule3 },
    { selector: "MemberExpression[object.name='Date'][property.name='now']", message: MESSAGES.rule3 },
    ...(media
      ? [{ selector: "MemberExpression[property.name=/^(currentTime|playbackRate)$/]", message: MESSAGES.rule3 }]
      : []),
  ];
}

// Native form controls outside the control kit.
export function syntaxFormControls() {
  return [
    { selector: `JSXOpeningElement[name.name=/^(${CONTROLS})$/]`, message: MESSAGES.formControls },
    ...tagFactories(CONTROLS, MESSAGES.formControls),
  ];
}

// Options of the local rule utai/colour-literals (colour literals in script strings, ADR-0023 item 3).
export function colourLiteralOptions() {
  return { namedColours: NAMED_COLOURS, systemColours: SYSTEM_COLOURS, message: MESSAGES.colourLiterals };
}

// Rule 8 for shell code, as docs/dev/ui-audio-lint.md gives it: any setAudioMuted argument other than the literal
// true is banned. The notification checks are the local rules utai/silent-notification and
// utai/no-notification-sound; child_process imports are in restrictedImports.
export function syntaxShell() {
  return [
    { selector: "MemberExpression[property.name='beep']", message: MESSAGES.rule8 },
    {
      selector: "CallExpression[callee.property.name='setAudioMuted']:not([arguments.0.value=true])",
      message: MESSAGES.rule8,
    },
    ...moduleLoadSelectors(CHILD_PROCESS_PACKAGES, MESSAGES.rule8),
  ];
}

// Rule 9 and the form-control rule for HTML, through html-eslint. Tag names are matched without regard to case.
const anyCase = (word) =>
  [...word].map((c) => (/[a-z]/.test(c) ? `[${c}${c.toUpperCase()}]` : c)).join("");
export function htmlRestrictedTags({ formControls = true } = {}) {
  const options = [
    { tagPatterns: MEDIA_TAGS.map((tag) => `^${anyCase(tag)}$`), message: MESSAGES.rule9 },
    { tagPatterns: FRAME_TAGS.map((tag) => `^${anyCase(tag)}$`), message: MESSAGES.rule11 },
  ];
  if (formControls) {
    options.push({ tagPatterns: FORM_CONTROLS.map((tag) => `^${anyCase(tag)}$`), message: MESSAGES.formControls });
  }
  return options;
}
export function htmlRestrictedAttrs() {
  return [
    {
      tagPatterns: [".*"],
      attrPatterns: ["autoplay", "muted", "controls"].map((attr) => `^${anyCase(attr)}$`),
      message: MESSAGES.rule9,
    },
    {
      tagPatterns: [".*"],
      attrPatterns: ["shadowrootmode", "shadowroot"].map((attr) => `^${anyCase(attr)}$`),
      message: MESSAGES.rule11ShadowRoot,
    },
  ];
}
// Colour literals in HTML attributes (html-eslint compiles these patterns with the u flag only, so letters are
// matched in either case through character classes). Colour attributes and style may hold no hexadecimal colour,
// colour function or named colour; a content attribute (theme-color) may not be one. url(#id) is a fragment.
export function htmlColourValues() {
  const hex = "(?<![Uu][Rr][Ll]\\(\\s*['\"]?)#(?:[0-9a-fA-F]{3,4}|[0-9a-fA-F]{6}|[0-9a-fA-F]{8})(?![0-9a-zA-Z_-])";
  const functions = ["rgb", "rgba", "hsl", "hsla", "hwb", "lab", "lch", "oklab", "oklch", "color"].map(anyCase).join("|");
  const named = NAMED_COLOURS.map(anyCase).join("|");
  return [
    {
      attrPatterns: ["fill", "stroke", "color", "stop-color", "flood-color", "lighting-color", "bgcolor", "style"].map(
        (attr) => `^${anyCase(attr)}$`,
      ),
      attrValuePatterns: [hex, `(?:^|[^0-9a-zA-Z_-])(?:${functions})\\(`, `(?:^|[\\s,(:])(?:${named})(?=$|[\\s,);])`],
      message: MESSAGES.colourLiterals,
    },
    {
      attrPatterns: [`^${anyCase("content")}$`],
      attrValuePatterns: [`^\\s*${hex}\\s*$`, `^\\s*(?:${functions})\\(`, `^\\s*(?:${named})\\s*$`],
      message: MESSAGES.colourLiterals,
    },
  ];
}
