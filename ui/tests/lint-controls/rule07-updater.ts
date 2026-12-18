// Rule 7: no self-updater.
import { autoUpdater } from "electron-updater"; // @expect rule7

declare const electron: { autoUpdater: { checkForUpdates(): void } };

export function check() {
  autoUpdater.checkForUpdates(); // @expect rule7
  const { autoUpdater: updater } = electron; // @expect rule7
  electron.autoUpdater.checkForUpdates(); // @expect rule7
  electron["autoUpdater"].checkForUpdates(); // @expect rule7
  electron[`autoUpdater`].checkForUpdates(); // @expect rule7
  return updater;
}
