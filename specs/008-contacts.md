# Behavior: CONT-001 — Contacts

Status: draft (study needed)
Standards: RFC 6350 (vCard 4.0), RFC 2426 (vCard 3.0 compatibility)
Study evidence: `study/cont-001/` (private)

## Goal

A user can keep local contacts and groups, autocomplete recipients, and import/export vCard/CSV
without losing data.

## Observable behavior

1. Contacts window: list, search, detail (name, emails, phones, organization, notes), groups.
2. Compose autocomplete suggests contacts from the local address book and recent recipients;
   keyboard selection works.
3. Add/edit/delete; duplicate detection by email (case-insensitive) with a merge choice.
4. Import vCard/CSV: preview, map fields, report skipped/invalid rows; no silent loss.
5. Export vCard/CSV: UTF-8, correct line folding, photos optional.
6. Contacts are local; no network sync in the MVP (CardDAV later).

## States

`idle → editing → saved | error`

## Errors

- Invalid vCard: skip the card, report the reason, keep the rest.
- Duplicate email: ask merge/keep both.
- CSV encoding (GBK/UTF-8): detect and show; never mojibake silently.
- Photo too large: cap or ask.

## Acceptance

- [ ] vCard 3.0/4.0 round-trip: names, emails, phones, groups, notes.
- [ ] CSV with Chinese headers and GBK encoding: detected and imported.
- [ ] Autocomplete: keyboard, duplicates, recent recipients.
- [ ] No network access.
- [ ] Screenshots: list, detail, import preview, duplicate dialog.

## Clean-room notes

- Our own contact schema and UI; no reference-client address book format.
- Test contacts are synthetic.

## Open questions for study

- How the reference client groups contacts and merges duplicates.
- Which fields it shows in autocomplete.
- Whether it supports contact photos in the list.
