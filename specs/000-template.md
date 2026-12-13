# Behavior: <ID> — <name>

Status: draft (study needed)
Standards: <RFC / provider doc>
Study evidence: `study/<id>/` (private; never commit)

## Goal

One sentence: what the user can do after this works.

## Observable behavior

1. <trigger>
2. <input>
3. <state changes>
4. <output>
5. <edge cases>

## States

`idle → … → ready | failed`

## Errors

- <error>: <message intent, not copied text>; <retry path>.

## Acceptance

- [ ] Local lab: <server, account, steps>.
- [ ] Real provider: <provider, dedicated test account>.
- [ ] UI: screenshots at 100/125/150/200% DPI, light/dark, zh/en.
- [ ] Security: <HTML/injection/path/TLS/token check>.
- [ ] `Verified:` / `Not verified:` in the PR.

## Clean-room notes

- Original strings in `i18n/`; no reference-client text or assets.
- Behavior learned from public docs/visible UI; no source/binary/file inspection.
- No private data format or undocumented protocol is used.

## Open questions for study

- <question> — needs <evidence>.
