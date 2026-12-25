// SPDX-License-Identifier: GPL-3.0-or-later
// What LanguageSetting.tsx draws before the first answer, DocumentPanel.tsx for each state of the document, and the button
// of SlicePage.tsx that starts the sound again and its notice for a Play that was not taken. Vite reads the page's sources
// as in the build, and React draws them once, without a browser. So no effect runs, and the lang of the document is not
// seen here.
import assert from "node:assert/strict";
import path from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { createElement } from "react";
import type { ComponentType, ReactNode } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { createServer } from "vite";
import type { ViteDevServer } from "vite";
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import type { EngineStatus } from "../../src/generated/protocol/types.ts";
import { OPENING } from "../../test-pages/slice/document.ts";
import type { Button, DocumentState } from "../../test-pages/slice/document.ts";
import type { Texts } from "../../test-pages/slice/texts.ts";
import { coded, fakeBridge, TEXTS } from "./bridge.ts";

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

/** The buttons among the elements that a component returned, by their ids, in their order. */
function buttons(node: ReactNode): Map<string, { disabled?: boolean; onClick(): void }> {
  const found = new Map();
  for (const each of [node].flat() as ReactNode[]) {
    if (typeof each !== "object" || each === null || !("props" in each)) continue;
    const props = each.props as { id: string; children?: ReactNode };
    if (each.type === "button") found.set(props.id, props);
    else for (const [id, inner] of buttons(props.children)) found.set(id, inner);
  }
  return found;
}

test("the button that starts the sound again is there only while it can help, and asks core for it", async () => {
  type Props = { audio: EngineStatus | undefined; bridge: ShellBridge; run(request: Promise<unknown>): void };
  const { StartAgain } = (await server.ssrLoadModule(path.join(page, "SlicePage.tsx"))) as {
    StartAgain(props: Props): ReactNode;
  };
  const { bridge, answer, waiting } = fakeBridge();
  const asked: Promise<unknown>[] = [];
  const drawn = (audio?: EngineStatus) => buttons(StartAgain({ audio, bridge, run: (request) => asked.push(request) }));
  for (const audio of [undefined, { state: "running" }, { state: "restarting" }] as const) assert.equal(drawn(audio).size, 0);
  const button = drawn({ state: "down", error: coded("PROC_STAYS_OFF", { component: "audio" }) }).get("start-again");
  assert.equal(waiting(), 0);
  button?.onClick();
  await answer("engine.startAgain", {}, {});
  assert.deepEqual(await Promise.all(asked), [{}]);
});

test("a Play that was not taken has a notice in the language of the window", async (t) => {
  const load = (name: string) => server.ssrLoadModule(path.join(page, `${name}.tsx`));
  const { PlaybackNotice } = (await load("SlicePage")) as {
    PlaybackNotice(props: { refused: boolean; text: Texts }): ReactNode;
  };
  const { LanguageSetting } = (await load("LanguageSetting")) as {
    LanguageSetting: ComponentType<{ bridge: object; children(text: Texts): ReactNode }>;
  };
  const region = (inner: string) => `<div id="playback-notice" class="notice" role="status">${inner}</div>`;
  // With the texts that the page itself has.
  const drawn = (refused: boolean) => {
    const children = (text: Texts) => PlaybackNotice({ refused, text });
    return renderToStaticMarkup(createElement(LanguageSetting, { bridge: {}, children }));
  };
  for (const [system, language, says] of [
    ["en-GB", "en", "The playback did not start"],
    ["ja-JP", "ja", "再生は始まりませんでした"],
    ["zh-CN", "zh", "播放没有开始"],
  ] as const) {
    t.mock.getter(navigator, "language", () => system);
    const text = TEXTS[language];
    const said = text("playback-refused");
    assert.ok(said.includes(says), said);
    const notice = region(`<p>${said}</p><p>${text("playback-refused.action")}</p>`);
    assert.ok(drawn(true).endsWith(notice), drawn(true));
    assert.ok(drawn(false).endsWith(region("")), drawn(false));
    t.mock.restoreAll();
  }
});

test("the page has the region for notices from the start, and the buttons only while there is no document", async () => {
  const load = (name: string) => server.ssrLoadModule(path.join(page, `${name}.tsx`));
  const { SlicePage } = (await load("SlicePage")) as { SlicePage: ComponentType<{ shell: object }> };
  const shell = { bridge: { windowId: "main:1" }, kind: "main", params: {} };
  assert.match(
    renderToStaticMarkup(createElement(SlicePage, { shell })),
    /<div id="document-notice" class="notice" role="status"><\/div>.*<output id="document" [^>]*>not known yet<.*<div id="playback-notice" /,
  );

  type View = (props: { state: DocumentState; text: Texts; press(button: Button): void }) => ReactNode;
  const { DocumentView } = (await load("DocumentPanel")) as { DocumentView: View };
  const error = coded("STORAGE_CORRUPT", { path: "p" });
  const pressed: Button[] = [];
  const view = (change: Partial<DocumentState>) => {
    const state = { ...OPENING, ...change };
    const drawn = DocumentView({ state, text: TEXTS.ja, press: (button) => pressed.push(button) });
    return { html: renderToStaticMarkup(drawn), buttons: buttons(drawn) };
  };
  for (const [change, reading] of [
    [{ revision: 3 }, "open at revision 3"],
    [{ error: coded("IPC_PEER_GONE", { component: "core" }) }, "not known: IPC_PEER_GONE"],
  ] as const) {
    const { html, buttons } = view(change);
    assert.ok(html.includes(`>${reading}</output>`), html);
    assert.equal(buttons.size, 0);
  }
  const none = view({ error });
  assert.ok(none.html.includes(">none: STORAGE_CORRUPT</output>"), none.html);
  assert.ok(none.html.includes(`<p>${TEXTS.ja("document-closed")}</p>`), none.html);
  assert.deepEqual([...none.buttons.keys()], ["doc-again", "doc-new"]);
  const notReplayed = (before: boolean) => coded("JOURNAL_NOT_REPLAYED", { path: "p", starts: 2, before });
  assert.deepEqual([...view({ error: notReplayed(false) }).buttons.keys()], ["doc-again", "doc-new"]);
  const all = view({ error: notReplayed(true) });
  assert.deepEqual([...all.buttons.keys()], ["doc-again", "doc-before", "doc-new"]);
  const question = view({ error, asking: true });
  assert.deepEqual([...question.buttons.keys()], ["doc-new-no", "doc-new-yes"]);
  for (const button of [...all.buttons.values(), ...question.buttons.values()]) {
    assert.ok(button.disabled !== true);
    button.onClick();
  }
  assert.deepEqual(pressed, ["again", "before", "new", "no", "yes"]);
  const waiting = view({ error: notReplayed(true), asked: "before" });
  assert.ok([...waiting.buttons.values()].every(({ disabled }) => disabled));
});
