// SPDX-License-Identifier: GPL-3.0-or-later
// Reads the texts of locales/ for this page, which needs plain texts with variables only. The UI of the product will read
// the same files with @fluent/bundle (ADR-0016 item 15). Anything else in a file is an error here instead of a text that
// shows its syntax.

/** The text of "id" or "id.attribute" with its variables. As in Fluent, a variable without a value shows its name. */
export type Texts = (id: string, params?: Readonly<Record<string, unknown>>) => string;

const VARIABLE = /\{ \$(\w+) \}/g;

export function readTexts(source: string): Texts {
  const texts = new Map<string, string>();
  let message = "";
  for (const line of source.split(/\r?\n/)) {
    if (/^(#.*|\s*)$/.test(line)) continue;
    const [, indent, name = "", text = ""] = /^( +\.)?([a-z][a-z0-9-]*) = (.+)$/.exec(line) ?? [];
    if (indent === undefined) message = name;
    if (message === "" || /[{}]/.test(text.replace(VARIABLE, ""))) throw new Error(`this page cannot read: ${line}`);
    texts.set(indent === undefined ? name : `${message}.${name}`, text);
  }
  return (id, params = {}) => {
    const text = texts.get(id);
    if (text === undefined) throw new Error(`there is no text ${id}`);
    return text.replace(VARIABLE, (_, name: string) => (Object.hasOwn(params, name) ? String(params[name]) : `{$${name}}`));
  };
}
