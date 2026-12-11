// Rule 8 in UI code: notifications stay silent. The shell-only parts (beep, setAudioMuted, child_process) do not
// apply here; the same calls are positives in rule08-shell.ts.
declare const shell: { beep(): void };
declare function sendNotification(options: unknown): void;
declare const opts: NotificationOptions;
declare const key: string;

export function notify() {
  new Notification("Saved"); // @expect rule8
  new Notification("Saved", { body: "x", silent: true });
  sendNotification({ title: "x", sound: "default" }); // @expect rule8
  sendNotification({ title: "y" });
  new Notification("Saved", { silent: true, ...opts }); // @expect rule8
  new Notification("Saved", { silent: true, [key]: false }); // @expect rule8
  new Notification("Saved", { ...opts, silent: true });
  sendNotification({ ...opts, title: "x" }); // @expect rule8
  sendNotification({ [key]: "x" }); // @expect rule8
  shell.beep();
}
