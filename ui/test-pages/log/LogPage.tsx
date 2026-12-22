// SPDX-License-Identifier: GPL-3.0-or-later
// The log files of the installation, read through core (src/bridge/logFollower.ts). The automated tests find the controls
// and the readings by their ids, which UI Automation shows as automation ids; a chain's button has the id
// chain-<run>-<instance>-<kind>. Not part of the product, so its text is English and not translated.
import { useEffect, useLayoutEffect, useRef, useState, type FocusEvent, type KeyboardEvent, type ReactNode } from "react";
import type { ShellWindow } from "../../src/bridge/connectShell";
import { EMPTY, LogFollower, runsOf } from "../../src/bridge/logFollower.ts";
import type { LogLine, LogView } from "../../src/bridge/logFollower.ts";
import type { ErrorObject, LogSource } from "../../src/generated/protocol/types.ts";

/** A reading. An output is a polite live region; one that changes with every answer is kept quiet. */
function Reading({ id, label, live = true, children }: { id: string; label: string; live?: boolean; children: ReactNode }) {
  return (
    <div className="reading">
      <span>{label}</span>
      <output id={id} aria-label={label} aria-live={live ? undefined : "off"}>
        {children}
      </output>
    </div>
  );
}

const describe = (error: ErrorObject | null) =>
  error === null ? "none" : `${error.code} ${JSON.stringify(error.params)}: ${error.englishDetail}`;
const chainId = ({ run, instance, kind }: LogSource) => `chain-${run}-${instance}-${kind}`;
/** The item above the first line of a file on the page, which names the file. */
const headerId = (line: LogLine) => `file-${line.key}`;

/**
 * Where a key moves the focus in a list of `count` items from `at`: the arrow keys to the item before or after, Home and
 * End to the first and the last; undefined for another key. `across` lets the left and right arrows move as well.
 */
function moved(key: string, at: number, count: number, across: boolean): number | undefined {
  const before = key === "ArrowUp" || (across && key === "ArrowLeft");
  const after = key === "ArrowDown" || (across && key === "ArrowRight");
  const to = before ? at - 1 : after ? at + 1 : key === "Home" ? 0 : key === "End" ? count - 1 : undefined;
  return to === undefined || count === 0 ? undefined : Math.max(0, Math.min(count - 1, to));
}

/** A line of events in its columns; a line of text, or one that is not an event, as it stands. */
function Line({
  line,
  header,
  selected,
  stop,
  select,
  focused,
  move,
}: {
  line: LogLine;
  /** Whether the item above the line names its file. */
  header: boolean;
  selected: boolean;
  /** Whether the line is the one tab stop of the list. */
  stop: boolean;
  select(): void;
  focused(): void;
  move(event: KeyboardEvent<HTMLButtonElement>): void;
}) {
  const { columns } = line;
  return (
    <li>
      <button
        className={columns === null ? "raw" : "event"}
        data-key={line.key}
        tabIndex={stop ? 0 : -1}
        aria-label={line.name}
        aria-describedby={header ? headerId(line) : undefined}
        aria-current={selected ? "true" : undefined}
        onClick={select}
        onFocus={focused}
        onKeyDown={move}
      >
        {columns === null ? (
          line.text
        ) : (
          <>
            <span>{columns.time}</span>
            <span className={`level-${columns.level}`}>{columns.level}</span>
            <span>{columns.role}</span>
            <span>{columns.event}</span>
            <span>{columns.message}</span>
          </>
        )}
      </button>
    </li>
  );
}

