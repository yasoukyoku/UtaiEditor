// Rule 11: frames, whose child windows the tripwire does not reach. Lines without an expectation marker must not be
// reported.
declare const element: HTMLElement;
declare function IFrameLike(): null;

export const view = <iframe src="about:blank" />; // @expect rule11
export const made = document.createElement("iframe"); // @expect rule11
export const madeTemplate = document.createElement(`frame`); // @expect rule11
element.innerHTML = "<iframe srcdoc='x'></iframe>"; // @expect rule11
element.insertAdjacentHTML("beforeend", `<frameset></frameset>`); // @expect rule11
export const custom = <IFrameLike />;
