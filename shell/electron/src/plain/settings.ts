// SPDX-License-Identifier: GPL-3.0-or-later
// How the shell reaches core, from the variables that the guardian sets (docs/dev/shell.md).
import {
  MAX_MESSAGE_BYTES,
  PIPE_CORE_SUFFIX,
  PIPE_PREFIX,
  PROTOCOL_MAJOR,
  PROTOCOL_MINOR,
} from "../../../../ui/src/generated/protocol/constants.ts";
import type { Hello } from "../../../../ui/src/generated/protocol/types.ts";

/** What this process is called in the hello, in the log and in protocol errors. */
export const SHELL = "shell";

export type CoreConfig =
  /**
   * No link: every request for core is answered at once, with the reason. The reason reaches the pages, so it is fixed
   * English text; the value that was refused goes to the log only.
   */
  | { readonly kind: "off"; readonly reason: string; readonly given: string | null }
  | { readonly kind: "pipe"; readonly run: string; readonly pipe: string; readonly hello: Hello };

/** Reads the variables of the link. `own` is the part of the hello that this process knows by itself. */
export function config(
  environment: NodeJS.ProcessEnv,
  own: Pick<Hello, "pid" | "buildId" | "qpcFrequency">,
): CoreConfig {
  const off = (reason: string, given: string | null): CoreConfig => ({ kind: "off", reason, given });
  const run = environment.UTAI_RUN_ID;
  if (run === undefined) return off("UTAI_RUN_ID is not set", null);
  if (!/^[0-9a-f]{32}$/.test(run)) {
    return off("UTAI_RUN_ID is not valid: run id must be 32 lowercase hexadecimal digits", run);
  }
  const pipe = `${PIPE_PREFIX}${run}-${PIPE_CORE_SUFFIX}`;
  const given = environment.UTAI_PIPE_CORE;
  if (given !== undefined && given !== pipe) {
    return off("UTAI_PIPE_CORE does not name the core pipe of UTAI_RUN_ID", given);
  }
  const hello: Hello = {
    protocol: { major: PROTOCOL_MAJOR, minor: PROTOCOL_MINOR },
    role: SHELL,
    instance: environment.UTAI_INSTANCE ?? SHELL,
    // Node does not give it exactly. "0" means unknown; core does not look at it.
    processStartTime: "0",
    capabilities: [],
    maxMessageBytes: MAX_MESSAGE_BYTES,
    ...own,
  };
  return { kind: "pipe", run, pipe, hello };
}