export function LogPage({ shell }: { shell: ShellWindow | null }) {
  const [view, setView] = useState<LogView>(EMPTY);
  const [follower, setFollower] = useState<LogFollower | null>(null);
  const [selected, setSelected] = useState<number | null>(null);
  /** The line that is the one tab stop of the list. */
  const [focusKey, setFocusKey] = useState<number | null>(null);
  /** The chain whose button is the one tab stop of the chains. */
  const [chainKey, setChainKey] = useState<string | null>(null);
  const chainButtons = useRef<HTMLDivElement>(null);
  const lines = useRef<HTMLOListElement>(null);
  /** Whether a line had the focus before the last change of the view, which may have taken that line away. */
  const listHadFocus = useRef(false);
  const bridge = shell?.bridge;

  useEffect(() => {
    if (bridge === undefined) return;
    const next = new LogFollower(bridge, (changed) => {
      listHadFocus.current = lines.current?.contains(document.activeElement) ?? false;
      setView(changed);
    });
    const visibility = () => next.visible(document.visibilityState === "visible");
    document.addEventListener("visibilitychange", visibility);
    visibility();
    next.list();
    setFollower(next);
    return () => {
      document.removeEventListener("visibilitychange", visibility);
      next.stop();
    };
  }, [bridge]);

  // A line that had the focus and went, as when Earlier pushes out the newest lines, leaves it on the line that is now
  // the tab stop; a page that follows waits rather than push it out. A page that follows shows its newest lines, unless
  // the focus is on a line, which that would move out of view.
  useLayoutEffect(() => {
    const list = lines.current;
    if (list === null) return;
    if (listHadFocus.current && !list.contains(document.activeElement)) {
      list.querySelector<HTMLButtonElement>('button[tabindex="0"]')?.focus();
    }
    if (view.following && !list.contains(document.activeElement)) list.scrollTop = list.scrollHeight;
  }, [view.lines, view.following]);

  if (shell === null) return <main className="log">This page runs in the shell only.</main>;
  if (follower === null) return <main className="log" />;

  const raw = view.lines.find((line) => line.key === selected)?.text ?? "none";
  // The line that had the focus last, else the newest line of a page that follows, else the oldest one.
  const stop = view.lines.some((line) => line.key === focusKey)
    ? focusKey
    : ((view.following ? view.lines.at(-1) : view.lines[0])?.key ?? null);
  /** The arrow keys, Home and End move the focus through the lines; Tab leaves the list. */
  const move = (event: KeyboardEvent<HTMLButtonElement>, from: number) => {
    const at = view.lines.findIndex((line) => line.key === from);
    const to = moved(event.key, at, view.lines.length, false);
    const line = to === undefined ? undefined : view.lines[to];
    if (line === undefined) return;
    event.preventDefault();
    lines.current?.querySelector<HTMLButtonElement>(`button[data-key="${line.key}"]`)?.focus();
  };
  /** The focus left the lines, not for another line. */
  const left = (event: FocusEvent<HTMLOListElement>) => {
    if (!(event.relatedTarget instanceof Node && event.currentTarget.contains(event.relatedTarget))) follower.focus(null);
  };
  const runs = view.sources === null ? [] : runsOf(view.sources);
  const chains = runs.flatMap((each) => each.chains.map(chainId));
  // The chain whose button had the focus last, else the open one, else the first; the arrow keys, Home and End move the
  // focus through all of them, and Tab leaves them.
  const openChain = view.chain === null ? null : chainId(view.chain);
  const chainStop = [chainKey, openChain].find((id) => id !== null && chains.includes(id)) ?? chains[0];
  const moveChain = (event: KeyboardEvent<HTMLButtonElement>, from: string) => {
    const to = moved(event.key, chains.indexOf(from), chains.length, true);
    const id = to === undefined ? undefined : chains[to];
    if (id === undefined) return;
    event.preventDefault();
    chainButtons.current?.querySelector<HTMLButtonElement>(`button[id="${id}"]`)?.focus();
  };
  return (
    <main className="log">
      <div className="actions">
        <button id="list" onClick={() => follower.list()}>
          List the files
        </button>
        {/* aria-disabled, not disabled: a disabled button would lose the focus when the walk reaches the start. */}
        <button
          id="earlier"
          aria-disabled={view.earlier ? undefined : true}
          onClick={() => {
            if (view.earlier) follower.earlier();
          }}
        >
          Earlier
        </button>
        <button id="follow" aria-pressed={view.following} onClick={() => follower.follow(!view.following)}>
          Follow
        </button>
      </div>
      <Reading id="folder" label="Folder">
        {view.sources?.folder ?? "not listed"}
      </Reading>
      <Reading id="omitted" label="Chains left out">
        {view.sources?.omitted ?? 0}
      </Reading>
      <p className="hint">The arrow keys, Home and End move through the chains and through the lines; Tab leaves them.</p>
      <div ref={chainButtons} role="toolbar" aria-label="Chains">
        {runs.map(({ run, current, chains: listed }) => (
          <section key={run} className="run">
            <h2>{current ? `Run ${run}, this run` : `Run ${run}`}</h2>
            <div className="actions">
              {listed.map((chain) => (
                <button
                  key={chainId(chain)}
                  id={chainId(chain)}
                  tabIndex={chainId(chain) === chainStop ? 0 : -1}
                  aria-pressed={chainId(chain) === openChain}
                  onClick={() => {
                    setSelected(null);
                    follower.open(chain);
                  }}
                  onFocus={() => setChainKey(chainId(chain))}
                  onKeyDown={(event) => moveChain(event, chainId(chain))}
                >
                  {`${chain.instance} ${chain.kind}: ${chain.files} files, ${chain.bytes} bytes as listed`}
                </button>
              ))}
            </div>
          </section>
        ))}
      </div>
      <Reading id="chain" label="Open">
        {view.chain === null ? "none" : `${view.chain.source} (${view.chain.kind})`}
      </Reading>
      <Reading id="line-count" label="Lines" live={false}>
        {`${view.lines.length}; ${view.dropped} left the page`}
      </Reading>
      <Reading id="unfinished" label="Bytes without a line end" live={false}>
        {view.unfinishedBytes}
      </Reading>
      <Reading id="failure" label="Last failure">
        {describe(view.failure)}
      </Reading>
      <Reading id="steps" label="Steps not done" live={false}>
        {view.steps}
      </Reading>
      <Reading id="paused" label="Following waits for the focus to leave the lines">
        {view.paused ? "yes" : "no"}
      </Reading>
      <ol id="lines" className="lines" ref={lines} aria-label="Lines" onBlur={left}>
        {view.lines.flatMap((line, n) => {
          const header = line.file !== view.lines[n - 1]?.file || line.gap;
          return [
            ...(header
              ? [
                  <li key={headerId(line)} id={headerId(line)} className="file">
                    {line.gap ? `${line.file}, after lines that are gone` : line.file}
                  </li>,
                ]
              : []),
            <Line
              key={line.key}
              line={line}
              header={header}
              selected={line.key === selected}
              stop={line.key === stop}
              select={() => setSelected(line.key)}
              focused={() => {
                setFocusKey(line.key);
                follower.focus(line.key);
              }}
              move={(event) => move(event, line.key)}
            />,
          ];
        })}
      </ol>
      <Reading id="raw-line" label="Chosen line">
        {raw}
      </Reading>
    </main>
  );
}
