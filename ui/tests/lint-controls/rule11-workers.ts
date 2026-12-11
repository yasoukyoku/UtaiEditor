// Rule 11: workers start only in the form whose tripwire import CI checks; no service workers and no worker globs.
// Lines without an expectation marker must not be reported.
declare const url: string;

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
