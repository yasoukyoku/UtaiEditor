// SPDX-License-Identifier: GPL-3.0-or-later
// Puts the window's ShellBridge together from the parts both shells share. What differs between the shells is the port
// and the way clock records arrive (ClockRecordReader.attach or accept); the shell adapter brings both.
import type { ClockReader, ShellBridge } from "../generated/protocol/bridge.ts";
import { IPC_FRAME_MALFORMED, READINESS_TIMEOUT_MS } from "../generated/protocol/constants.ts";
import type { NotificationMethod, ParamsOf } from "../generated/protocol/methods.ts";
import type { ErrorObject, WindowLost } from "../generated/protocol/types.ts";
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
  // The shell tells these in answer to the first message, and again only when they change. No part of the page listens yet.
  const last = new Map<NotificationMethod, unknown>();
  for (const name of ["shell.coreLink", "engine.status", "transport.stateChanged"] as const) {
    rpc.onNotification(name, (params) => last.set(name, params));
  }
  // Without core nobody knows how audio is. The status of audio says nothing of the transport: core tells where that stands.
  rpc.onNotification("shell.coreLink", ({ state }) => {
    if (state === "up") return;
    last.delete("engine.status");
    last.delete("transport.stateChanged");
  });
  // The shell tells each of these once, so they wait for the first part of the page that listens.
  let lost: WindowLost[] | null = [];
  rpc.onNotification("shell.windowLost", (params) => lost?.push(params));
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
    onNotification: <N extends NotificationMethod>(name: N, cb: (params: ParamsOf<N>) => void) => {
      const stop = rpc.onNotification(name, cb);
      if (last.has(name)) cb(last.get(name) as ParamsOf<N>);
      if (name === "shell.windowLost") {
        const waiting = lost ?? [];
        lost = null;
        for (const params of waiting) cb(params as ParamsOf<N>);
      }
      return stop;
    },
    clock,
    qpc,
    // The shell gives up a window that the engine does not finish. One that opens at last must not count as failed here.
    windows: { open: (params) => rpc.request("shell.openWindow", params, { timeoutMs: 2 * READINESS_TIMEOUT_MS }) },
    audition: {
      start: (params) => rpc.request("audition.start", params),
      stop: (params) => rpc.notify("audition.stop", params),
    },
  };
}
