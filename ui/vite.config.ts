// SPDX-License-Identifier: GPL-3.0-or-later
import path from "node:path";
import react from "@vitejs/plugin-react";
import { defineConfig, type Plugin } from "vite";
import { scanOutputFolder } from "./lint/bundle-scan.js";

// UI lint rule 10: the build fails when its complete output folder holds a media file or a media data: URL.
function noMediaInOutput(): Plugin {
  let outDir = "";
  return {
    name: "utai-no-media-in-output",
    apply: "build",
    configResolved(config) {
      outDir = path.resolve(config.root, config.build.outDir);
    },
    closeBundle() {
      const findings = scanOutputFolder(outDir);
      if (findings.length > 0) {
        throw new Error(`UI lint rule 10: media in the UI build output:\n${findings.join("\n")}`);
      }
    },
  };
}

// Build outputs go outside the working tree (ADR-0018 item 3): callers pass --outDir and --emptyOutDir.
export default defineConfig({
  plugins: [react(), noMediaInOutput()],
  build: {
    sourcemap: false,
  },
});
