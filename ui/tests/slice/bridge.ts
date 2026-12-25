// SPDX-License-Identifier: GPL-3.0-or-later
// What the tests of the slice test page share: a bridge whose answers the test gives, and the texts that users read.
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { ShellError } from "../../src/bridge/rpcClient.ts";
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import type { ErrorObject } from "../../src/generated/protocol/types.ts";
import { LANGUAGES } from "../../test-pages/slice/language.ts";
import type { Language } from "../../test-pages/slice/language.ts";
import { readTexts } from "../../test-pages/slice/texts.ts";
import type { Texts } from "../../test-pages/slice/texts.ts";

const catalogue = (language: Language) =>
  ["document", "errors", "playback", "settings"]
    .map((name) => readFileSync(new URL(`../../../locales/${language}/${name}.ftl`, import.meta.url), "utf8"))
    .join("\n");
export const TEXTS = Object.fromEntries(LANGUAGES.map((each) => [each, readTexts(catalogue(each))])) as Record<
  Language,
  Texts
>;

export const coded = (code: string, params: ErrorObject["params"] = {}): ErrorObject => ({
  code,
  params,
  englishDetail: "why",
});

export function fakeBridge() {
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
  /** The oldest request without an answer; the window must have sent it. */
  const next = (method: string, params: unknown) => {
    const request = requests.shift();
    assert.deepEqual([request?.method, request?.params], [method, params]);
    return request as NonNullable<typeof request>;
  };
  const settle = () => new Promise((resolve) => setImmediate(resolve));
  return {
    bridge,
    waiting: () => requests.length,
    listening: () => listeners.size,
    notify: (name: string, params: unknown) => listeners.get(name)?.(params as never),
    async answer(method: string, params: unknown, result: unknown) {
      next(method, params).answer(result);
      await settle();
    },
    async fail(method: string, params: unknown, error: ErrorObject) {
      next(method, params).fail(error);
      await settle();
    },
  };
}
