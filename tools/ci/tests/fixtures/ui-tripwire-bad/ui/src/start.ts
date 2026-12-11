import Late from "./workers/late.ts?worker";

export function start() {
  const url = "./workers/plain.ts";
  const a = new Worker(url);
  const b = new Worker(new URL("./workers/plain.ts", import.meta.url));
  const c = new SharedWorker(new URL("./workers/reexport.ts", import.meta.url));
  importScripts("./legacy.js");
  return [a, b, c, new Late()];
}
