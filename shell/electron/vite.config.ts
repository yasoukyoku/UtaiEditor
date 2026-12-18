// SPDX-License-Identifier: GPL-3.0-or-later
// Bundles the shell into two scripts, main.cjs and preload.cjs, each of them whole: a preload in the sandbox cannot load
// another file, and a fault in main has to be caught from its first line on. scripts/pack.js refuses a third file.
// Callers pass --outDir and --emptyOutDir, because build outputs go outside the working tree (ADR-0018 item 3).
import { defineConfig } from "vite";

export default defineConfig({
  ssr: { noExternal: true },
  build: {
    ssr: true,
    // The Node of Electron 45.
    target: "node24",
    // The log names the place of a fault by its line in these files.
    minify: false,
    rolldownOptions: {
      input: { main: "src/main/main.ts", preload: "src/preload.ts" },
      external: ["electron", /^node:/],
      output: { format: "cjs", entryFileNames: "[name].cjs" },
    },
  },
});
