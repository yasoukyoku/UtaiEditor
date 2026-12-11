// Rule 8: a silent shell that starts no process. Linted under a shell path.
import { spawn } from "node:child_process"; // @expect rule8

declare const shell: { beep(): void };
declare const webContents: { setAudioMuted(muted: boolean): void };
declare const flag: boolean;
declare class Notification {
  constructor(options?: object);
}
declare function sendNotification(options: unknown): void;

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
  await import("child_process"); // @expect rule8
  return spawn;
}
