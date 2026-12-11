// Colour literals in colour positions: style objects, element styles, canvas and SVG attributes (ADR-0023 item 3).
// Lines without an expectation marker must not be reported.
import type { CSSProperties } from "react";

declare const element: HTMLElement;
declare const ctx: CanvasRenderingContext2D;
declare const gradient: CanvasGradient;
declare const cond: boolean;
declare const fallback: string | undefined;

export function Styled() {
  return (
    <div>
      <div style={{ border: "1px solid #ccc" }} /> {/* @expect colour */}
      <div style={{ color: "rebeccapurple" }} /> {/* @expect colour */}
      <div style={{ background: "linear-gradient(red, transparent)" }} /> {/* @expect colour */}
      <svg><rect fill="red" /></svg> {/* @expect colour */}
      <svg><stop stopColor="#123" /></svg> {/* @expect colour */}
      <a href="#decade">top</a>
      <div style={{ gridArea: "menu", transition: "background 120ms ease" }} />
      <div style={{ color: "var(--c-pane-well)", borderColor: "currentColor", outlineColor: "transparent" }} />
      <div style={{ fontFamily: "Red Hat Text" }} />
      <svg><rect fill="url(#abc)" /></svg>
    </div>
  );
}

element.style.border = "1px solid #abcdef"; // @expect colour
element.style.setProperty("border-color", "white"); // @expect colour
ctx.fillStyle = "black"; // @expect colour
gradient.addColorStop(0, "navy"); // @expect colour
element.style.gridArea = "menu";
export const query = document.querySelector("#add");
export const many = document.querySelectorAll("#bad");

// Style objects reached through a style property, conditionals, logical operators, CSSProperties and Object.assign,
// and more colour attributes. Each value is one that only its position makes a colour.
export const nested = { style: { color: "red" } }; // @expect colour
export function Conditional() {
  return (
    <div>
      <div style={cond ? { color: "red" } : undefined} /> {/* @expect colour */}
      <div style={fallback ? undefined : { borderColor: "navy" }} /> {/* @expect colour */}
      <div style={(cond && { outlineColor: "teal" }) || undefined} /> {/* @expect colour */}
      <div style={{ color: cond ? "red" : "inherit" }} /> {/* @expect colour */}
      <div style={{ color: fallback ?? "white" }} /> {/* @expect colour */}
      <div style={{ "--tint": "red" } as CSSProperties} /> {/* @expect colour */}
      <svg><rect stroke="red" /></svg> {/* @expect colour */}
      <svg><text color="red" /></svg> {/* @expect colour */}
      <svg><feFlood floodColor="red" /></svg> {/* @expect colour */}
      <svg><feDiffuseLighting lightingColor="red" /></svg> {/* @expect colour */}
    </div>
  );
}
export const annotated: CSSProperties = { color: "red" }; // @expect colour
export const maybe: CSSProperties | undefined = cond ? { border: "1px solid #abcdef" } : undefined; // @expect colour
export const custom: CSSProperties & Record<`--${string}`, string> = { "--accent": "red" }; // @expect colour
export const asserted = { color: "red" } as CSSProperties; // @expect colour
export const satisfied = { borderColor: "navy" } satisfies React.CSSProperties; // @expect colour
Object.assign(element.style, { color: "red" }); // @expect colour
ctx.strokeStyle = "red"; // @expect colour
ctx.shadowColor = "navy"; // @expect colour
element.style.filter = "drop-shadow(0 0 2px red)"; // @expect colour
element.style.cssText = "width: 10px; color: red"; // @expect colour
element.style.setProperty("--row-tint", "teal"); // @expect colour
// System colours in a colour-bearing property or a --c- token.
element.style.color = "Canvas"; // @expect colour
element.style.setProperty("--c-accent", "Highlight"); // @expect colour

// Negative: the same words where they are not colours, and "#..." selectors, ids and fragments.
element.style.cssText = "width: 10px; transition: background 1s";
element.style.gridArea = "Menu";
element.style.setProperty("--layout-area", "Menu");
export const plain = { color: "red" };
export const closest = element.closest("#add");
export const matching = element.matches("#add");
export const byId = document.getElementById("#add");
export const link = { href: "#add", id: "#bed" };
location.hash = "#cafe";
export const atTop = location.hash === "#face";
export function route() {
  switch (location.hash as string) {
    case "#add":
      return 1;
    case "#bed":
      return 2;
    default:
      return 0;
  }
}
export function byColour(value: string) {
  switch (value) {
    case "#abc": // @expect colour
      return 1;
    default:
      return 0;
  }
}
location.href = "#cab";
element.closest("a")!.href = "#dab";
history.pushState(null, "", "#beef");
history.replaceState(null, "", "#dead");
location.assign("#fade");
window.location.replace("#bead");
