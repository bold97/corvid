# Behavior: ACC-001 — Add an IMAP account

Status: draft (study needed)
Standards: RFC 3501, RFC 9051, RFC 8314 (TLS), provider OAuth2 docs
Study evidence: `study/acc-001/` (private)

## Goal

A user can add an IMAP account with a password, app password, or OAuth2, and see the account's
folders after a successful sync.

## Observable behavior

1. The account dialog asks for: email address, display name, secret (password/app password) or
   "Sign in with provider", server/port/security, authentication method.
2. Auto-config tries, in order: provider-specific config, SRV records, common host names. Each
   attempt has a timeout and a visible state; the user can always enter settings by hand.
3. TLS is required by default. Implicit TLS and STARTTLS are supported. A certificate failure
   shows the reason; shipping builds have no "continue anyway".
4. On success, the account appears in the folder tree and the inbox starts syncing.
5. Multiple accounts coexist; one is the default composer account; removing an account does not
   delete its local mail without an explicit choice.

## States

`idle → probing → authenticating → syncing → ready | failed`

## Errors

- Wrong password/app password: clear error, no retry loop, no secret in logs.
- OAuth cancelled/expired: clear error and a "sign in again" path.
- TLS/certificate failure: reason + no plaintext fallback.
- DNS/connection failure: retry/backoff, offline state.
- Unsupported auth: say what the server offered and what Corvid supports.

## Acceptance

- [ ] GreenMail/Dovecot: add account, list folders, sync inbox.
- [ ] Gmail OAuth2 (dedicated test account): sign-in, refresh, logout.
- [ ] Wrong password: error, no retry loop, no secret in logs.
- [ ] Invalid TLS: error, no plaintext fallback.
- [ ] Password/token stored in the OS keychain only.
- [ ] Screenshots: dialog empty/error/success, light/dark, zh/en, 100/125/150/200% DPI.

## Clean-room notes

- Original strings and icons; no reference-client text/assets.
- Behavior learned from public docs and black-box UI observation.

## Open questions for study

- Auto-config order and timeout per attempt.
- OAuth redirect method per provider (loopback vs custom scheme).
- How the account list presents default/alias/disabled accounts.
