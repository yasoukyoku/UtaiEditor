// Rule 16: no browser storage for state.
export const a = localStorage.getItem("x"); // @expect rule16
export const b = window.sessionStorage; // @expect rule16
export const c = indexedDB; // @expect rule16
export const d = caches; // @expect rule16
export const e = document.cookie; // @expect rule16
export const f = navigator.storage; // @expect rule16
