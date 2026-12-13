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
// Connects at once: the bridge then measures the clock mapping of this page load, which the playhead needs before it is
// first drawn, and logs a failure. A component that calls connectShell gets this same connection.
connectShell();
createRoot(container).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
