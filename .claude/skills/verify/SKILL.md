---
name: verify
description: How to verify a change to Corvid for real before it is called done or merged - local mail lab, real providers, cross-platform runs, screenshots, security tests, and cleanup. Use before every commit you call finished, before opening or merging a PR, and in every agent brief ("follow the verify skill").
---

# Verify a change to Corvid

Unit tests are not proof that a mail client works. A change is verified when it ran the way a user
runs it, against a real mail server (local lab or a dedicated test account), on the systems it
touches, and the evidence (commands, logs, screenshots) is in the PR.

## 0. Isolation first

- Work in your own git worktree (`git worktree add <dir> -b <branch> origin/main`), never in a
  checkout someone else is using. Never `git stash` there: the stash list is shared by every
  worktree.
- Use a dedicated data folder and a dedicated test account. Never test against a real personal
  mailbox, a colleague's account, or a production server.
- Test accounts live in environment variables or the OS keychain, never in the repository.
- Outside contributors' code runs only in CI or on an isolated test machine, never on a
  maintainer's own computer.

## 1. Cheap checks (before any push)

```
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
bash tools/dev/guard.sh
cargo deny check        # if installed
cargo audit             # if installed
```

A test that fails now and then is a bug: never rerun it until it passes, never add a sleep or skip
it. Find why, or delete it and say why in the PR.

## 2. Local mail lab

```
docker compose -f tools/lab/docker-compose.yml up -d
```

Then pick what the diff touches:

| The change touches | Run |
|---|---|
| Account setup, IMAP, folders | GreenMail/Dovecot: add account, list folders, first sync, incremental sync, reconnect after a server restart |
| Sending, MIME generation | Mailpit: send from the composer; check the captured message's headers, encoding, attachments, and HTML |
| Reading, MIME parsing | Fixtures: plain, HTML, GBK/GB18030, nested multipart, inline image, malformed, huge header |
| Search | Index a 10k-message mailbox; search Chinese/English, sender, subject, attachment name, date |
| Rules | A match/action/order test; a loop attempt; a catastrophic-regex attempt |
| Storage | Kill the app mid-write; reopen; no partial file is treated as finished |
| Import/export | Round-trip counts, hashes, folder structure, flags, encoding; duplicates |
| IMAP sync into the store | `cargo test -p corvid-core-store --test sync` (fake IMAP -> store); when the lab is up, a real mailbox |
| SMTP lab | `cargo test -p corvid-core-mail --test lab_smtp -- --ignored` (Mailpit on 127.0.0.1:1025) |
| UI, windows, DPI | The app with a dedicated data folder; light/dark; zh/en; 100/125/150/200% DPI; keyboard only |
| Tray, notifications, default client | The platform runner (Windows/macOS/Linux) or a VM; never assume |

Write down what you ran and what you saw: commands, server version, log lines, before and after.

## 3. Real providers (dedicated test accounts only)

TLS handshakes without credentials (safe, read-only):

```
cargo test -p corvid-core-mail --test provider_tls -- --ignored
```

- Gmail: OAuth2 (PKCE), IMAP/SMTP, labels, IDLE.
- Outlook/Microsoft 365: OAuth2, IMAP/SMTP (Graph is a later milestone).
- QQ/163: app password, IMAP/SMTP, Chinese encoding.
- A provider you have no test account for stays under `Not verified:`.

## 4. Security checks

- HTML mail: scripts, forms, remote images, tracking pixels, `javascript:`/`file://` links,
  CSS `url()`, iframes, meta refresh. Every one blocked or sanitized; links confirmed.
- Attachments: `../../evil`, absolute paths, Windows device names, double extensions, zip bombs,
  dangerous types, huge files.
- Protocols: header/SMTP injection (`\r\n` in addresses/subjects), IMAP command injection,
  malformed server responses, TLS failure (no plaintext fallback), rate limits, quota.
- Secrets: password/token only in the OS keychain; no secret in logs, crash reports, or fixtures.
- Fuzz: run the MIME, IMAP response, and HTML sanitizer targets when the diff touches them.

## 5. UI evidence

Every visible change: screenshots at 100/125/150/200% DPI, light and dark, zh and en; empty,
loading, offline, error, and large-list states; keyboard navigation. Put them on the `pr-shots`
branch (`<pr>/<name>.png`) and embed them from `raw.githubusercontent.com`. Neutral test mail
only; no real personal data.

## 6. Say what was and wasn't verified

The PR body ends its verification part with two lines:

```
Verified: <how: local lab / Gmail / Outlook / QQ / Linux VM / macOS runner / tests only>
Not verified: <what wasn't: a provider, an OS, a screen reader, a real site> (or "nothing left")
```

## 7. Three strikes

If the same check fails three rounds in a row, stop: report what you tried, what you saw, and what
you think is wrong, and ask. No fourth blind attempt.

One build folder per worktree: never point two worktrees at the same `CARGO_TARGET_DIR`.

## 8. Clean up

Quit every app and test server you started, close the browsers and windows, stop the Docker lab if
you started it for this task, delete test data, and leave the test machine as you found it.
