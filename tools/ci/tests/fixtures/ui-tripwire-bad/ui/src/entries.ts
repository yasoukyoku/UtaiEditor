import "./tripwire";

// new Worker(new URL("./workers/commented.ts", import.meta.url)) in a comment is still checked.
export const workers = [
  new Worker(new URL("./workers/glob.ts", import.meta.url)),
  new Worker(new URL("./workers/typed.ts", import.meta.url)),
  new Worker(new URL("./workers/template.ts", import.meta.url)),
  new Worker(new URL("./workers/regex.ts", import.meta.url)),
  new Worker(new URL("./workers/same-line.ts", import.meta.url)),
];
