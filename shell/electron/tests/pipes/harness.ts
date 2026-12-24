// SPDX-License-Identifier: GPL-3.0-or-later
// What the tests with real pipes share: the programs and the pipe module of a cargo build, processes that end with their
// test, and the link to core, which opens the pipe through the module, wired to the relay as src/main/messages.ts wires
// them, with everything that the two tell. Times are real here.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { once } from "node:events";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import type { TestContext } from "node:test";
import { setTimeout as sleep } from "node:timers/promises";
import type { SessionStatsResult } from "../../../../ui/src/generated/protocol/types.ts";
import { QpcClock } from "../../src/plain/clock.ts";
import { CoreRelay } from "../../src/plain/coreRelay.ts";
import type { Action } from "../../src/plain/coreRelay.ts";
import type { Reply } from "../../src/plain/endpoint.ts";
import type { Id } from "../../src/plain/envelope.ts";
import { Link } from "../../src/plain/link.ts";
import type { LinkEvent } from "../../src/plain/link.ts";
import { pipeOpen } from "../../src/plain/pipeOpen.ts";
import { config } from "../../src/plain/settings.ts";
import { pipeModule } from "./native.ts";

export { sleep };

/** The variable that names the folder of the programs; tools/ci/run_shell_electron.py sets it from --programs. */
export const PROGRAMS = "UTAI_TEST_PROGRAMS";
/** The pipe module as cargo names it. */
export const MODULE = "utai_pipe_node.dll";
/** How long anything is waited for: far longer than it takes. */
const LIMIT_MS = 20_000;
/** The window and the page that the requests come from. */
const VIEW = "main";
const PAGE = "page-1";

/**
 * The path of a program of the cargo build. A run without the folder fails here, at the start of each test, and does not
 * skip: the runner counts a skipped test as a failure.
 */
export function program(name: string): string {
  const folder = process.env[PROGRAMS];
  if (folder === undefined || folder === "") {
    assert.fail(
      `${PROGRAMS} is not set; it names the folder of a cargo build with stand-in-core.exe, UtaiEditor.exe, ` +
        `utai-core.exe and the pipe module ${MODULE} (tools/ci/run_shell_electron.py --programs FOLDER sets it)`,
    );
  }
  const file = path.join(folder, name);
  assert.ok(fs.statSync(file, { throwIfNoEntry: false })?.isFile(), `${name} is not in the folder that ${PROGRAMS} names`);
  return file;
}

/** A run id of its own for each test, so that no two of them share a pipe. */
export const newRun = (): string => randomBytes(16).toString("hex");

/** The steps that a test leaves for its end, done whether it passes or fails, the last one first. */
export function atEnd(t: TestContext): (step: () => unknown) => void {
  const steps: (() => unknown)[] = [];
  t.after(async () => {
    const errors: unknown[] = [];
    for (const step of steps.reverse()) {
      try {
        await step();
      } catch (error) {
        errors.push(error);
      }
    }
    if (errors.length > 0) throw errors[0];
  });
  return (step) => steps.push(step);
}

/** Waits until the condition holds, and fails with what `state` tells if it does not within LIMIT_MS. */
export async function until(condition: () => boolean, state: () => unknown): Promise<void> {
  const deadline = performance.now() + LIMIT_MS;
  while (!condition()) {
    if (performance.now() > deadline) assert.fail(`not within ${LIMIT_MS} ms; ${JSON.stringify(state())}`);
    await sleep(10);
  }
}

export interface Running {
  readonly pid: number;
  /** The lines on its stderr so far. */
  readonly lines: string[];
  /** The fields of the lines with this event, for a program that writes one JSON object per line, as stand-in-core does. */
  logged(event: string): unknown[];
  /** Ends it before the test does. */
  stop(): Promise<void>;
}

/**
 * Starts a program that ends with the test, also when the test fails: `end` gets the step that ends it. Its environment is
 * that of this process without the variables of a run, as the tests of core start it; its stdout is not read.
 */
