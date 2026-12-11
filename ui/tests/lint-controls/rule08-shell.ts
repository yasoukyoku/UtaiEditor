// Rule 8: a silent shell that starts no process. Linted under a shell path.
import { spawn } from "node:child_process"; // @expect rule8
import { Notification as ElectronNotification } from "electron";
import { sendNotification as notify } from "@tauri-apps/plugin-notification";
import * as tauriNotification from "@tauri-apps/plugin-notification";

declare const shell: { beep(): void };
declare const webContents: { setAudioMuted(muted: boolean): void };
declare const flag: boolean;
declare class Notification {
  constructor(options?: object);
}
declare function sendNotification(options: unknown): void;
declare const require: (name: string) => unknown;
declare const electronModule: { Notification: typeof ElectronNotification };

export async function run(options: object) {
  shell.beep(); // @expect rule8
  webContents.setAudioMuted(false); // @expect rule8
  webContents.setAudioMuted(flag); // @expect rule8
  webContents.setAudioMuted(true);
  new Notification({ title: "x" }); // @expect rule8
  new Notification({ title: "x", silent: true });
  sendNotification({ title: "x", sound: "default" }); // @expect rule8
  sendNotification(options); // @expect rule8
  sendNotification({ title: "y" });
  sendNotification("plain");
  sendNotification({ ...options, title: "x" }); // @expect rule8
  await import("child_process"); // @expect rule8
  await import(`node:child_process`); // @expect rule8
  require(`child_process`); // @expect rule8
  new ElectronNotification({ title: "x" }); // @expect rule8
  new ElectronNotification({ title: "x", silent: true });
  const { Notification: FromModule } = electronModule;
  new FromModule({ title: "x" }); // @expect rule8
  notify({ title: "x", sound: "default" }); // @expect rule8
  tauriNotification.sendNotification({ title: "x", sound: "default" }); // @expect rule8
  notify("plain");
  notify(`Saved ${flag}`);
  return spawn;
}
