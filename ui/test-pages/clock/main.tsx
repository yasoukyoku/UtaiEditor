// SPDX-License-Identifier: GPL-3.0-or-later
// Entry of the clock test page. A test puts its build in the place of the UI's own pages; the shell does not know it.
import "../../src/tripwire";
import "../../src/generated/tokens.css";
import "./clock.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { connectShell } from "../../src/bridge/connectShell";
import { ClockPage } from "./ClockPage";
import { ClockProbe } from "./probe.ts";

const container = document.getElementById("root");
if (container == null) {
  throw new Error("UI root element #root is missing from index.html");
}
const shell = connectShell();
const probe = shell === null ? null : new ClockProbe(shell);
createRoot(container).render(
  <StrictMode>
    <ClockPage probe={probe} />
  </StrictMode>,
);
