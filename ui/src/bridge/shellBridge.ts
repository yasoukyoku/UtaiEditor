// SPDX-License-Identifier: GPL-3.0-or-later
// Puts the window's ShellBridge together from the parts both shells share. What differs between the shells is the port
// and the way clock records arrive (ClockRecordReader.attach or accept); the shell adapter brings both.
import type { ClockReader, ShellBridge } from "../generated/protocol/bridge.ts";
import { IPC_FRAME_MALFORMED } from "../generated/protocol/constants.ts";
import type { ErrorObject } from "../generated/protocol/types.ts";
import { QpcOffsetMapper } from "./qpcMapper.ts";
import { RpcClient, ShellError } from "./rpcClient.ts";
import type { ShellPort } from "./rpcClient.ts";

export interface ShellBridgeParts {
  readonly windowId: string;
  readonly port: ShellPort;
  readonly clock: ClockReader;
  /** Told about every message that is dropped; the window logs it. */
  readonly report: (error: ErrorObject) => void;
}

export function createShellBridge({ windowId, port, clock, report }: ShellBridgeParts): ShellBridge {
  const rpc = new RpcClient(port, { report });
  const qpc = new QpcOffsetMapper(() => rpc.request("shell.qpcSync", {}));
  // The mapping is due at startup anyway, and its first message makes this page the current one of its window, so that
  // core's notifications reach it from then on: the shell passes them only to a page that has spoken.
  qpc.resync().catch((error: unknown) => {
    const cause = error instanceof Error ? error.cause : undefined;
    report(
      cause instanceof ShellError
        ? cause.error
        : { code: IPC_FRAME_MALFORMED, params: { component: "shell" }, englishDetail: String(cause ?? error) },
    );
  });
  return {
    windowId,
    request: (method, params, options) => rpc.request(method, params, options),
    onNotification: (name, cb) => rpc.onNotification(name, cb),
    clock,
    qpc,
    windows: { open: (params) => rpc.request("shell.openWindow", params) },
    audition: {
      start: (params) => rpc.request("audition.start", params),
      stop: (params) => rpc.notify("audition.stop", params),
    },
  };
}
