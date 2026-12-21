// SPDX-License-Identifier: GPL-3.0-or-later
// The language setting of the slice test page, with the texts that users read. LanguageSetting.tsx only draws this state.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { ShellError } from "../../src/bridge/rpcClient.ts";
import { errorCodes } from "../../src/generated/error-codes.ts";
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import type { ErrorObject } from "../../src/generated/protocol/types.ts";
import { DEFAULTS, followLanguage, LANGUAGES, languageOf, notice } from "../../test-pages/slice/language.ts";
import type { Language, LanguageState } from "../../test-pages/slice/language.ts";
import { readTexts } from "../../test-pages/slice/texts.ts";
import type { Texts } from "../../test-pages/slice/texts.ts";

const catalogue = (language: Language) =>
  ["errors", "settings"]
    .map((name) => readFileSync(new URL(`../../../locales/${language}/${name}.ftl`, import.meta.url), "utf8"))
    .join("\n");
const TEXTS = Object.fromEntries(LANGUAGES.map((each) => [each, readTexts(catalogue(each))])) as Record<Language, Texts>;

const coded = (code: string, params: ErrorObject["params"] = {}): ErrorObject => ({ code, params, englishDetail: "why" });

/** A bridge whose answers the test gives, and the states that the window has shown. */
function start() {
  const requests: { method: string; params: unknown; answer(result: unknown): void; fail(error: ErrorObject): void }[] = [];
  const listeners = new Map<string, (params: never) => void>();
  const bridge = {
    request: (method: string, params: unknown) =>
      new Promise((resolve, reject) => {
        requests.push({ method, params, answer: resolve, fail: (error) => reject(new ShellError(error)) });
      }),
    onNotification: (name: string, listener: (params: never) => void) => {
      listeners.set(name, listener);
      return () => listeners.delete(name);
    },
  } as unknown as ShellBridge;
  let state: LanguageState = DEFAULTS;
  let shown = 0;
  const setting = followLanguage(bridge, (next) => {
    state = next;
    shown++;
  });
  const settle = () => new Promise((resolve) => setImmediate(resolve));
  /** The oldest request without an answer; the window must have sent it. */
  const next = (method: string, params: unknown) => {
    const request = requests.shift();
    assert.deepEqual([request?.method, request?.params], [method, params]);
    return request as NonNullable<typeof request>;
  };
  return {
    ...setting,
    state: () => state,
    shown: () => shown,
    waiting: () => requests.length,
    listening: () => listeners.size,
    async answerGet(result: unknown) {
      next("settings.get", { key: "ui.language" }).answer(result);
      await settle();
    },
    async failGet(error: ErrorObject) {
      next("settings.get", { key: "ui.language" }).fail(error);
      await settle();
    },
    async endSet(value: string, error?: ErrorObject) {
      const request = next("settings.set", { key: "ui.language", value });
      if (error === undefined) request.answer(null);
      else request.fail(error);
      await settle();
    },
    notify: (name: string, params: unknown) => listeners.get(name)?.(params as never),
  };
}

test("every text of the three catalogues can be read, with nothing left of its syntax", () => {
  for (const language of LANGUAGES) {
    const text = TEXTS[language];
    for (const { fluentId, params } of Object.values(errorCodes)) {
      const values = Object.fromEntries(params.map((name) => [name, `<${name}>`]));
      for (const id of [fluentId, `${fluentId}.action`]) assert.doesNotMatch(text(id, values), /[{}]/, `${language} ${id}`);
    }
  }
  assert.equal(new Set(LANGUAGES.map((each) => TEXTS[each]("settings-language-name"))).size, 3);
  assert.equal(readTexts("a = b { $c }")("a"), "b {$c}");
  assert.throws(() => TEXTS.en("no-such-text"), /no-such-text/);
  for (const other of ["a = { -term }", "a = { $n ->", "a =", "    more of the line before", "    .action = of nothing"]) {
    assert.throws(() => readTexts(other), /cannot read/, other);
  }
});

test("the language of Windows counts until another one is chosen, and English when the product does not have it", () => {
  for (const [system, language] of [["ja-JP", "ja"], ["ja", "ja"], ["zh-CN", "zh"], ["zh-Hant-TW", "zh"], ["en-GB", "en"], ["de-DE", "en"], ["", "en"]] as const) {
    assert.equal(languageOf("system", system), language, system);
    assert.equal(languageOf("zh", system), "zh");
  }
});

