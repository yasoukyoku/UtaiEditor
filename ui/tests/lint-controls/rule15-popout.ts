// Rule 15: no same-heap pop-outs.
declare const dockview: { addPopoutGroup(panel: unknown): void };

export function popOut() {
  window.open("panel"); // @expect rule15 rule15
  open("panel"); // @expect rule15
  dockview.addPopoutGroup({}); // @expect rule15
}
