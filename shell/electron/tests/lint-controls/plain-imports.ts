// SPDX-License-Identifier: GPL-3.0-or-later
// src/plain uses neither Electron nor child processes, as static imports, re-exports, import() and require().
import { app } from "electron"; // @expect electron
import type { BrowserWindow } from "electron/main"; // @expect electron
import { spawn } from "node:child_process"; // @expect rule8
export { ipcRenderer } from "electron/renderer"; // @expect electron
// @ts-expect-error There is no such file beside this one.
import "../main/window.ts"; // @expect electron
// @ts-expect-error There is no such file beside this one.
import "../preload.ts"; // @expect electron

declare const require: (name: string) => unknown;

export type Window = BrowserWindow;
export const used = [app, spawn];
export const later = () => import("electron"); // @expect electron
export const laterTemplate = () => import(`electron/main`); // @expect electron
export const loaded = require("electron"); // @expect electron
export const processes = () => import("child_process"); // @expect rule8