export async function start(end: ReturnType<typeof atEnd>, file: string, args: readonly string[]): Promise<Running> {
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^UTAI_/i.test(name)));
  const child = spawn(file, args, { env, stdio: ["ignore", "ignore", "pipe"], windowsHide: true });
  const ended = new Promise<void>((resolve) => {
    child.once("exit", () => resolve());
    child.once("error", () => resolve());
  });
  const stop = async () => {
    if (child.exitCode === null && child.signalCode === null) child.kill();
    await ended;
  };
  end(stop);
  const lines: string[] = [];
  let rest = "";
  child.stderr.setEncoding("utf8").on("data", (chunk: string) => {
    const parts = (rest + chunk).split(/\r?\n/);
    rest = parts.pop() ?? "";
    lines.push(...parts);
  });
  await once(child, "spawn");
  const pid = child.pid ?? assert.fail(`${path.basename(file)} has no pid`);
  const logged = (event: string) =>
    lines.flatMap((text) => {
      const line = parsed(text);
      return line?.evt === event ? [line.f] : [];
    });
  return { pid, lines, logged, stop };
}

/** A line of a JSON log. */
interface LogLine {
  readonly evt?: string;
  readonly f?: unknown;
}

/** The run of a guardian that supervises one child. */
export interface Supervised {
  readonly run: string;
  /** The lines that this instance, or the guardian itself, has written to its log so far, in their order. */
  logged(instance: string): LogLine[];
}

/**
 * Starts the real guardian with a plan of this child alone (docs/dev/guardian.md), in an app root of its own. Both end
 * with the test.
 */
export async function underGuardian(end: ReturnType<typeof atEnd>, child: object): Promise<Supervised> {
  const guardian = program("UtaiEditor.exe");
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "utai-pipes-"));
  // Last, once every process has ended; Windows may hold the files a little longer.
  end(() => fs.rmSync(root, { recursive: true, force: true, maxRetries: 50, retryDelay: 100 }));
  const run = newRun();
  const logged = (instance: string) => logLines(path.join(root, "logs"), `${instance}.${run.slice(0, 8)}.`);
  const plan = path.join(root, "plan.json");
  fs.writeFileSync(plan, JSON.stringify({ children: [child] }));
  // The child is in the guardian's job, which ends it with the guardian; the test checks that it is gone.
  end(async () => {
    const pids = logged("guardian").flatMap(({ evt, f }) => {
      const { pid } = (f ?? {}) as { pid?: number };
      return evt === "proc.started" && pid !== undefined ? [pid] : [];
    });
    const deadline = performance.now() + 10_000;
    while (pids.some(alive) && performance.now() < deadline) await sleep(10);
    const left = pids.filter(alive);
    for (const pid of left) process.kill(pid);
    assert.deepEqual(left, [], "the child outlived the guardian");
  });
  await start(end, guardian, ["--plan", plan, "--app-root", root, "--run-id", run]);
  return { run, logged };
}

/** The lines of the JSON logs in this folder whose names start so, in the order of their files. */
function logLines(folder: string, prefix: string): LogLine[] {
  const names = fs.existsSync(folder) ? fs.readdirSync(folder) : [];
  const number = (name: string) => Number(name.split(".").at(-2));
  return names
    .filter((name) => name.startsWith(prefix) && name.endsWith(".jsonl"))
    .sort((a, b) => number(a) - number(b))
    .flatMap((name) => fs.readFileSync(path.join(folder, name), "utf8").split("\n"))
    .flatMap((text) => parsed(text) ?? []);
}

/** The fields of link.stats that the link reports, with the number of the connection. */
export type Report = {
  readonly stats: SessionStatsResult;
  readonly generation: number;
  readonly peer: string;
  readonly peerPid: number;
  readonly unsentFrames: number;
} & Record<string, unknown>;

