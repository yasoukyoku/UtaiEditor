// Rule 2: media creation and use through members and factories.
declare const ctx: { decodeAudioData(buffer: ArrayBuffer): void; createOscillator(): void };
declare const element: { setSinkId(id: string): void };

export function use(buffer: ArrayBuffer) {
  document.createElement("audio"); // @expect rule2
  document.createElement("VIDEO"); // @expect rule2
  document.createElementNS("http://www.w3.org/1999/xhtml", "embed"); // @expect rule2
  ctx.decodeAudioData(buffer); // @expect rule2
  ctx["createOscillator"](); // @expect rule2
  element.setSinkId("default"); // @expect rule2
  document.createElement("div");
  document.createElement(`audio`); // @expect rule2
  ctx[`decodeAudioData`](buffer); // @expect rule2
  return navigator.mediaDevices; // @expect rule2
}

export const devices = navigator["mediaDevices"]; // @expect rule2
export const session = navigator[`mediaSession`]; // @expect rule2
