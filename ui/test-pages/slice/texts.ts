// SPDX-License-Identifier: GPL-3.0-or-later
// Reads the texts of locales/ for this page, which needs plain texts with variables, and texts that depend on the value
// of one variable, only. The UI of the product will read the same files with @fluent/bundle (ADR-0016 item 15). Anything
// else in a file is an error here instead of a text that shows its syntax.

/** The text of "id" or "id.attribute" with its variables. As in Fluent, a variable without a value shows its name. */
export type Texts = (id: string, params?: Readonly<Record<string, unknown>>) => string;

const VARIABLE = /\{ \$(\w+) \}/g;

interface Text {
  /** The texts for values of this variable. */
  readonly variable: string;
  readonly variants: Map<string, string>;
  /** The text for every other value, or the only one. Missing until its line is read. */
  other?: string;
}

export function readTexts(source: string): Texts {
  const texts = new Map<string, Text>();
  let message = "";
  /** The text whose variants the lines give. */
  let open: Text | null = null;
  const plain = (text: string | undefined, line: string): string => {
    if (text === undefined || /[{}]/.test(text.replace(VARIABLE, ""))) throw new Error(`this page cannot read: ${line}`);
    return text;
  };
  for (const line of source.split(/\r?\n/)) {
    if (/^(#.*|\s*)$/.test(line)) continue;
    if (open !== null) {
      const [, isOther, value = "", text] = /^ +(\*)?\[(\w+)\] (.+)$/.exec(line) ?? [];
      if (text === undefined && open.other !== undefined && /^ +\}$/.test(line)) open = null;
      else if (isOther === undefined) open.variants.set(value, plain(text, line));
      else open.other = plain(text, line);
      continue;
    }
    const [, indent, name = "", text] = /^( +\.)?([a-z][a-z0-9-]*) = (.+)$/.exec(line) ?? [];
    if (indent === undefined) message = name;
    const [, variable] = /^\{ \$(\w+) ->$/.exec(text ?? "") ?? [];
    const read: Text = { variable: variable ?? "", variants: new Map() };
    if (variable === undefined) read.other = plain(message === "" ? undefined : text, line);
    else open = read;
    texts.set(indent === undefined ? name : `${message}.${name}`, read);
  }
  if (open !== null) throw new Error("this page cannot read: a text without its end");
  return (id, params = {}) => {
    const text = texts.get(id);
    const said = text?.variants.get(String(params[text.variable])) ?? text?.other;
    if (said === undefined) throw new Error(`there is no text ${id}`);
    return said.replace(VARIABLE, (_, name: string) => (Object.hasOwn(params, name) ? String(params[name]) : `{$${name}}`));
  };
}
