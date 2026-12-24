// SPDX-License-Identifier: GPL-3.0-or-later

/**
 * The channel between preload.ts and src/main, used in both directions with the arguments (page id, text). Only a type,
 * because a value used by both scripts would get a file of its own, which a preload in the sandbox cannot load.
 */
export type Channel = "utai";
/** The channel on which main sends each clock record to every window, as an ArrayBuffer and nothing else. */
export type ClockChannel = "utai-clock";
