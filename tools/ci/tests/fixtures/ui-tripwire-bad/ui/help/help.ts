import "../src/tripwire";

export const search = new Worker(new URL("./search.ts", import.meta.url), { type: "module" });
