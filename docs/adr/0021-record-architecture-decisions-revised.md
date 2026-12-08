# ADR-0021: Record architecture decisions (revised)

- Status: Accepted
- Date: 2026-12-08

## Context

UtaiEditor replaces UTAI (v1) and UtaiSynthesizer (v2). In v2, decisions were scattered across informal notes and discussion logs kept apart from the code. They were hard to find and hard to check. Some rules recorded there as closed to further discussion later turned out to be scope choices for one feature, not permanent rules. One example is the v2 rule against real-time synthesis, VST hosting and automation, which was a scope decision for the instrument track only.

The product repository will become public. Its technical documentation is in English, and it must not contain local environment details, personal information or other sensitive data.

Most decisions are settled as a whole, but some ADRs hold a few items, or one section, that still wait for the owner while the rest is settled. Other ADRs already build on the settled part. The status of such an ADR must show both facts.

ADR-0001 set these rules. Using it showed where it fell short:

- It knew only the supersession of a whole ADR. A later decision that changes a few items of an ADR, while the other items stay in force, could only be recorded by copying the whole ADR.
- It left open how the owner's confirmation of an item marked "(proposed, awaiting owner review)" is recorded, and it had no form for an owner who changes such an item while confirming it. On 2026-12-07 the owner answered the two questions that the pending items of four ADRs waited on: one answer confirmed the proposal as written, the other confirmed it with a change to its text. Without a settled form, the markers and status notes stayed in place after the answers.
- It gave no form for recording the answer to an open question once a source settles it, or for correcting a wrong pointer or a slip.
- The owner approved the visual design on 2026-12-07. It lives in `docs/design/` (ADR-0022), a folder that ADR-0001 did not name.

This ADR replaces ADR-0001 as a whole and settles its open question. Items 1 to 11 keep their numbers. Items 2, 3 and 7 to 11 are unchanged; item 1 also names `docs/design/`, items 4 and 5 add the Owner review line, and items 5 and 6 allow single items to be superseded. Items 12 to 15 are new.

## Decision

