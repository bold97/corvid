# Behavior: READ-001 — Read a message

Status: draft (study needed)
Standards: RFC 5322, RFC 2045-2049, RFC 2047, HTML sanitization policy
Study evidence: `study/read-001/` (private)

## Goal

A user can open a message and read its text, HTML (safely), attachments, and headers without
leaving the app or risking the machine.

## Observable behavior

1. Selecting a message shows: subject, from/to/cc, date, body, attachment list, and a "show
   details" view for headers.
2. HTML mail renders as a sanitized subset: text, links, basic emphasis, inline images from the
   message; remote images/scripts/forms/iframes are blocked by default. A banner says remote
   content was blocked and offers "show once" / "always for this sender".
3. Plain-text mail renders as text with link detection; no HTML injection.
4. Encodings: UTF-8, GBK/GB18030, RFC 2047 headers, and declared charsets; malformed bytes are
   replaced, not fatal.
5. Attachments show name, size, type; opening/saving is explicit; dangerous types warn.
6. Links open in the system browser after confirmation; `javascript:`/`file://` never open.
7. Large messages and large threads stay responsive; paging/virtualization.
8. Print/export produces a safe representation.

## States

`empty → loading → rendered | blocked_remote | error`

## Errors

- Malformed MIME: show what could be parsed, a redacted diagnostic, and the raw source on demand.
- Missing body: say so; offer "download full message".
- Unsupported attachment type: show the type and a save option, no auto-open.

## Acceptance

- [ ] Fixtures: plain, HTML, GBK, nested multipart, inline image, malformed, huge header.
- [ ] XSS corpus: script, event handler, `javascript:`, `file://`, iframe, form, meta refresh,
      CSS `url()`, SVG — all blocked.
- [ ] Remote image blocked by default; "show once" works; tracking pixel blocked.
- [ ] Link confirmation; external browser only.
- [ ] Screenshots: light/dark, zh/en, 100/125/150/200% DPI, long subject/address.
- [ ] Keyboard navigation and screen-reader labels.

## Clean-room notes

- Original rendering and original strings; no reference-client HTML templates or assets.
- The sanitizer policy is ours; do not copy another client's allowlist.

## Open questions for study

- How the reference client presents remote-content blocking and "show images".
- How it handles `winmail.dat`/TNEF (likely unsupported in MVP; confirm).
- How it renders RTL and CJK without layout breakage.
