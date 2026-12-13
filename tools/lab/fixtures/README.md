# Fixtures

Synthetic or openly licensed mail fixtures for tests. Never commit real personal mail.

Present:

- `plain.eml` — plain text, ASCII.
- `html.eml` — HTML + plain alternative, a remote image, and a script (sanitizer test material).
- `attachment.eml` — a text attachment.
- `gbk.eml` — GBK body and RFC 2047 subject.
- `encoded-words.eml` — RFC 2047 subject and display name.
- `nested.eml` — `multipart/mixed` with a `message/rfc822` attachment.
- `malformed.eml` — broken boundary, invalid base64, unknown charset.
- `long-header.eml` — a 2000-character subject.

Planned for M7 (security):

- `xss.eml` — event handler, `javascript:`, iframe, form, meta refresh, CSS `url()`.
- `attachment-traversal.eml` — `../../evil`, absolute path, device name, double extension.
- `contacts.vcf` — vCard 3.0/4.0 with a group and Chinese names.
- `calendar.ics` — simple invite (P2).

Record the source and license of every file in `SOURCES.txt`.
