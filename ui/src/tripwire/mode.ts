// SPDX-License-Identifier: GPL-3.0-or-later
// Whether the tripwire throws (development and test builds) or only reports (release builds), from Vite's
// import.meta.env. Only a build that is both a production build (DEV false, from NODE_ENV) and in production mode
// is a release build; every other mode, `vite build --mode development` included, throws.
export interface BuildEnv {
  readonly DEV: boolean;
  readonly MODE: string;
}

export function strictFor(env: BuildEnv): boolean {
  return env.DEV || env.MODE !== "production";
}
