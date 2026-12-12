// SPDX-License-Identifier: GPL-3.0-or-later
// Window entry. The tripwire must be the first import of every window entry and worker (UI lint rule 11).
import "./tripwire";
import "./generated/tokens.css";
import "./app.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { connectShell } from "./bridge/connectShell";

const container = document.getElementById("root");
if (container == null) {
  throw new Error("UI root element #root is missing from index.html");
}
// The clock mapping belongs to this page load; the playhead needs it before it is first drawn. A component that calls
// connectShell gets this same connection.
connectShell()
  ?.bridge.qpc.resync()
  .catch((error: unknown) => console.error(`clock mapping failed: ${String(error)}`));
createRoot(container).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
