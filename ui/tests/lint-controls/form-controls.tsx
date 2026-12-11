// Native form controls outside the control kit (ADR-0016 item 5).
import { createElement } from "react";

export function Form() {
  return (
    <div>
      <input /> {/* @expect form */}
      <button type="button" /> {/* @expect form */}
      <progress /> {/* @expect form */}
      <span />
    </div>
  );
}

export const select = createElement("select"); // @expect form
export const area = document.createElement("textarea"); // @expect form
export const meter = document.createElementNS("http://www.w3.org/1999/xhtml", "meter"); // @expect form
export const field = document.createElement(`input`); // @expect form
