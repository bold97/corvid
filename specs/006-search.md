# Behavior: SRCH-001 — Search

Status: draft (study needed)
Standards: none (local index); SQLite FTS5 documentation
Study evidence: `study/srch-001/` (private)

## Goal

A user can find a message by text, sender, subject, date, folder, or attachment name, in Chinese
or English, without waiting for a full mailbox scan.

## Observable behavior

1. Search box in the toolbar; results replace the message list with a "search in: all mail /
   current folder" choice.
2. Text search covers subject, sender/recipients, body text, and attachment names.
3. Chinese tokenization works (words and substrings); Latin search is case-insensitive; full-width
   and half-width forms match.
4. Filters: from/to, subject, date range, folder, has attachment, unread/starred.
5. Results show the matching snippet with the query highlighted; opening a result opens the
   message in the reader.
6. The index is local and rebuildable; a stale/missing index shows a "rebuild" state, not an
   empty result.
7. Search never sends the query or the mail anywhere.

## States

`idle → indexing → ready | rebuilding | error`

## Errors

- Index missing/corrupt: offer rebuild; the mail store is untouched.
- Query too broad: ask for a narrower term or cap results with a "show more" path.
- CJK font/tokenizer missing: fall back to substring search, say so.

## Acceptance

- [ ] 10k-message mailbox: Chinese and English queries, sender, subject, attachment name, date.
- [ ] Full-width/half-width and case variants match.
- [ ] Rebuild index from EML; same results.
- [ ] No network access during search (verified by the test lab).
- [ ] Large result set stays responsive.
- [ ] Screenshots: empty, results, no results, rebuilding.

## Clean-room notes

- Our own index schema and ranking; no reference-client index format.
- Search queries and mail content stay local.

## Open questions for study

- How the reference client scopes search (all mail vs current folder) and presents results.
- Whether it indexes attachment contents (MVP: names only; content later, with a size cap).