1. Architecture decisions are recorded as ADRs in `docs/adr/` of the product repository. Other English technical documents live in `docs/dev/` (ADR-0018), and the approved visual design lives in `docs/design/` (ADR-0022). ADRs may cite both.
2. One Markdown file per decision, named `NNNN-short-title.md`. Numbers are assigned in sequence from 0001 and never reused.
3. ADRs are written in English. Other ADRs are cited as ADR-NNNN.
4. Each ADR follows this template. The Owner review line and the Status note line are optional and are used only as items 12 and 5 describe. The Open questions section is added only when there are open points.

   ```
   # ADR-NNNN: <Title>

   - Status: <status>
   - Owner review: <YYYY-MM-DD>, items <list> confirmed[; item <N> amended by the owner]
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
   - Accepted: decided by the owner, or a choice made on research evidence and reported to the owner. The owner may supersede it later with a new ADR (item 6). An Accepted ADR may carry one "Status note" line under its status, below the Owner review lines if there are any, that names the items still awaiting the owner. Each such item is marked "(proposed, awaiting owner review)" in its text. The marker stands at the end of the item it qualifies, and an Alternatives entry that depends on such an item carries the same marker.
   - Accepted; items N superseded by ADR-NNNN: accepted, with the listed items replaced by the named ADR (item 15). The other items stay in force.
   - Superseded by ADR-NNNN: replaced as a whole by the named ADR.
   - Deprecated: no longer applies and has no replacement.
6. ADRs are never deleted. A changed decision is a new ADR that names the ADR, or the items of an ADR, that it replaces. When it replaces a whole ADR, the old ADR keeps its text; only its status line changes to "Superseded by ADR-NNNN". When it replaces single items, item 15 applies. The superseding ADR states the reason in its Context; a Deprecated ADR states the reason in one line under its status.
7. An Accepted ADR records decisions made by the owner and choices made on research evidence that were reported to the owner. Items in it that still await the owner carry the marker and the status note of item 5. A Proposed ADR records a proposal awaiting the owner. An ADR does not introduce decisions of its own. Points the sources leave open are listed under Open questions.
8. ADR text contains no absolute local paths, user or machine names, personal information, verbatim quotes of the owner, internal identifiers (of decisions, sessions, research items, workflows or agents), or references to files outside the product repository. Public URLs are allowed. Lessons from v1 and v2 are described in general engineering terms. Project phases are named by their content (for example, the prototype phase), never by a number or by reference to a plan outside the repository.
9. Decision statements are written so that they can be checked: by a test, a lint, a review of the code, or a recorded prototype result.
10. One ADR owns each topic. Other ADRs point to the owner in one sentence and do not restate its rule.
11. Terms follow the ADR that defines them, for example "app root" and "data root" (ADR-0014) and the lane ids (ADR-0010). Spelling is British for "licence" (noun) and "catalogue"; "backend" and "plugin" are written as one word.
12. The owner's answer to items marked "(proposed, awaiting owner review)" is recorded in the same ADR, in place. A confirmed item loses its marker. An item the owner amended during the review is rewritten to the owner's answer and loses its marker. Alternatives entries that carried the marker lose it as well. Sentences that only made sense while an item was pending, such as what would follow if the owner chose otherwise, are removed or rewritten as settled. The Status note line is deleted once no marked item remains. For each review the status block gains an Owner review line (item 4) directly under the Status line: the date of the review, the items confirmed ("item N" for a single item), and any item the owner amended. Confirming or amending a marked item does not change a decision, because a marked item is a proposal (item 5). A veto of a marked item still needs a new ADR (item 6).
13. When a source settles an open question (an owner decision, a choice made on research evidence and reported to the owner, or a recorded prototype result), the answer is added to the same ADR in place as a Decision item: after the last Decision item, or as a lettered sub-item (for example 25a) next to the item it extends. Existing item numbers never change. The new item ends with "(settled on YYYY-MM-DD)", the date on which the answer is added to the ADR, placed after its last full stop, and the open question is deleted. When only part of an open question is settled, the settled part is recorded in the same way, or by a new ADR where the answer changes an item (item 15), and the open question is narrowed to what stays open. Settling an open question does not change a decision.
14. Editorial corrections are made in place, without a marker: a wrong pointer, a slip, or wording that contradicts another item of the same ADR or the ADR that owns the topic (item 10), where a source already establishes the right content. An editorial correction does not change what an item decides; the earlier wording stays in the repository history.
15. A new ADR may supersede single items of an older ADR. The status line of the older ADR then names the items and the new ADR, in the form "- Status: Accepted; items 4, 6 and 18 superseded by ADR-NNNN" ("item 1" for a single item). Each superseded item keeps its text and ends with "(superseded by ADR-NNNN)", placed after its last full stop. The new ADR states the replacement of each superseded item and names the item it replaces. Changing what an Accepted item decides always needs a new ADR (item 6); it is never done in place.

## Consequences

- Contributors, including AI agents, find the current rule and its reasons in one place in the repository.
- The full history of a decision stays readable, because superseded ADRs and superseded items keep their text.
- Changing a decision costs one new file. This is intentional: it makes changes visible. A change to a few items no longer needs a copy of the whole ADR (item 15).
- A reader sees from the status lines which parts of an Accepted ADR still wait for the owner, which items another ADR has replaced, and when the owner reviewed it. Pending and superseded items carry their marker in the text, so a search finds all of them.
- A status note must be kept current. A stale note would hide a settled item or present a pending one as settled. Item 12 gives the form for clearing it.
- Every ADR must be reviewed against the privacy rule before it is committed, because the repository will be public.
- With one owner per topic, a rule changes in one file, and the pointers in other ADRs stay valid.
- A topic whose items were superseded one by one is read in two ADRs: the older one for the items still in force, the newer one for the replacements.
- Edits in place (items 12 to 14) keep the earlier wording only in the repository history. The Owner review line and the "(settled on YYYY-MM-DD)" ending keep the date in the text; an editorial correction carries no date.
- Whether an edit in place in fact changes a decision is a judgement; an edit that does needs a new ADR (item 15).

## Alternatives considered

- Keep decisions in informal notes outside the code, as in v2. Not chosen: not reviewed with the code, hard to cite, and rules lost their original scope.
- Edit decisions in place. Not chosen: it loses the reason for the old decision and the date of the change. Items 12 to 14 allow edits in place only where no decision changes: the owner's answer to a proposal, the answer to an open question, and an editorial correction.
- Move items that await the owner to Open questions. Not chosen: the concrete proposal would leave the Decision text, although other ADRs already build on the settled items around it.
- Split such an ADR into an Accepted and a Proposed ADR. Not chosen: one topic would be spread over two records.
- Supersede a whole ADR to change one of its items, the only route under ADR-0001. Not chosen: the new ADR would copy every unchanged item, which hides the change and gives the unchanged items a second place where they could drift apart.
- Record the owner's confirmation of a marked item with a new ADR, the other route ADR-0001 left open. Not chosen: a confirmation changes no decision, and a new ADR for it would spread one topic over two records.
- Record the owner's answers only in decision notes kept outside the repository. Not chosen: the ADRs would keep presenting settled items as pending, and contributors read the repository, which may not refer to files outside it (item 8).
