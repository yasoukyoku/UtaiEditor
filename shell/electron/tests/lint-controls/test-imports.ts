// SPDX-License-Identifier: GPL-3.0-or-later
// The unit tests run in plain Node, so they use neither Electron nor our files that import it.
import { app } from "electron"; // @expect electron
import type { BrowserWindow } from "electron/main"; // @expect electron
// @ts-expect-error There is no such file beside this one.
import "../src/main/window.ts"; // @expect electron
// @ts-expect-error There is no such file beside this one.
import "../src/preload.ts"; // @expect electron

export type Window = BrowserWindow;
export const used = app;
export const later = () => import("electron"); // @expect electron
