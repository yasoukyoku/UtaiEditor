# ADR-0026: The crates of crash capture

- Status: Accepted
- Date: 2026-12-21

## Context

ADR-0019 item 14 records the pins chosen on 2026-12-06. Its table for crash capture names three crates, each with an exact version: crash-handler 0.8.1, minidumper 0.11.0 and minidump-writer 0.14.0.

The third version cannot be used with the second. minidumper 0.11.0, the newest release at the time of writing, requires minidump-writer 0.13, and Cargo does not accept 0.14 for that requirement. The product does not call minidump-writer itself: the guardian receives crash requests through minidumper, which writes the dump with the version it requires. A direct dependency on 0.14.0 would only add a second copy that no code uses. A build of the three crates on 2026-12-21 resolved minidump-writer 0.13.0, released on the same day as minidumper 0.11.0.

ADR-0019 item 14 is an item with all its tables, and ADR-0021 item 15 allows a single row to change only by superseding the item.

## Decision

1. Supersedes ADR-0019 item 14. The text and the tables of that item stay in force as they are written there, except the row of the table "Crash capture for every Rust process", which becomes:

   | Dependency | Pin | Risk | Note |
   | --- | --- | --- | --- |
   | crash-handler, minidumper | =0.8.1 (2026-09-25), =0.11.0 (2026-07-20) | low | minidump-writer is not a direct dependency. The lockfile holds the version that minidumper requires, 0.13.0 (2026-07-20). Every bump reruns the crash drills (ADR-0013). |

## Consequences

Easier:
- The version of minidump-writer follows minidumper, which is tested with it.

Harder:
- A fix that exists only in a newer minidump-writer reaches the product only with a minidumper release that requires it, or through a patched dependency, which is a planned change of its own.

## Alternatives considered

- Pinning minidump-writer 0.14.0 as a direct dependency next to minidumper. Not chosen: minidumper would still write every dump with 0.13.0.
- Correcting the row in place as an editorial correction. Not chosen: it changes which crates the product pins, and an item's content changes only through a new ADR (ADR-0021 item 15).
