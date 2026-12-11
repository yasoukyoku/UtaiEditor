// Rule 4: media elements in JSX; rule 2: createElement imported under its own name, and as a member.
import React, { createElement } from "react";

export function Media() {
  return (
    <div>
      <audio /> {/* @expect rule4 */}
      <video src="clip" /> {/* @expect rule4 */}
      <object /> {/* @expect rule4 */}
      <span />
    </div>
  );
}

export const own = createElement("audio"); // @expect rule2
export const member = React.createElement("track"); // @expect rule2
