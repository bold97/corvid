# Behavior: ERR-001 — Errors and recovery

Status: draft (study needed)
Standards: RFC 3501/5321 response codes; provider error docs
Study evidence: `study/err-001/` (private)

## Goal

Every failure is visible, actionable, and safe: no secret leaks, no retry storm, no lost draft, no
silent data loss.

## Observable behavior

1. Errors have a user-facing summary (what happened), a detail view (redacted server reply), and
   an action (retry, edit settings, sign in again, open the log).
2. Authentication, TLS, DNS, network, quota, rate limit, and server errors are distinct.
3. Retries use bounded exponential backoff with jitter; a user can stop them.
4. A failed operation never leaves a half-written file marked finished; the journal says what to
   resume.
5. Crash reports and logs redact addresses, subjects, bodies, credentials, and tokens.
6. Offline is a state, not an error dialog: the app stays usable and queues work.

## States

`ok → degraded → offline → failed → recovering`

## Errors

- Auth: "sign-in failed" + reason; no retry loop; secret not logged.
- TLS: reason + no "ignore certificate" in shipping builds.
- Rate limit: "server asked to wait" + when; backoff.
- Quota: "mailbox full" + what failed (send vs save copy).
- Corrupt data: skip/quarantine; keep the rest; offer a diagnostic export.

## Acceptance

- [ ] Fault injection: wrong password, expired token, invalid cert, timeout, 429/5xx, partial
      response, disk full, crash mid-write.
- [ ] No secret in logs/crash output (grep the test logs).
- [ ] Retry stops and resumes; no busy loop.
- [ ] Draft survives a crash and a failed send.
- [ ] User-facing strings are original and translatable.
- [ ] Screenshots: error banner, detail dialog, offline state, retry.

## Clean-room notes

- Original error wording; do not copy the reference client's messages.
- Error handling is derived from public standards and behavior, not from its source.

## Open questions for study

- How the reference client distinguishes offline from failure and what it queues.
- Which errors it shows inline vs in a dialog.
- How it exposes server replies without leaking secrets.
