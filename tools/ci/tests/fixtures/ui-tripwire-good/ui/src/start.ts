import Shared from "./workers/shared.ts?sharedworker";

export function start(_options: object) {
  const worker = new Worker(new URL("./workers/render.ts", import.meta.url), { type: "module" });
  return [worker, new Shared()];
}
