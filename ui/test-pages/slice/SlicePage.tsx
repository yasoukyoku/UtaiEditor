// SPDX-License-Identifier: GPL-3.0-or-later
// Play, pause, stop and export through the whole chain of processes. The automated tests find the controls and the
// readings by their ids, which UI Automation shows as automation ids. Not part of the product, so its text is not
// translated and says that it is English, whatever the language of the window; only the choice of the language
// (LanguageSetting.tsx) and the notices about the settings, the document (DocumentPanel.tsx) and the playback are.
import { useEffect, useMemo, useState } from "react";
import type { ShellWindow } from "../../src/bridge/connectShell";
import { ShellError } from "../../src/bridge/rpcClient.ts";
import type { ShellBridge } from "../../src/generated/protocol/bridge.ts";
import type { EngineStatus, ErrorObject, TransportOp } from "../../src/generated/protocol/types.ts";
import { canStartAgain, commandTransport, describeState, followCore, UNKNOWN } from "./core.ts";
import type { Heard } from "./core.ts";
import { DocumentPanel } from "./DocumentPanel";
import { LanguageSetting } from "./LanguageSetting";
import { Reading } from "./Reading";
import type { Texts } from "./texts.ts";

const coded = ({ code, englishDetail }: ErrorObject) => `${code}: ${englishDetail}`;
const describe = (error: unknown) => (error instanceof ShellError ? coded(error.error) : String(error));
const states = (heard: readonly Heard[]) => heard.map(({ status, at }) => `${at} ${status.state}`).join(", ");

interface StartAgainProps {
  audio: EngineStatus | undefined;
  bridge: Pick<ShellBridge, "request">;
  run(request: Promise<unknown>): void;
}

/** The button that the texts for the user name, for as long as it can help. */
export function StartAgain({ audio, bridge, run }: StartAgainProps) {
  if (!canStartAgain(audio)) return null;
  return (
    <button id="start-again" onClick={() => run(bridge.request("engine.startAgain", {}))}>
      Start the sound again
    </button>
  );
}

/** Says that the last Play was not taken. */
export function PlaybackNotice({ refused, text }: { refused: boolean; text: Texts }) {
  return (
    // Always there, like the notices of the settings.
    <div id="playback-notice" className="notice" role="status">
      {refused && ["playback-refused", "playback-refused.action"].map((id) => <p key={id}>{text(id)}</p>)}
    </div>
  );
}

export function SlicePage({ shell }: { shell: ShellWindow | null }) {
  const [{ link, engine, heard, transport, stops, task }, setCore] = useState(UNKNOWN);
  /** What was drawn of `heard`, with the time of its first frame. */
  const [drawn, setDrawn] = useState<readonly Heard[]>([]);
  const [sync, setSync] = useState("not measured");
  const [failure, setFailure] = useState("none");
  const [lost, setLost] = useState<readonly string[]>([]);
  const [exportPath, setExportPath] = useState("");
  const [inFlight, setInFlight] = useState(0);
  const [refused, setRefused] = useState(false);
  const bridge = shell?.bridge;
  const send = useMemo(() => (bridge === undefined ? null : commandTransport(bridge, setRefused)), [bridge]);

  useEffect(() => {
    if (bridge === undefined) return;
    // An export that was accepted can still fail.
    const followed = followCore(bridge, setCore, (error) => setFailure(coded(error)));
    const stopLost = bridge.onNotification("shell.windowLost", ({ windowId, error }) =>
      setLost((all) => [...all, `${windowId}: ${coded(error)}`]),
    );
    bridge.qpc.resync().then(
      ({ offsetQpc, rttUs }) => setSync(`offset ${offsetQpc}, round trip ${rttUs.toFixed(0)} us`),
      (error: unknown) => setSync(`failed: ${describe(error)}`),
    );
    return () => {
      followed.stop();
      stopLost();
    };
  }, [bridge]);

  useEffect(() => {
    if (engine === null) return;
    const { status } = engine;
    // The page has the state by now, and the next frame shows it.
    const frame = requestAnimationFrame(() => setDrawn((before) => [...before, { status, at: new Date().toISOString() }]));
    return () => cancelAnimationFrame(frame);
  }, [engine]);

  if (shell === null || bridge === undefined || send === null)
    return <main className="slice">This page runs in the shell only.</main>;

  // The number of requests of the controls below that have no answer yet: the drill waits for it before it ends a page
  // that holds a request. The language setting, the document and the tasks do not count, so that the drill sees its own
  // request alone.
  const run = (request: Promise<unknown>) => {
    setFailure("none");
    setInFlight((count) => count + 1);
    request
      .catch((error: unknown) => setFailure(describe(error)))
      .finally(() => setInFlight((count) => count - 1));
  };
  const command = (op: TransportOp) => run(send(op, stops));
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
      <LanguageSetting bridge={bridge}>
        {(text) => (
          <>
            <DocumentPanel bridge={bridge} text={text} />
            <PlaybackNotice refused={refused} text={text} />
          </>
        )}
      </LanguageSetting>
      <div className="actions" lang="en">
        <button id="play" onClick={() => command("play")}>
          Play
        </button>
        <button id="pause" onClick={() => command("pause")}>
          Pause
        </button>
        <button id="stop" onClick={() => command("stop")}>
          Stop
        </button>
        <StartAgain audio={engine?.status} bridge={bridge} run={run} />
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
      <Reading id="core" label="Link to core">
        {describeState(link)}
      </Reading>
      <Reading id="engine" label="Audio">
        {describeState(engine?.status)}
      </Reading>
      <Reading id="engine-heard" label="Heard of audio">
        {states(heard)}
      </Reading>
      <Reading id="engine-drawn" label="Drawn of audio">
        {states(drawn)}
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
      <Reading id="lost-windows" label="Lost windows">
        {lost.length === 0 ? "none" : lost.join("; ")}
      </Reading>
      <Reading id="in-flight" label="Requests without an answer">
        {inFlight}
      </Reading>
    </main>
  );
}