export interface Shell {
  readonly link: Link;
  /**
   * What the link and the relay told, in a few words and in their order: the events of the link but ticks and core's
   * messages (`up 1`, `down 1 peerClosed`, `unreachable CODE true`, `failed MESSAGE`), each report (`link.stats 1`),
   * the lines that the relay logs (`core.lost`), what it gives a page (`answer error 7`) and the notifications for
   * every window.
   */
  readonly heard: string[];
  readonly events: LinkEvent[];
  readonly reports: Report[];
  /** What the page got, by the id that the page gave its request. */
  readonly answers: Map<Id | null, Reply>;
  /** A request of a page for core. */
  ask(id: number, method: string, params: unknown): void;
}

/**
 * The shell's link to the core pipe of this run, started; it stops with the test. It opens the pipe through the pipe
 * module and gives the hello the module's start time, as main does.
 */
export function linkTo(end: ReturnType<typeof atEnd>, run: string): Shell {
  const pipe = pipeModule(program(MODULE));
  const clock = new QpcClock(() => process.hrtime.bigint());
  const own = { pid: process.pid, buildId: "pipe-test", qpcFrequency: clock.frequency };
  const core = config({ UTAI_RUN_ID: run }, { ...own, processStartTime: pipe.processStartTime() });
  if (core.kind !== "pipe") assert.fail(core.reason);
  const makeSocket = (fd: number) => new net.Socket({ fd, readable: true, writable: true });
  const relay = new CoreRelay(null);
  const heard: string[] = [];
  const events: LinkEvent[] = [];
  const reports: Report[] = [];
  const answers = new Map<Id | null, Reply>();
  const act = (actions: Action[]) => {
    for (const action of actions) {
      if (action.kind === "log") {
        heard.push(action.event);
      } else if (action.kind === "fanOut") {
        heard.push(`notification ${action.message.method}`);
      } else {
        const { message } = action;
        const id = "id" in message ? message.id : null;
        answers.set(id, message);
        heard.push(`answer ${message.kind} ${id}`);
      }
    }
  };
  const link = new Link(
    () => pipeOpen(pipe.connect(core.run, "core"), makeSocket),
    core.hello,
    core.run,
    clock,
    (event) => {
      events.push(event);
      if (event.kind !== "tick" && event.kind !== "core") heard.push(words(event));
      act(relay.onLink(performance.now(), event));
    },
    (stats) => {
      const report = stats as Report;
      reports.push(report);
      heard.push(`link.stats ${report.generation}`);
    },
  );
  // As the shell ends: the relay first, then the link.
  end(() => {
    relay.stop();
    link.stop();
  });
  link.start();
  const ask = (id: number, method: string, params: unknown) =>
    act(relay.onPage(performance.now(), VIEW, PAGE, { kind: "request", id, method, params }));
  return { link, heard, events, reports, answers, ask };
}

function words(event: Exclude<LinkEvent, { kind: "tick" | "core" }>): string {
  switch (event.kind) {
    case "up":
      return `up ${event.generation}`;
    case "down":
      return `down ${event.generation} ${event.reason}`;
    case "unreachable":
      return `unreachable ${event.error.code} ${event.permanent}`;
    case "waited":
      return `waited ${event.generation} ${event.ticket}`;
    case "failed":
      return `failed ${event.message}`;
  }
}

/** The messages in and out of each method, as [in, out]. */
export function counts({ byMethod }: SessionStatsResult): Record<string, [number, number]> {
  return Object.fromEntries(Object.entries(byMethod).map(([method, row]) => [method, [row.msgsIn, row.msgsOut]]));
}

/** A line of a JSON log, or undefined for one that is not JSON, such as the start of a panic. */
function parsed(text: string): LogLine | undefined {
  try {
    return JSON.parse(text) as LogLine;
  } catch {
    return undefined;
  }
}

/** Whether the process with this id still runs. */
function alive(pid: number): boolean {
  try {
    process.kill(pid, 0);
    return true;
  } catch (error) {
    return (error as NodeJS.ErrnoException).code === "EPERM";
  }
}