test("a window shows the default until the answer comes, and then follows every change", async () => {
  const window = start();
  assert.equal(window.shown(), 0);
  assert.deepEqual(notice(DEFAULTS, TEXTS.en), []);
  await window.answerGet({ values: { "ui.language": "ja" } });
  assert.deepEqual(window.state(), { ...DEFAULTS, choice: "ja", known: true });
  window.notify("settings.changed", { key: "ui.language", value: "zh" });
  assert.equal(window.state().choice, "zh");
  await window.answerGet({ values: { "ui.language": "zh" } });
  window.notify("settings.changed", { key: "another.key", value: "en" });
  assert.equal(window.state().choice, "zh");
  await window.answerGet({ values: { "ui.language": "zh" } });
  window.stop();
  assert.equal(window.listening(), 0);
});

test("without a value, or with one that a person has got wrong, a window shows the default and says nothing", async () => {
  for (const values of [{}, { "ui.language": "fr" }, { "ui.language": null }, { "ui.language": ["ja"] }]) {
    const window = start();
    await window.answerGet({ values });
    assert.deepEqual(window.state(), DEFAULTS);
    assert.deepEqual(notice(window.state(), TEXTS.en), []);
  }
});

test("each error says in the user's language what happened, what to do and that the defaults are in use", async () => {
  const path = "<app root>\\config\\settings.json";
  const errors: [ErrorObject, string][] = [
    [coded("STORAGE_CANNOT_READ", { path, os_error: 32 }), errorCodes.STORAGE_CANNOT_READ.fluentId],
    // The usual advice, about other programs, permissions and the disk, would not help with a file that is too large.
    [coded("STORAGE_CANNOT_READ", { path, os_error: 223 }), "settings-too-large"],
    [coded("STORAGE_CANNOT_WRITE", { path, os_error: 223 }), "settings-too-large"],
    [coded("STORAGE_FORMAT_NEWER", { path, format: 2 }), errorCodes.STORAGE_FORMAT_NEWER.fluentId],
    [coded("IPC_PEER_GONE", { component: "core" }), errorCodes.IPC_PEER_GONE.fluentId],
    [coded("IPC_TIMEOUT", { component: "shell", timeout_ms: 5000 }), errorCodes.IPC_TIMEOUT.fluentId],
  ];
  for (const [error, id] of errors) {
    const window = start();
    await window.failGet(error);
    for (const language of LANGUAGES) {
      const text = TEXTS[language];
      const lines = notice(window.state(), text);
      assert.equal(lines.length, 3, `${language} ${error.code}`);
      assert.deepEqual(lines.slice(0, 2), [text(id, error.params), text(`${id}.action`, error.params)]);
      assert.equal(lines[2], text("settings-defaults"));
      assert.doesNotMatch(lines.join(), /[{}]/, `${language} ${error.code}`);
      if ("path" in error.params) assert.ok(lines[0]?.includes(path), lines[0]);
    }
  }
  const unknown = { ...DEFAULTS, error: coded("A_LATER_CODE") };
  assert.deepEqual(notice(unknown, TEXTS.en), ["A_LATER_CODE: why", "Default settings are in use."]);
});

test("a file that was set aside is named with both of its names, also after the next good choice", async () => {
  const setAside = { path: "config\\settings.json", keptAs: "config\\settings.json.corrupt-1", detail: "line 1" };
  const window = start();
  await window.answerGet({ values: {}, setAside });
  for (const language of LANGUAGES) {
    const lines = notice(window.state(), TEXTS[language]);
    assert.equal(lines.length, 3);
    assert.ok(lines[0]?.includes(setAside.path) && lines[0].includes(setAside.keptAs), lines[0]);
    assert.equal(lines[2], TEXTS[language]("settings-defaults"));
  }
  window.choose("ja");
  await window.endSet("ja");
  assert.equal(notice(window.state(), TEXTS.en).length, 2, "the defaults are no longer in use");
});

test("a bad file that core meets during a change is told in every window", async () => {
  const window = start();
  await window.answerGet({ values: { "ui.language": "en" } });
  window.notify("settings.changed", { key: "ui.language", value: "ja" });
  const setAside = { path: "a", keptAs: "b", detail: "c" };
  await window.answerGet({ values: { "ui.language": "ja" }, setAside });
  assert.deepEqual(window.state().setAside, setAside);
});

test("a choice shows at once and counts when core has written it", async () => {
  const window = start();
  await window.answerGet({ values: {} });
  window.choose("ja");
  assert.deepEqual([window.state().asked, window.state().choice], ["ja", "system"]);
  await window.endSet("ja");
  assert.deepEqual(window.state(), { ...DEFAULTS, choice: "ja", known: true });
  window.choose("system");
  await window.endSet("system");
  assert.deepEqual(window.state(), { ...DEFAULTS, known: true });
});

