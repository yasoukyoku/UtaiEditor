// SPDX-License-Identifier: GPL-3.0-or-later
// UI lint rule 10 (docs/dev/ui-audio-lint.md; ADR-0023 item 4): after the build, scan the complete output folder.
// It fails on files with a media extension, which also catches files copied unchanged from public/, and on data:
// URLs of audio or video types inside any emitted file, which catches small assets that the bundler inlined.
// vite.config.ts runs it when the bundle is closed; scripts/check-lint-controls.js runs it on generated folders.
import fs from "node:fs";
import path from "node:path";

export const MEDIA_EXTENSIONS = [
  "wav", "mp3", "ogg", "oga", "opus", "flac", "m4a", "aac", "weba", "webm", "mp4", "m4v", "mov", "mkv", "avi",
];
const MEDIA_FILE = new RegExp(`\\.(?:${MEDIA_EXTENSIONS.join("|")})$`, "i");
// data:audio/..., data:video/... and data:application/ogg, also with spaces or percent-encoded colon and slash.
const MEDIA_DATA_URL = /data(?::|%3a)\s*(?:audio|video)(?:\/|%2f)|data(?::|%3a)\s*application(?:\/|%2f)ogg/i;

/**
 * Scan a build output folder. Returns findings as "relative/path: reason" strings; an empty list means clean.
 * A missing folder, a link or an unreadable entry is a finding, so the check never passes by not looking.
 * @param {string} folder
 * @returns {string[]}
 */
export function scanOutputFolder(folder) {
  const findings = [];
  let stat;
  try {
    stat = fs.lstatSync(folder);
  } catch {
    return [`${folder}: output folder is missing`];
  }
  if (!stat.isDirectory()) {
    return [`${folder}: output path is not a folder`];
  }
  const walk = (directory) => {
    let entries;
    try {
      entries = fs.readdirSync(directory, { withFileTypes: true });
    } catch (error) {
      findings.push(`${path.relative(folder, directory) || "."}: cannot be listed (${error.code ?? error})`);
      return;
    }
    for (const entry of entries) {
      const full = path.join(directory, entry.name);
      const relative = path.relative(folder, full).split(path.sep).join("/");
      if (entry.isSymbolicLink()) {
        findings.push(`${relative}: link in the build output`);
      } else if (entry.isDirectory()) {
        walk(full);
      } else {
        if (MEDIA_FILE.test(entry.name)) {
          findings.push(`${relative}: media file`);
        }
        let content;
        try {
          content = fs.readFileSync(full).toString("latin1");
        } catch (error) {
          findings.push(`${relative}: cannot be read (${error.code ?? error})`);
          continue;
        }
        const match = content.match(MEDIA_DATA_URL);
        if (match) {
          findings.push(`${relative}: ${match[0]} URL`);
        }
      }
    }
  };
  walk(folder);
  return findings;
}
