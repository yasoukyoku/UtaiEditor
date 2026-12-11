// Colour literals in colour positions: style objects, element styles, canvas and SVG attributes (ADR-0023 item 3).
// Lines without an expectation marker must not be reported.
declare const element: HTMLElement;
declare const ctx: CanvasRenderingContext2D;
declare const gradient: CanvasGradient;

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

element.style.borderColor = "#abcdef"; // @expect colour
element.style.setProperty("border-color", "white"); // @expect colour
ctx.fillStyle = "black"; // @expect colour
gradient.addColorStop(0, "navy"); // @expect colour
element.style.gridArea = "menu";
export const query = document.querySelector("#add");
export const many = document.querySelectorAll("#bad");
