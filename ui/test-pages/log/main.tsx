// SPDX-License-Identifier: GPL-3.0-or-later
// Entry of the log test page. A test puts its build in the place of the UI's own pages; the shell does not know it.
import "../../src/tripwire";
import "../../src/generated/tokens.css";
import "./log.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { connectShell } from "../../src/bridge/connectShell";
import { LogPage } from "./LogPage";

const container = document.getElementById("root");
if (container == null) {
  throw new Error("UI root element #root is missing from index.html");
}
createRoot(container).render(
  <StrictMode>
    <LogPage shell={connectShell()} />
  </StrictMode>,
);
