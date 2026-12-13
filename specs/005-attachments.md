# Behavior: ATT-001 — Attachments

Status: draft (study needed)
Standards: RFC 2045-2049, RFC 2183 (Content-Disposition)
Study evidence: `study/att-001/` (private)

## Goal

Attachments are listed, previewed when safe, saved, and opened without letting a message write
outside its folder or launch something dangerous.

## Observable behavior

1. The reader lists attachments with name, size, type, and inline/regular disposition.
2. Inline images referenced by `cid:` render in the sanitized body; other inline parts are listed.
3. Save uses the user's chosen folder and a sanitized name; the name is unique and never
   overwrites silently.
4. Open uses the system handler only after an explicit action; dangerous types warn first.
5. Attachment names with `/`, `\`, `..`, drive letters, device names, control characters, or
   trailing dots/spaces are sanitized on every platform.
6. Type is sniffed from content; the declared MIME type is advisory; a mismatch is shown.
7. Archives are inspected before extraction; a zip bomb or path traversal is refused.
8. Large attachments can be saved without loading the whole message into memory.

## States

`listed → saving → saved | opened | refused`

## Errors

- Name collision: suggest a numbered name, never overwrite.
- Disk full/permission: clear error; partial file removed.
- Dangerous type: warn, require confirmation, no auto-open.
- Archive bomb/traversal: refuse and explain.

## Acceptance

- [ ] Fixtures: normal, inline `cid:`, double extension, `../../evil`, `CON`, long name, Unicode.
- [ ] Windows/macOS/Linux: sanitized names; no path outside the chosen folder.
- [ ] Type mismatch: declared PDF but executable content -> warn/refuse.
- [ ] Zip with `../` entries: refused.
- [ ] Large attachment: memory stays bounded.
- [ ] Screenshots: attachment list, save dialog, dangerous-type warning.

## Clean-room notes

- Original strings and dialogs; no reference-client assets.
- Sanitization rules are ours and documented in `core-security`.

## Open questions for study

- How the reference client groups inline vs regular attachments.
- What it does with `winmail.dat`/TNEF (likely unsupported in MVP).
- How it names duplicates and very long names.
