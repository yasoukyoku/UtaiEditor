// SPDX-License-Identifier: GPL-3.0-or-later
// The picture for the gate about black windows: a canvas over the whole window with the dark colours of the theme, drawn
// anew on every frame. As a control it can be black, or stand still.
import "../../../../ui/src/generated/tokens.css";

export type Ground = "normal" | "black" | "frozen";

const PANES = ["--c-pane-well", "--c-pane-roll-natural", "--c-pane-track-headers", "--c-pane-side-bar"];

/** Gives the function that shows a ground. `page` is hidden then, because a caret that blinks makes new frames too. */
export function pictureOn(canvas: HTMLCanvasElement, state: HTMLElement, page: HTMLElement): (ground: Ground) => void {
  // Without an alpha channel an empty canvas is black.
  const context = canvas.getContext("2d", { alpha: false });
  if (context === null) throw new Error("the page has no canvas to draw on");
  // It covers the buttons too. UI Automation presses them all the same.
  Object.assign(canvas.style, { position: "fixed", inset: "0", width: "100%", height: "100%" });
  const colours = getComputedStyle(document.documentElement);
  let wanted: Ground = "normal";
  let next = 0;
  let frames = 0;

  const draw = () => {
    const width = Math.round(innerWidth * devicePixelRatio);
    const height = Math.round(innerHeight * devicePixelRatio);
    if (canvas.width !== width) canvas.width = width;
    if (canvas.height !== height) canvas.height = height;
    context.clearRect(0, 0, width, height);
    if (wanted !== "black") {
      const pane = Math.ceil(width / PANES.length);
      PANES.forEach((name, number) => {
        context.fillStyle = colours.getPropertyValue(name);
        context.fillRect(number * pane, 0, pane, height);
      });
      context.fillStyle = colours.getPropertyValue("--c-accent-signal");
      context.fillRect((frames * 8) % width, 0, 8, height);
      frames += 1;
    }
    if (state.textContent !== wanted) state.textContent = wanted;
    if (wanted !== "frozen") next = requestAnimationFrame(draw);
  };

  return (ground) => {
    page.hidden = true;
    canvas.hidden = false;
    wanted = ground;
    cancelAnimationFrame(next);
    next = requestAnimationFrame(draw);
  };
}
