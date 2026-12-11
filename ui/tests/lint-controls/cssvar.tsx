// var() in script strings names a custom property that the token source, a style sheet of the UI or the same file
// defines (ADR-0023 item 3). Lines without an expectation marker must not be reported.
declare const element: HTMLElement;

export const known = <div style={{ color: "var(--c-pane-well)" }} />;
export const unknown = <div style={{ color: "var(--no-such-token)" }} />; // @expect cssvar
export const local = <div style={{ "--row-h": "20px", height: "var(--row-h)" }} />;
element.style.setProperty("--gap", "4px");
element.style.padding = "var(--gap)";
element.style.margin = `calc(var(--missing-gap) * 2)`; // @expect cssvar
declare const name: string;
// Definitions in a CSS text and under a computed literal key.
element.style.cssText = "--from-text: 1px";
element.style.width = "var(--from-text)";
export const computed = { ["--from-key"]: "2px" };
element.style.height = "var(--from-key)";
element.style.gap = "var(--gap, 2px)";
// Names built at run time cannot be checked.
element.style.color = `var(--c-${name})`; // @expect cssvar
element.style.margin = "var(--" + name + ")"; // @expect cssvar
element.style.padding = `var(${name})`; // @expect cssvar
element.style.columnGap = `var(--gap${name})`; // @expect cssvar
