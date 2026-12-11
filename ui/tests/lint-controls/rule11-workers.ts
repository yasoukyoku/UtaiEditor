// Rule 11: workers start only in the form whose tripwire import CI checks; no service workers and no worker globs.
// Lines without an expectation marker must not be reported.
import Plain from "./plain.ts?worker";
import Shared from "./shared.ts?sharedworker";
import Inline from "./inline.ts?worker&inline"; // @expect rule11
import Typed from "./typed.ts?type=module&worker"; // @expect rule11
export { default as Again } from "./again.ts?worker";
export { default as Bad } from "./bad.ts?worker&inline"; // @expect rule11
export * from "./all.ts?worker&url"; // @expect rule11

declare const url: string;
declare const name: string;

export const a = new Worker(new URL("./render.ts", import.meta.url), { type: "module" });
export const b = new SharedWorker(new URL("./shared.ts", import.meta.url));
export const c = new window.Worker(new URL("./render.ts", import.meta.url)); // @expect rule11
export const d = new globalThis.SharedWorker(new URL("./shared.ts", import.meta.url)); // @expect rule11
export const e = Worker; // @expect rule11
export const f = Reflect.construct(Worker, [new URL("./render.ts", import.meta.url)]); // @expect rule11
export const g = new Worker(url); // @expect rule11
export const h = new Worker(new URL(`./render.ts`, import.meta.url)); // @expect rule11
export const i = new (Worker)(new URL("./render.ts", import.meta.url)); // @expect rule11
export const j = navigator.serviceWorker.register("/sw.js"); // @expect rule11
export const k = import.meta.glob("./workers/*.ts", { query: "?worker", eager: true }); // @expect rule11
export const l = import.meta.glob("./pages/*.ts");
export const m: Worker | null = null;
export function local(Worker: new () => object) {
  return new Worker();
}
export const n = new self.Worker(new URL("./render.ts", import.meta.url)); // @expect rule11
export const o = new Worker(new URL("./render.ts", location.href)); // @expect rule11
export const p = new (window as typeof globalThis).Worker(new URL("./render.ts", import.meta.url)); // @expect rule11
export const q = new globalThis!.SharedWorker(new URL("./shared.ts", import.meta.url)); // @expect rule11
const { Worker: Picked } = globalThis; // @expect rule11
const { serviceWorker } = navigator; // @expect rule11
export const r = [Picked, serviceWorker];
export type WorkerClass = typeof Worker;
export type SharedPrototype = typeof SharedWorker.prototype;
export async function load() {
  const a = await import("./dyn.ts?worker");
  const b = await import(`./tpl.ts?worker`);
  const c = await import(`./workers/${name}.ts?worker`); // @expect rule11
  return [a, b, c, Plain, Shared, Inline, Typed];
}
