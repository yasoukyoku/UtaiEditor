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

const Alias = Notification;
export function more() {
  new Notification("Saved", { get silent() { return true; } }); // @expect rule8
  new window.Notification("Saved"); // @expect rule8
  new Notification("Saved", { silent: true, ["silent"]: false }); // @expect rule8
  new Notification(`Saved ${key}`, { silent: true });
  sendNotification(`Saved ${key}`);
  new Alias("Saved"); // @expect rule8
}
// Negative: a class or function of the file with the same name is not the API.
export function localClass() {
  class Notification {
    title = "local";
  }
  return new Notification();
}
export function localSend() {
  function sendNotification(options: { sound: string }) {
    return options;
  }
  return sendNotification({ sound: "local" });
}
