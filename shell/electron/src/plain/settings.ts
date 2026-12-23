// SPDX-License-Identifier: GPL-3.0-or-later
// How the shell reaches core and the guardian, from the variables that the guardian sets (docs/dev/shell.md).
import {
  MAX_MESSAGE_BYTES,
  PIPE_CORE_SUFFIX,
  PIPE_GUARDIAN_SUFFIX,
  PIPE_PREFIX,
  PROTOCOL_MAJOR,
  PROTOCOL_MINOR,
} from "../../../../ui/src/generated/protocol/constants.ts";
import type { Hello } from "../../../../ui/src/generated/protocol/types.ts";
import { windowRefusal } from "./pins.ts";
import type { Refusal } from "./pins.ts";

/** What this process is called in the hello, in the log and in protocol errors. */
export const SHELL = "shell";

export type CoreConfig =
  /**
   * No link: every request for core is answered at once, with the reason. The reason reaches the pages, so it is fixed
   * English text; the value that was refused goes to the log only.
   */
  | { readonly kind: "off"; readonly reason: string; readonly given: string | null }
  | { readonly kind: "pipe"; readonly run: string; readonly pipe: string; readonly hello: Hello };

/**
 * The part of the hello that this process knows by itself; its start time is the exact one that the pipe module reads, as
 * shell A sends it.
 */
export type Own = Pick<Hello, "pid" | "buildId" | "qpcFrequency" | "processStartTime">;

function hello(environment: NodeJS.ProcessEnv, own: Own): Hello {
  return {
    protocol: { major: PROTOCOL_MAJOR, minor: PROTOCOL_MINOR },
    role: SHELL,
    instance: environment.UTAI_INSTANCE ?? SHELL,
    capabilities: [],
    maxMessageBytes: MAX_MESSAGE_BYTES,
    ...own,
  };
}

const isRunId = (text: string) => /^[0-9a-f]{32}$/.test(text);

/**
 * The run whose guardian started this process, with the hello for it; null for a shell that was started by hand. A shell
 * that cannot find its guardian ends, because nobody would look after it.
 */
export function guardianConfig(
  environment: NodeJS.ProcessEnv,
  own: Own,
): { readonly run: string; readonly hello: Hello } | { readonly refusal: Refusal } | null {
  const { UTAI_RUN_ID: run = "", UTAI_PIPE_GUARDIAN: given } = environment;
  if (given === undefined) return null;
  if (!isRunId(run) || given !== `${PIPE_PREFIX}${run}-${PIPE_GUARDIAN_SUFFIX}`) {
    return { refusal: windowRefusal("UTAI_PIPE_GUARDIAN does not name the guardian pipe of UTAI_RUN_ID") };
  }
  return { run, hello: hello(environment, own) };
}

/** Reads the variables of the link to core. */
export function config(environment: NodeJS.ProcessEnv, own: Own): CoreConfig {
  const off = (reason: string, given: string | null): CoreConfig => ({ kind: "off", reason, given });
  const run = environment.UTAI_RUN_ID;
  if (run === undefined) return off("UTAI_RUN_ID is not set", null);
  if (!isRunId(run)) {
    return off("UTAI_RUN_ID is not valid: run id must be 32 lowercase hexadecimal digits", run);
  }
  const pipe = `${PIPE_PREFIX}${run}-${PIPE_CORE_SUFFIX}`;
  const given = environment.UTAI_PIPE_CORE;
  if (given !== undefined && given !== pipe) {
    return off("UTAI_PIPE_CORE does not name the core pipe of UTAI_RUN_ID", given);
  }
  return { kind: "pipe", run, pipe, hello: hello(environment, own) };
}
