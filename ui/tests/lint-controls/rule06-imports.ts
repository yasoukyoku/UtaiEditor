// Rule 6: audio libraries and direct file access, as static imports, re-exports, import() and require().
import { Howl } from "howler"; // @expect rule6
import "web-audio-beat-detector"; // @expect rule6
import "@ffmpeg/ffmpeg"; // @expect rule6
import "wavesurfer.js/dist/plugins/regions.js"; // @expect rule6
import "node:fs"; // @expect rule6
import "node:fs/promises"; // @expect rule6
import "fs/promises"; // @expect rule6
import "original-fs"; // @expect rule6
import "node:original-fs"; // @expect rule6
import "@tauri-apps/plugin-fs"; // @expect rule6
export { Player } from "tone"; // @expect rule6

declare const require: (name: string) => unknown;

export const howl = Howl;
export const stream = () => import("hls.js"); // @expect rule6
export const files = require("fs"); // @expect rule6
export const streamTemplate = () => import(`hls.js`); // @expect rule6
export const filesTemplate = require(`fs`); // @expect rule6
export const originalFiles = () => import("original-fs"); // @expect rule6
