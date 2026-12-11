// SPDX-License-Identifier: GPL-3.0-or-later
import { randomBytes } from "node:crypto";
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

// The development server injects the page's CSS as <style> elements, which the page's own CSP (style-src 'self')
// blocks. In the development server only, Vite puts a fresh nonce on the elements it injects (html.cspNonce) and this
// plugin adds that nonce to style-src in the page's CSP meta. Built pages keep their CSP unchanged, and
// tools/ci/check_ui_csp.py checks them.
function developmentStyleNonce(): Plugin {
  const nonce = randomBytes(18).toString("base64");
  const styleSource = /(<meta\s+http-equiv="Content-Security-Policy"\s+content="[^"]*?\bstyle-src\s+'self')/i;
  return {
    name: "utai-development-style-nonce",
    apply: "serve",
    config: () => ({ html: { cspNonce: nonce } }),
    transformIndexHtml: {
      order: "pre",
      handler(html) {
        if (!styleSource.test(html)) {
          throw new Error("utai-development-style-nonce: the page has no CSP meta element with style-src 'self'");
        }
        return html.replace(styleSource, `$1 'nonce-${nonce}'`);
      },
    },
  };
}

// Build outputs go outside the working tree (ADR-0018 item 3): callers pass --outDir and --emptyOutDir. No asset is
// inlined as a data: URL, which the CSP of rule 9 would block; `?inline` imports still inline on request.
export default defineConfig({
  plugins: [react(), noMediaInOutput(), developmentStyleNonce()],
  build: {
    sourcemap: false,
    assetsInlineLimit: 0,
  },
});
