import { Worker } from "node:worker_threads";

export const pool = new Worker(new URL("./missing-tool-worker.js", import.meta.url));