test("a choice that core could not write goes back, and the window says why until a choice succeeds", async () => {
  const window = start();
  await window.answerGet({ values: { "ui.language": "zh" } });
  window.choose("ja");
  await window.endSet("ja", coded("STORAGE_CANNOT_WRITE", { path: "p", os_error: 5 }));
  assert.deepEqual([window.state().asked, window.state().choice], [null, "zh"]);
  await window.answerGet({ values: { "ui.language": "zh" } });
  assert.equal(notice(window.state(), TEXTS.zh).length, 2, "the settings are still those of the file");
  window.choose("en");
  await window.endSet("en");
  assert.deepEqual(window.state(), { ...DEFAULTS, choice: "en", known: true });
});

test("when core found a bad file and could not write a new one, the window says both", async () => {
  const window = start();
  await window.answerGet({ values: { "ui.language": "zh" } });
  window.choose("ja");
  await window.endSet("ja", coded("STORAGE_CANNOT_WRITE", { path: "p", os_error: 112 }));
  await window.answerGet({ values: {}, setAside: { path: "p", keptAs: "p.corrupt-1", detail: "c" } });
  const text = TEXTS.en;
  assert.deepEqual(notice(window.state(), text), [
    text("error-storage-cannot-write", { path: "p", os_error: 112 }),
    text("error-storage-cannot-write.action"),
    text("settings-set-aside", { path: "p", kept_as: "p.corrupt-1" }),
    text("settings-set-aside.action"),
    text("settings-defaults"),
  ]);
});

test("a choice that is in the file although the write failed at its end counts, and the reason stays on show", async () => {
  const window = start();
  await window.answerGet({ values: {} });
  window.choose("ja");
  await window.endSet("ja", coded("STORAGE_CANNOT_WRITE", { path: "p", os_error: 5 }));
  window.notify("settings.changed", { key: "ui.language", value: "ja" });
  await window.answerGet({ values: { "ui.language": "ja" } });
  await window.answerGet({ values: { "ui.language": "ja" } });
  assert.deepEqual([window.state().choice, window.state().known], ["ja", true]);
  assert.equal(notice(window.state(), TEXTS.ja).length, 2);
});

test("a choice whose answer got lost is read again when core is back, and nothing asks for a restart any more", async () => {
  const gone = coded("IPC_PEER_GONE", { component: "core" });
  for (const inFile of ["ja", "en"]) {
    const window = start();
    await window.answerGet({ values: { "ui.language": "en" } });
    window.choose("ja");
    await window.endSet("ja", gone);
    await window.failGet(gone);
    assert.deepEqual([window.state().asked, window.state().choice], [null, "en"]);
    assert.equal(notice(window.state(), TEXTS.en).length, 2);
    window.notify("engine.status", {});
    await window.answerGet({ values: { "ui.language": inFile } });
    assert.deepEqual(window.state(), { ...DEFAULTS, choice: inFile, known: true });
  }
});

test("a change that comes before the first answer counts at once", async () => {
  const window = start();
  window.notify("settings.changed", { key: "ui.language", value: "zh" });
  assert.deepEqual([window.state().choice, window.state().known], ["zh", true]);
  // Core had made the change before it came to the request of this window.
  await window.answerGet({ values: { "ui.language": "zh" } });
  await window.answerGet({ values: { "ui.language": "zh" } });
  assert.deepEqual(window.state(), { ...DEFAULTS, choice: "zh", known: true });
});

test("of two quick choices the last one stays on show", async () => {
  const window = start();
  await window.answerGet({ values: {} });
  window.choose("ja");
  window.choose("zh");
  await window.endSet("ja");
  assert.deepEqual([window.state().asked, window.state().choice], ["zh", "ja"]);
  await window.endSet("zh");
  assert.deepEqual([window.state().asked, window.state().choice], [null, "zh"]);
});

test("a window that could not read the settings asks again when core is there, and only then", async () => {
  const window = start();
  await window.failGet(coded("IPC_PEER_GONE", { component: "core" }));
  assert.equal(window.waiting(), 0);
  window.notify("engine.status", {});
  await window.answerGet({ values: { "ui.language": "ja" } });
  assert.deepEqual(window.state(), { ...DEFAULTS, choice: "ja", known: true });
  window.notify("engine.status", {});
  assert.equal(window.waiting(), 0);
});

test("a window that is gone shows nothing any more", async () => {
  const window = start();
  window.stop();
  await window.answerGet({ values: { "ui.language": "ja" } });
  assert.equal(window.shown(), 0);
});
