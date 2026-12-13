# Behavior: RULE-001 — Rules and filters

Status: draft (study needed; only substring match plus move/read/flag actions are implemented)
Standards: none (local behavior)
Study evidence: `study/rule-001/` (private)

## Goal

A user can route incoming mail automatically: match on sender/subject/headers/size/attachment,
then move, mark, delete, forward, or notify — in a predictable order, without loops.

## Observable behavior

1. The rules list shows order, enabled state, match summary, and action summary.
2. Match fields: from, to/cc, subject, header name/value, body text (optional), size, has
   attachment, folder/account.
3. Actions: move to folder, mark read/starred, delete, forward, notify, stop processing. Corvid has
   folders, not labels, so no label action is planned for the MVP.
4. Rules run in order; a "stop" action ends evaluation; a rule cannot trigger itself into a loop.
5. User regexes are bounded (length/time); a catastrophic pattern is rejected with a reason.
6. A dry-run shows which existing messages would match, without changing them.
7. Rules are per account; import/export uses a documented JSON format.

## States

`idle → evaluating → applied | skipped | error`

## Errors

- Invalid regex: show the error; do not save.
- Target folder missing: skip the action with a visible warning; keep the rule.
- Loop detected: stop and report; never spin.
- Forward failure: queue/retry; do not lose the original.

## Acceptance

- [ ] Local lab: match/action/order/stop; disabled rules do not run.
- [ ] Loop attempt: terminates and reports.
- [ ] Catastrophic regex: rejected or bounded.
- [ ] Dry-run matches the applied result.
- [ ] Import/export round-trip.
- [ ] Screenshots: list, editor, dry-run, error.

## Clean-room notes

- Our own rule schema and UI; no reference-client rule format.
- Rule evaluation is local; no mail content leaves the machine.

## Open questions for study

- How the reference client orders rules and presents "stop processing".
- Which match fields it exposes (header names, size units, attachment filters).
- How it handles a rule whose target folder was deleted.
