// SPDX-License-Identifier: GPL-3.0-or-later
// What this page says of an error in the language of the user.
import { ShellError } from "../../src/bridge/rpcClient.ts";
import { errorCodes } from "../../src/generated/error-codes.ts";
import type { ErrorObject } from "../../src/generated/protocol/types.ts";
import type { Texts } from "./texts.ts";

/** The coded error of a request that failed. */
export function coded(error: unknown): ErrorObject {
  if (error instanceof ShellError) return error.error;
  throw error;
}

/** With an error of the connection nobody knows what core has done, or would have answered. */
export const ofConnection = ({ code }: ErrorObject) => code.startsWith("IPC_");

/** What happened and what to do about it. A code of a later version has no text here and is shown as it came. */
export function explain({ code, params, englishDetail }: ErrorObject, text: Texts, instead?: string): string[] {
  const id = instead ?? (errorCodes as Record<string, { fluentId: string } | undefined>)[code]?.fluentId;
  return id === undefined ? [`${code}: ${englishDetail}`] : [text(id, params), text(`${id}.action`, params)];
}
