// SPDX-License-Identifier: GPL-3.0-or-later
import assert from "node:assert/strict";
import test from "node:test";
import { isOurs, locate, mayShow, serve, windowAddress, windowId } from "../src/plain/files.ts";

test("a window address carries its values and only our page may be shown", () => {
  const own = windowAddress({ number: 2, kind: "mixer", params: '{"name":"a & b","n":1}' });
  assert.equal(
    own,
    "utai-ui://app/index.html?window=w2&kind=mixer&params=%7B%22name%22%3A%22a+%26+b%22%2C%22n%22%3A1%7D",
  );
  assert.ok(mayShow(own));
  assert.ok(mayShow("utai-ui://app/index.html#x"));
  for (const refused of [
    "https://app/index.html",
    "utai-ui2://app/index.html",
    "utai-ui://app:8080/index.html",
    "utai-ui://app.example/index.html",
    "utai-ui://other/index.html",
    "utai-ui:/index.html",
    "utai-ui://app/",
    "utai-ui://app/assets/a.svg",
    "utai-ui://app/index.html/x",
    "about:blank",
    "about:srcdoc",
    "file:///index.html",
    "data:text/html,x",
    "javascript:void 0",
    "blob:utai-ui://app/0",
    "",
  ]) {
    assert.ok(!mayShow(refused), refused);
  }
});

test("a window keeps its id and its parameters in its address", () => {
  assert.equal(windowId(1), "main");
  assert.equal(windowId(2), "w2");
  const address = windowAddress({ number: 2, kind: "mixer", params: '{"n":1}' });
  assert.equal(new URL(address).search, "?window=w2&kind=mixer&params=%7B%22n%22%3A1%7D");
});

test("a document of our origin is ours whatever path it shows", () => {
  assert.ok(isOurs("utai-ui://app/index.html?window=main"));
  assert.ok(isOurs("utai-ui://app/elsewhere"));
  for (const foreign of [
    "utai-ui://other/index.html",
    "utai-ui://app.example/index.html",
    "utai-ui://app:1/index.html",
    "https://app/index.html",
    "about:blank",
    "",
  ]) {
    assert.ok(!isOurs(foreign), foreign);
  }
});

test("no name of a device is looked up", () => {
  const numbered = ["com", "lpt"].flatMap((name) => Array.from({ length: 9 }, (_, at) => `${name}${at + 1}`));
  for (const name of ["con", "prn", "aux", "nul", ...numbered]) assert.equal(locate(`/${name}.js`), null, name);
});

test("only plain names with a known type are looked up", () => {
  for (const [path, type] of [
    ["/index.html", "text/html; charset=utf-8"],
    ["/assets/index-Bx_1.js", "text/javascript; charset=utf-8"],
    ["/assets/a.css", "text/css; charset=utf-8"],
    ["/a.json", "application/json"],
    ["/a.svg", "image/svg+xml"],
    ["/a.png", "image/png"],
    ["/a.webp", "image/webp"],
    ["/assets/a.b.woff2", "font/woff2"],
    ["/console.js", "text/javascript; charset=utf-8"],
  ] as const) {
    assert.deepEqual(locate(path), { name: path.slice(1), type }, path);
  }
  for (const path of [
    "",
    "/",
    "index.html",
    "//index.html",
    "/assets//a.js",
    "/../a.js",
    "/assets/../a.js",
    "/./a.js",
    "/assets\\a.js",
    "/..\\a.js",
    "/%2e%2e/a.js",
    "/a%20b.js",
    "/c:a.js",
    "/a.js:stream.js",
    "/a.js.",
    "/a.js ",
    "/a.js\n",
    "/.hidden.js",
    "/assets./a.js",
    "/a",
    "/js",
    "/a.js/b",
    "/a.",
    "/a.txt",
    "/a.JS",
    "/a.constructor",
    "/a.wav",
    "/a.mp3",
    "/a.ogg",
    "/a.flac",
    "/a.mp4",
    "/a.webm",
    "/nul.js",
    "/NUL.js",
    "/Com1.html",
    "/aux.b.css",
    "/con/a.js",
    "/prn.js",
    "/lpt9.js",
    "/\u{661}.js",
    "/\u{e9}.js",
    "/a\0.js",
  ]) {
    assert.equal(locate(path), null, JSON.stringify(path));
  }
});

test("a file is served with its type and a missing one is not found", async () => {
  const asked: string[] = [];
  // As net.fetch does it: a missing file is a rejection, and a folder may be an answer that is not ok.
  const read = async (name: string) => {
    asked.push(name);
    if (name === "folder.js") return new Response("a list", { status: 500 });
    if (name !== "assets/a.js") throw new Error("net::ERR_FILE_NOT_FOUND");
    return new Response("1", { headers: { "content-type": "text/plain", "x-other": "y" } });
  };
  const found = await serve("GET", "utai-ui://app/assets/a.js?x", read);
  assert.deepEqual([found.status, await found.text()], [200, "1"]);
  assert.deepEqual(Object.fromEntries(found.headers), {
    "cache-control": "no-store",
    "content-type": "text/javascript; charset=utf-8",
    "x-content-type-options": "nosniff",
  });
  const status = async (method: string, path: string) =>
    (await serve(method, `utai-ui://${path}`, read)).status;
  assert.equal(await status("GET", "app/b.js"), 404);
  assert.equal(await status("GET", "app/folder.js"), 404);
  assert.deepEqual(asked.splice(0), ["assets/a.js", "b.js", "folder.js"]);
  // These are answered without a look at the folder.
  assert.equal(await status("GET", "app/a.txt"), 404);
  assert.equal(await status("GET", "other/assets/a.js"), 404);
  for (const method of ["HEAD", "POST"]) assert.equal(await status(method, "app/assets/a.js"), 405);
  assert.deepEqual(asked, []);
});

test("a page gets the response of the file itself, with our headers alone", async () => {
  // Electron passes on in native code only a response of net.fetch whose body is the stream that it had, neither read nor
  // locked. Those below are the headers of its file loader, and some that it could have.
  const theirs = {
    "content-type": "text/plain",
    "content-length": "1",
    "last-modified": "Thu, 01 Jan 1970 00:00:00 GMT",
    "access-control-allow-origin": "*",
    "cache-control": "max-age=60",
    "set-cookie": "a=b",
  };
  const file = new Response("1", { headers: theirs });
  file.headers.append("set-cookie", "c=d");
  const { body } = file;
  const found = await serve("GET", "utai-ui://app/a.js", () => Promise.resolve(file));
  assert.equal(found, file);
  assert.equal(found.body, body);
  assert.deepEqual([found.bodyUsed, found.body?.locked], [false, false]);
  assert.deepEqual(
    [...found.headers],
    [
      ["cache-control", "no-store"],
      ["content-type", "text/javascript; charset=utf-8"],
      ["x-content-type-options", "nosniff"],
    ],
  );
});
