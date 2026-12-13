# Behavior: SEND-001 — Compose and send

Status: draft (study needed; autosave/crash recovery and the offline outbox are not implemented)
Standards: RFC 5322, RFC 2045-2049, RFC 5321, RFC 6409 (submission), RFC 7628 (OAUTHBEARER)
Study evidence: `study/send-001/` (private)

## Goal

A user can write a plain-text or HTML message with attachments, save a draft, send it, and see a
clear result, including offline and failure cases.

## Observable behavior

1. Compose window: To/Cc/Bcc, subject, body (plain text first; a safe rich-text toolbar later),
   attachments, signature, priority.
2. Recipient parsing accepts `Name <addr>` and comma/semicolon lists; invalid addresses are
   flagged before send.
3. Send uses the account's SMTP settings: implicit TLS or STARTTLS, AUTH (password/app password/
   OAuth2), and a clear error for each failure.
4. Drafts will autosave locally; closing the window keeps the draft; a crash does not lose it.
   **Not implemented:** the current UI has a manual Save draft; the fields stay in memory only.
5. Offline: the message goes to an outbox queue with a visible state; it sends on reconnect.
   **Not implemented:** send requires a working SMTP connection.
6. Sent copy: the account's Sent folder gets a copy via IMAP APPEND (or the provider's behavior);
   failure to save the copy is reported separately from send success.
7. HTML generation is a safe subset: no script, no remote content, no tracking; plain-text
   alternative included.
8. Large attachments warn; the total size is shown; the server's `SIZE` limit is respected.

## States

`editing → queued → sending → sent | failed | draft`

## Errors

- Auth failure: no retry loop; ask for the secret again; no secret in logs.
- Recipient refused: show the server's reply (redacted) and keep the draft.
- Connection lost: queue and retry with backoff; never duplicate silently.
- Message too large: say the limit and offer removal/compression.
- Sent-copy failure: "sent, but the copy was not saved" with a retry.

## Acceptance

- [ ] Mailpit: send plain/HTML/attachment; inspect headers, encoding, and body.
- [ ] GreenMail/Dovecot: SMTP AUTH + STARTTLS; Sent APPEND.
- [ ] Offline: queue, reconnect, exactly one send.
- [ ] Crash during compose: draft recovered.
- [ ] Header injection: CRLF in To/Subject rejected.
- [ ] Large attachment: warning and server limit.
- [ ] Screenshots: compose empty/filled/error, light/dark, zh/en.

## Clean-room notes

- Original composer UI and strings; no reference-client templates or assets.
- HTML output is our safe subset; never copy another client's markup.

## Open questions for study

- How the reference client handles "send later", receipts, and priority.
- How it reports partial success (sent vs copy saved).
- What it does when the server has no Sent folder.
