// SPDX-License-Identifier: GPL-3.0-or-later
// Error objects (ADR-0013 item 14). The compiler checks the code and the names of its parameters against the table.
import type { ErrorCode, errorCodes } from "../../../../ui/src/generated/error-codes.ts";
import type { ErrorObject, JsonValue } from "../../../../ui/src/generated/protocol/types.ts";

export type ErrorParams<C extends ErrorCode> = Record<(typeof errorCodes)[C]["params"][number], JsonValue>;

export function errorObject<C extends ErrorCode>(code: C, params: ErrorParams<C>, englishDetail: string): ErrorObject {
  return { code, params, englishDetail };
}
