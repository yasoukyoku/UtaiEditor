// SPDX-License-Identifier: GPL-3.0-or-later
// What LanguageSetting.tsx draws before the first answer. Vite reads the page's sources as in the build, and React draws
// them once, without a browser. So no effect runs, and the lang of the document is not seen here.
import assert from "node:assert/strict";
import path from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import type { ComponentType } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";
import type { ViteDevServer } from "vite";

const page = fileURLToPath(new URL("../../test-pages/slice", import.meta.url));
let server: ViteDevServer;
before(async () => {
  server = await createServer({
    root: page,
    configFile: false,
    appType: "custom",
    logLevel: "error",
    // The message catalogues lie above the page.
    server: { middlewareMode: true, ws: false, watch: null, fs: { strict: false } },
    optimizeDeps: { noDiscovery: true },
  });
});
after(() => server.close());

test("the choice has a label, every language stands under its own name, and the region for notices is there from the start", async (t) => {
  const { LanguageSetting } = (await server.ssrLoadModule(path.join(page, "LanguageSetting.tsx"))) as {
    LanguageSetting: ComponentType<{ bridge: object }>;
  };
  for (const [system, label, same] of [
    ["en-GB", "Language", "Same as Windows"],
    ["ja-JP", "言語", "Windows の設定に合わせる"],
    ["zh-CN", "语言", "跟随系统"],
  ] as const) {
    t.mock.getter(navigator, "language", () => system);
    assert.equal(
      renderToStaticMarkup(createElement(LanguageSetting, { bridge: {} })),
      `<div class="actions"><label for="language">${label}</label><select id="language">` +
        `<option value="system" selected="">${same}</option>` +
        '<option value="en" lang="en">English</option><option value="ja" lang="ja">日本語</option>' +
        '<option value="zh" lang="zh">简体中文</option></select></div>' +
        '<div id="settings-notice" class="notice" role="status"></div>',
    );
    t.mock.restoreAll();
  }
});
