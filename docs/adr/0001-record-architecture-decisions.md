# ADR-0001: Record architecture decisions

- Status: Superseded by ADR-0021
- Date: 2026-12-06

## Context

UtaiEditor replaces UTAI (v1) and UtaiSynthesizer (v2). In v2, decisions were scattered across informal notes and discussion logs kept apart from the code. They were hard to find and hard to check. Some rules recorded there as closed to further discussion later turned out to be scope choices for one feature, not permanent rules. One example is the v2 rule against real-time synthesis, VST hosting and automation, which was a scope decision for the instrument track only.

The product repository will become public. Its technical documentation is in English, and it must not contain local environment details, personal information or other sensitive data.

Most decisions are settled as a whole, but some ADRs hold a few items, or one section, that still wait for the owner while the rest is settled. Other ADRs already build on the settled part. The status of such an ADR must show both facts.

## Decision

1. Architecture decisions are recorded as ADRs in `docs/adr/` of the product repository. Other English technical documents live in `docs/dev/` (ADR-0018), and ADRs may cite them.
2. One Markdown file per decision, named `NNNN-short-title.md`. Numbers are assigned in sequence from 0001 and never reused.
3. ADRs are written in English. Other ADRs are cited as ADR-NNNN.
4. Each ADR follows this template. The Status note line is optional and is used only as item 5 describes. The Open questions section is added only when there are open points.

   ```
   # ADR-NNNN: <Title>

   - Status: <status>
   - Status note: <items still awaiting the owner>
   - Date: <YYYY-MM-DD>

   ## Context
   ## Decision
   ## Consequences
   ## Alternatives considered
   ## Open questions
   ```

   Context states the problem, the forces, and the lessons and external facts behind the decision. Decision states what we do, as precise statements. Consequences states what becomes easier, what becomes harder, and the risks and how we watch them. Alternatives considered names each option and why it was not chosen.
5. Allowed statuses:
   - Proposed: the whole ADR is drafted and awaits the owner's review. It records a proposal, not a decision.
   - Accepted: decided by the owner, or a choice made on research evidence and reported to the owner. The owner may supersede it later with a new ADR (item 6). An Accepted ADR may carry one "Status note" line, directly under its status, that names the items still awaiting the owner. Each such item is marked "(proposed, awaiting owner review)" in its text. The marker stands at the end of the item it qualifies, and an Alternatives entry that depends on such an item carries the same marker.
   - Superseded by ADR-NNNN: replaced by the named ADR.
   - Deprecated: no longer applies and has no replacement.
6. ADRs are never deleted. A changed decision is a new ADR that names the ADR it replaces. The old ADR keeps its text; only its status line changes to "Superseded by ADR-NNNN". The superseding ADR states the reason in its Context; a Deprecated ADR states the reason in one line under its status.
7. An Accepted ADR records decisions made by the owner and choices made on research evidence that were reported to the owner. Items in it that still await the owner carry the marker and the status note of item 5. A Proposed ADR records a proposal awaiting the owner. An ADR does not introduce decisions of its own. Points the sources leave open are listed under Open questions.
8. ADR text contains no absolute local paths, user or machine names, personal information, verbatim quotes of the owner, internal identifiers (of decisions, sessions, research items, workflows or agents), or references to files outside the product repository. Public URLs are allowed. Lessons from v1 and v2 are described in general engineering terms. Project phases are named by their content (for example, the prototype phase), never by a number or by reference to a plan outside the repository.
9. Decision statements are written so that they can be checked: by a test, a lint, a review of the code, or a recorded prototype result.
10. One ADR owns each topic. Other ADRs point to the owner in one sentence and do not restate its rule.
11. Terms follow the ADR that defines them, for example "app root" and "data root" (ADR-0014) and the lane ids (ADR-0010). Spelling is British for "licence" (noun) and "catalogue"; "backend" and "plugin" are written as one word.

## Consequences

- Contributors, including AI agents, find the current rule and its reasons in one place in the repository.
- The full history of a decision stays readable, because superseded ADRs remain.
- Changing a decision costs one new file. This is intentional: it makes changes visible.
- A reader sees from the status lines which parts of an Accepted ADR still wait for the owner. Each such item carries its marker in the text, so a search finds all of them.
- A status note must be kept current. A stale note would hide a settled item or present a pending one as settled.
- Every ADR must be reviewed against the privacy rule before it is committed, because the repository will be public.
- With one owner per topic, a rule changes in one file, and the pointers in other ADRs stay valid.

## Alternatives considered

- Keep decisions in informal notes outside the code, as in v2. Not chosen: not reviewed with the code, hard to cite, and rules lost their original scope.
- Edit decisions in place. Not chosen: it loses the reason for the old decision and the date of the change.
- Move items that await the owner to Open questions. Not chosen: the concrete proposal would leave the Decision text, although other ADRs already build on the settled items around it.
- Split such an ADR into an Accepted and a Proposed ADR. Not chosen: one topic would be spread over two records.

## Open questions

- How the owner's confirmation of an item marked "(proposed, awaiting owner review)" is recorded: by removing the marker and the status note in place, or by a new ADR. A veto changes the decision and therefore needs a new ADR (item 6).
