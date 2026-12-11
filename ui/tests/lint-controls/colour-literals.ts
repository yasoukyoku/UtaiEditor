// Colour literals in script strings outside the generated palette (ADR-0023 item 3).
export const a = "#fff"; // @expect colour
export const b = " #A1B2C3 "; // @expect colour
export const c = "rgb(1 2 3)"; // @expect colour
export const d = `oklch(0.5 0.1 120)`; // @expect colour
export const e = "#heading";
export const f = "issue #1234";
export const g = "var(--c-pane-well)";
export const h = "0 0 4px rgba(0, 0, 0, 0.5)"; // @expect colour
export const i = `1px solid hsl(200 50% 50%)`; // @expect colour
