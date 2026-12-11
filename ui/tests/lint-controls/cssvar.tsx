// var() in script strings names a custom property that the token source, a style sheet of the UI or the same file
// defines (ADR-0023 item 3). Lines without an expectation marker must not be reported.
declare const element: HTMLElement;

export const known = <div style={{ color: "var(--c-pane-well)" }} />;
export const unknown = <div style={{ color: "var(--no-such-token)" }} />; // @expect cssvar
export const local = <div style={{ "--row-h": "20px", height: "var(--row-h)" }} />;
element.style.setProperty("--gap", "4px");
element.style.padding = "var(--gap)";
element.style.margin = `calc(var(--missing-gap) * 2)`; // @expect cssvar
