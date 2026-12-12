// SPDX-License-Identifier: GPL-3.0-or-later
// Puts the window's ShellBridge together from the parts both shells share. What differs between the shells is the port
// and the way clock records arrive (ClockRecordReader.attach or accept); the shell adapter brings both.
import type { ClockReader, ShellBridge } from "../generated/protocol/bridge.ts";
import type { ErrorObject } from "../generated/protocol/types.ts";
import { QpcOffsetMapper } from "./qpcMapper.ts";
import { RpcClient } from "./rpcClient.ts";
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
  return {
    windowId,
    request: (method, params, options) => rpc.request(method, params, options),
    onNotification: (name, cb) => rpc.onNotification(name, cb),
    clock,
    qpc: new QpcOffsetMapper(() => rpc.request("shell.qpcSync", {})),
    windows: { open: (params) => rpc.request("shell.openWindow", params) },
    audition: {
      start: (params) => rpc.request("audition.start", params),
      stop: (params) => rpc.notify("audition.stop", params),
    },
  };
}
