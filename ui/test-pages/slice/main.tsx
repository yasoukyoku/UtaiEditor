// SPDX-License-Identifier: GPL-3.0-or-later
// Entry of the slice test page. A test puts its build in the place of the UI's own pages; the shell does not know it.
import "../../src/tripwire";
import "../../src/generated/tokens.css";
import "./slice.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { connectShell } from "../../src/bridge/connectShell";
import { SlicePage } from "./SlicePage";

const container = document.getElementById("root");
if (container == null) {
  throw new Error("UI root element #root is missing from index.html");
}
createRoot(container).render(
  <StrictMode>
    <SlicePage shell={connectShell()} />
  </StrictMode>,
);
