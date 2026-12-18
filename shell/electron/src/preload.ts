// SPDX-License-Identifier: GPL-3.0-or-later
// The way between a page and the main process. It runs in the page's process, in a world of its own, and gives the page
// one object that moves texts (src/plain/pageShell.ts); what they mean is decided in main (src/plain/hop.ts) and in the
// page (ui/src/bridge).
import { contextBridge, ipcRenderer } from "electron";
import { pageShell } from "./plain/pageShell.ts";

// The script runs once for each load, so the page gets a new id each time.
contextBridge.exposeInMainWorld("utaiShell", pageShell(ipcRenderer, crypto.randomUUID()));
