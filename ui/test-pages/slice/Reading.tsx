// SPDX-License-Identifier: GPL-3.0-or-later
import type { ReactNode } from "react";

/** One line that the automated tests read by its id. */
export function Reading({ id, label, children }: { id: string; label: string; children: ReactNode }) {
  return (
    <div className="reading" lang="en">
      <span>{label}</span>
      <output id={id} aria-label={label}>
        {children}
      </output>
    </div>
  );
}
