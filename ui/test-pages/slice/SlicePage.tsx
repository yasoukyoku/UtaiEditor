// SPDX-License-Identifier: GPL-3.0-or-later
// Play, stop and export through the whole chain of processes. The automated tests find the controls and the readings by
// their ids, which UI Automation shows as automation ids. Not part of the product, so its text is not translated and says
// that it is English, whatever the language of the window; only the choice of the language is (LanguageSetting.tsx).
import { useEffect, useRef, useState, type ReactNode } from "react";
import type { ShellWindow } from "../../src/bridge/connectShell";
import { ShellError } from "../../src/bridge/rpcClient.ts";
import type { ErrorObject, Task, TransportChanged, TransportOp } from "../../src/generated/protocol/types.ts";
import { LanguageSetting } from "./LanguageSetting";

function Reading({ id, label, children }: { id: string; label: string; children: ReactNode }) {
  return (
    <div className="reading" lang="en">
      <span>{label}</span>
      <output id={id} aria-label={label}>
        {children}
      </output>
    </div>
  );
}

const coded = ({ code, englishDetail }: ErrorObject) => `${code}: ${englishDetail}`;
const describe = (error: unknown) => (error instanceof ShellError ? coded(error.error) : String(error));

export function SlicePage({ shell }: { shell: ShellWindow | null }) {
  const [transport, setTransport] = useState<TransportChanged | null>(null);
  const [task, setTask] = useState<Task | null>(null);
  const [sync, setSync] = useState("not measured");
  const [failure, setFailure] = useState("none");
  const [exportPath, setExportPath] = useState("");
  const [inFlight, setInFlight] = useState(0);
  const seq = useRef(0);
  const bridge = shell?.bridge;

  useEffect(() => {
    if (bridge === undefined) return;
    const stops = [
      bridge.onNotification("transport.stateChanged", setTransport),
      bridge.onNotification("task.updated", ({ task: next }) => {
        setTask(next);
        // An export that was accepted can still fail.
        if (next.error !== undefined) setFailure(coded(next.error));
      }),
    ];
    bridge.qpc.resync().then(
      ({ offsetQpc, rttUs }) => setSync(`offset ${offsetQpc}, round trip ${rttUs.toFixed(0)} us`),
      (error: unknown) => setSync(`failed: ${describe(error)}`),
    );
    return () => stops.forEach((stop) => stop());
  }, [bridge]);

  if (shell === null || bridge === undefined) return <main className="slice">This page runs in the shell only.</main>;

  // The number of requests of the controls below that have no answer yet: the drill waits for it before it ends a page
  // that holds a request. The language setting does not count, so that the drill sees its own request alone.
  const run = (request: Promise<unknown>) => {
    setFailure("none");
    setInFlight((count) => count + 1);
    request
      .catch((error: unknown) => setFailure(describe(error)))
      .finally(() => setInFlight((count) => count - 1));
  };
  const command = (op: TransportOp) => run(bridge.request("transport.command", { seq: ++seq.current, op }));
  const startExport = () =>
    run(
      bridge.request("export.start", {
        outputPath: exportPath,
        format: "wav",
        bitDepth: 32,
        sampleFormat: "float",
        includeMetronome: false,
      }),
    );

  return (
    <main className="slice">
      <LanguageSetting bridge={bridge} />
      <div className="actions" lang="en">
        <button id="play" onClick={() => command("play")}>
          Play
        </button>
        <button id="stop" onClick={() => command("stop")}>
          Stop
        </button>
        <button id="open-window" onClick={() => run(bridge.windows.open({ kind: "slice", params: { from: bridge.windowId } }))}>
          Open a window
        </button>
      </div>
      <div className="actions" lang="en">
        <label htmlFor="export-path">Export to</label>
        <input id="export-path" value={exportPath} onChange={(event) => setExportPath(event.target.value)} />
        <button id="export" onClick={startExport}>
          Export
        </button>
      </div>
      <Reading id="window" label="Window">
        {`${bridge.windowId} ${shell.kind} ${JSON.stringify(shell.params)}`}
      </Reading>
      <Reading id="sync" label="Clock mapping">
        {sync}
      </Reading>
      <Reading id="transport" label="Transport">
        {transport === null ? "unknown" : `${transport.state} at frame ${transport.frame}`}
      </Reading>
      <Reading id="task" label="Task">
        {task === null ? "none" : `${task.kind} ${task.state} ${task.progress.done}/${task.progress.total ?? "?"}`}
      </Reading>
      <Reading id="failure" label="Last failure">
        {failure}
      </Reading>
      <Reading id="in-flight" label="Requests without an answer">
        {inFlight}
      </Reading>
    </main>
  );
}
