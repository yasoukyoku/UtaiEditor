// SPDX-License-Identifier: GPL-3.0-or-later
// Puts the lyric page into #root. `commits` decides on the browser's own key event whether it commits the lyric.
import "../../src/generated/tokens.css";
import "./lyric.css";
import { StrictMode } from "react";
import { createRoot } from "react-dom/client";
import { connectShell } from "../../src/bridge/connectShell";
import { LyricPage } from "./LyricPage";

export function mountLyric(commits: (event: KeyboardEvent) => boolean): void {
  const container = document.getElementById("root");
  if (container == null) {
    throw new Error("UI root element #root is missing from index.html");
  }
  createRoot(container).render(
    <StrictMode>
      <LyricPage shell={connectShell()} commits={commits} />
    </StrictMode>,
  );
}
