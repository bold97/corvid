# Roadmap

Status: ✅ done · 🔄 being built · 📋 planned · 🔍 looking into it

## M0 — Clean-room setup and specs

- 🔄 Study workspace, evidence log, and spec template exist.
- 🔄 First 10 behavior specs drafted; study evidence still to fill.
- 🔄 Legal/branding review checklist drafted (`docs/LEGAL-REVIEW.md`); fresh-context public-tree AI audit CLEAN WITH NOTES (`docs/CLEANROOM-AUDIT.md`); human clean-room audit, trademark search, license audit, and lawyer sign-off pending.
- ✅ Local mail lab: Mailpit (SMTP) and a rootless real Dovecot (IMAP) run; GreenMail via Docker remains optional.

## M1 — Core MIME and storage

- ✅ EML parse and generation (RFC 2047, GBK/GB18030, nested multipart; plain + multipart/alternative, header-injection guard).
- ✅ SQLite schema for accounts, folders, messages, flags, attachments.
- 🔄 Atomic EML writes; crash-recovery test next (replace/cleanup test passes).
- 🔄 Deterministic generated malformed-MIME test (300 documents) passes; a coverage-guided fuzz corpus is still pending.

## M2 — IMAP and SMTP

- ✅ IMAP client: greeting, CAPABILITY, LOGIN/AUTHENTICATE PLAIN, LIST, SELECT, UID SEARCH, UID FETCH, LOGOUT; implicit TLS and STARTTLS; IDLE/incremental sync next.
- ✅ SMTP client: EHLO, AUTH PLAIN/LOGIN, MAIL/RCPT/DATA, dot-stuffing; implicit TLS and STARTTLS.
- ✅ Folder listing and SELECT metadata (EXISTS/UIDVALIDITY/UIDNEXT/HIGHESTMODSEQ); flags parsed from FETCH; CONDSTORE and QRESYNC.
- ✅ `core-store::sync::sync_folder` fetches EML and imports it into the store; `sync_account` adds saved settings + LOGIN; fake-IMAP sync test passes.
- ✅ UI "Add account & sync": account form, IMAP host/port/TLS choice, app password, background sync thread, refresh.
- ✅ Real TLS handshakes against Gmail (IMAPS 993, SMTPS 465, SMTP STARTTLS 587) pass.
- ✅ Per-address connect timeout, so an unreachable provider fails fast.
- ✅ Incremental sync: `folder_sync` (UIDVALIDITY/UIDNEXT/last_uid/highest_modseq), `UID SEARCH UID <last+1>:*`, oldest-first limit, UIDVALIDITY resync.
- ✅ Flags: stored for new messages and refreshed for existing messages (`UID FETCH 1:* (UID FLAGS)`); UI shows the flag count.
- ✅ Read/flagged toggles: list markers and bold unread; reader buttons update the store optimistically and send `UID STORE ±FLAGS.SILENT` in the background, reverting the local change if the server refuses. Without a saved password the toggle stays local with a clear status.
- ✅ IMAP IDLE primitive + bounded watch loop (`watch_folder`/`watch_account`): initial sync, IDLE event, sync again, max events/timeouts.
- ✅ Long-lived watch: `idle_until` polls a stop flag about once a second; `watch_folder_until`/`watch_account_until` run until stopped and report progress after the initial sync and every event.
- ✅ UI "Watch INBOX (until stopped)": streams progress and a **Stop watching** toolbar button ends the worker promptly.
- ✅ EXPUNGE handling: an expunge event resyncs, then deletes local messages whose UID the server no longer lists (transactional; local drafts without a UID are kept; skipped after a resync or failed fetch).
- ✅ CONDSTORE/QRESYNC: `folder_sync.highest_modseq` persists the mod-sequence; the next sync enables QRESYNC and selects from `(UIDVALIDITY, modseq)`, applying `VANISHED` deletions and changed flags from the SELECT response. Without QRESYNC, CONDSTORE `CHANGEDSINCE` limits the flag fetch; oversized VANISHED ranges fall back to a UID-list compare. `SyncReport::qresync` reports the path. Fake-server tests cover vanished/changed flags and the real Dovecot lab asserts QRESYNC is accepted.
- ✅ Folder sync: **Refresh folders** lists the server's mailboxes and creates local rows; roles come from special-use attributes (`\Sent`, `\Drafts`, `\Trash`, `\Junk`, `\Archive`, `\All`, `\Flagged`, `\Inbox`) with a name fallback; `\Noselect` mailboxes are skipped. **Sync folder** fetches the selected mailbox (INBOX maps to `INBOX`). Deduplication is per folder, so the same Message-ID can live in INBOX and Archive as separate rows.
- ✅ Delete/undo: confirmation soft-deletes the local message (`deleted_at` hides it from lists, search, and the reader) and marks the server copy `\Deleted` with `UID STORE`; no `EXPUNGE`. **Undo delete** restores the row and removes `\Deleted`; File → **Empty deleted messages...** permanently purges hidden rows for the selected account. Automatic Trash cleanup is pending.
- ✅ Move: **Move...** picks another folder and uses IMAP `UID MOVE` when advertised, otherwise `UID COPY` + `+FLAGS.SILENT (\Deleted)` + `UID EXPUNGE` with UIDPLUS (never a plain EXPUNGE). The local source row is removed after success; the destination fetches the message on its next sync.
- ✅ Sync all folders: one connection syncs every local folder (50 messages each), isolates a failed folder without aborting the pass, and reports folders/fetched/imported/filed totals.
- ✅ Multi-account selection: clicking an account switches the active identity; compose, reply (uses the message's account), signature, rules, folder actions, and sending follow the selection; the folder list stays scoped to the selected account.
- ✅ Remove account: File → **Remove current account...** confirms; deletes the account's rows by cascade, removes EML files no other account references, and clears its keychain entries (best effort). Server mail is untouched; running sync/watch/send/flag/delete/move work must stop first.
- ✅ Batched FETCH: `ImapClient::fetch_messages(&[u32])` sends one comma-separated `UID FETCH`; the sync loop fetches 20 messages per batch and falls back to one-by-one fetches when a batch fails. Fake servers cover a two-message batch, the comma-set labs, and the fallback path.
- ✅ Send: per-account SMTP settings (host/port/TLS, optional username for no-AUTH local relays), background send through `core-store::send::send_and_save`, and a local Sent copy written only after the server accepts the message. Verified against Mailpit.
- ✅ Password keychain: `corvid-core-secrets` (`KeyringSecretStore` on Windows/macOS; Linux uses a keyutils session cache backed by the Secret Service for reboot persistence; `MemorySecretStore` for tests); UI "Remember password". The ignored keyring test passes against an unlocked GNOME Keyring.
- ✅ XOAUTH2 SASL primitives: IMAP `AUTHENTICATE XOAUTH2` and SMTP `AUTH XOAUTH2` (continuation form, error-challenge abort, token kept out of errors), with fake-server success and failure tests.
- ✅ OAuth2 refresh-token client: `core-mail::oauth2` POSTs the form over HTTPS (loopback HTTP only for tests), follows no redirects, bounds the response, parses JSON/chunked replies, and keeps tokens out of errors; fake-server tests cover success, chunking, provider errors, redirects, and endpoint policy.
- ✅ OAuth2 plumbing in sync/send: `Credential::{Password, OAuthBearer}`; `sync_account_with`, `watch_account_until_with`, `update_flags_with`, and `send_and_save_with` choose LOGIN/AUTH PLAIN or XOAUTH2; fake IMAP and SMTP servers verify the Bearer path.
- ✅ OAuth2 account storage/UI: `auth_kind`, token endpoint, client ID, and scope in `account_settings` (migrated); refresh token and optional client secret in the OS keychain; the account dialog accepts a pasted refresh token; workers refresh the access token, persist a rotated refresh token, and never write tokens to SQLite.
- ✅ OAuth2 PKCE primitives: S256 verifier/challenge from `ring`, authorization-URL builder (loopback redirect enforced, existing query preserved), and the authorization-code exchange; RFC 7636 vector and local-server tests pass.
- ✅ Browser authorization: the account dialog stores an authorization endpoint, opens the system browser (`xdg-open`/`open`/`start`), listens on a loopback port, validates `state`, exchanges the code, and saves the refresh token to the keychain; a unit test drives the callback listener.
- ✅ Token revocation: `core-mail::oauth2::revoke_token` implements RFC 7009; the account dialog's **Revoke & forget tokens** calls the provider (when a revocation endpoint is configured) and then removes the refresh token and client secret from the keychain; without an endpoint it forgets locally.
- 📋 Device-code flow and a re-auth prompt.
- ✅ Mailpit SMTP lab passes. Real Dovecot 2.4.2 IMAP lab passes over loopback: `tools/lab/start-dovecot.sh` (rootless, apt packages + proot) plus the ignored `lab_imap` test cover LIST, sync, `UID STORE \Seen`, incremental resync, and a QRESYNC SELECT. GreenMail/Docker remains an optional path.
- 📋 Device-code flow; re-auth prompt; POP3.

## M3 — egui shell

- ✅ Shell wired to `core-store`: sidebar with a primary Compose action plus accounts/folders, a top search bar, list rows with sender/subject/snippet/date and a flag control, and a reader action header.
- ✅ Add account & sync dialog (TLS choice, app password, background sync).
- ✅ Menu bar, list toolbar, status bar; shortcut subset `j`/`k`, `o`/Enter, `c`, `r`, `f`, `/`, `?` active when no text field is focused.
- ✅ Composer: resizable panel anchored bottom-right; fields stay in memory when closed.
- 🔄 Empty/error states; loading/offline next; full keyboard coverage and focus order.
- ✅ `tools/dev/screenshot.sh --matrix` captures the main window at 100/125/150/200% DPI in light and dark, plus the composer at 100%; the zh/en locale pass is pending.

## M3b — Tauri + web frontend

- 🔄 Tauri 2 host (`apps/corvid-tauri`) with a static web UI: light default, dark toggle, sidebar, list → full-message reader, search, and a docked composer.
- ✅ Rust commands: bootstrap/accounts/folders, folder messages, FTS search, read (sanitized text and links), read/unread, star, soft delete, and save draft.
- 📋 IMAP sync/watch, SMTP send, attachment save, account/settings management, and packaging in the Tauri shell.
- 📋 Screenshot matrix for the web UI at 100/125/150/200% DPI, light/dark, zh/en.

## M3c — GPUI native frontend

- ✅ GPUI Kit 0.13 native app (`apps/corvid-gpui`) over the shared mail core: light-default
  sidebar/list/reader, date groups, dark toggle, read/unread, star, soft delete, and reload.
- ✅ First-run synthetic demo imported through the real MIME parser and SQLite store; HTML is
  sanitized to plain text.
- ✅ FTS search, account settings with keychain password, one-shot IMAP sync and IDLE watch with
  live refresh, plain-text compose/reply/forward, SMTP send with a Sent copy, drafts, and
  attachment saving with a Downloads fallback.
- ✅ X11/Wayland backends; CI builds and tests on Linux, Windows, and macOS; light/dark screenshots
  under Xvfb + lavapipe; release CI packages Linux/Windows/macOS GPUI archives.
- 📋 OAuth2 in the GPUI shell, compose attachments, server-side flag updates, server folder
  discovery, keyboard navigation, and a DPI/locale screenshot matrix.
- 📋 Make GPUI a required branch-protection check after the first green PR.

## M4 — Read, compose, attachments

- ✅ HTML mail: `ammonia` allowlist sanitization (no scripts/forms/frames/media), http/https/mailto links only, remote content reported and stripped; sanitized text and a non-clickable link list rendered in the reader.
- 🔄 Sanitizer attack corpus (22 payloads) and a deterministic generated-markup fuzz pass; coverage-guided `cargo-fuzz` and richer rendering (emphasis, lists) in egui remain.
- ✅ Compose window builds a real EML, saves drafts, and sends through SMTP with a Sent copy.
- ✅ Attachments: `multipart/mixed` with base64 parts, extension-based content type, RFC 2231 names for non-ASCII files, header-injection checks, and a UI path list capped at 10 MiB per file / 25 MiB total.
- ✅ Save attachments: the reader shows a target folder and a Save button per attachment; `core-security` sanitizes the MIME name and never overwrites.
- ✅ Reply, Reply all (own address filtered, recipients deduplicated, Cc preserved), and Forward (header block plus original attachments) prefill the composer.
- ✅ Signatures: plain text per account (stored in `account_settings`), added to new messages and above reply/forward quotes; reopening the account dialog pre-fills the first account's settings for editing.
- 🔄 HTML generation from a safe subset; no script (compose supports a plain text body first).
- 📋 Later: sandboxed webview for full HTML.

## M5 — Search, rules, contacts

- ✅ FTS5 trigram index over subject and body (CJK substrings without a dictionary), literal-phrase queries, BM25 ranking, LIKE fallback for 1–2 characters, toolbar search, and a one-time rebuild for existing stores.
- 📋 Filters; result highlighting; advanced query syntax.
- ✅ Rules (first version): case-insensitive substring match on From, To/Cc, or Subject; first enabled match wins; actions move to a folder (created on demand) and/or mark read/flagged; enable, disable, and delete in a Rules dialog; evaluated once at fetch time, so no loops.
- 📋 Regex, forward/delete/notify actions, and a retroactive "run on existing mail".
- 📋 vCard contacts, groups, autocomplete, import/export.

## M6 — Import and migration

- 📋 EML/MBOX import; folder structure; duplicates; encoding.
- 📋 Import from a reference client's public export; never parse its private store.
- 📋 Round-trip counts/hashes; migration report.

## M7 — Security hardening

- ✅ Attachment save policy: both path separators stripped, control/Windows-reserved characters neutralized, device names prefixed, long names truncated, collisions suffixed, `create_new` never follows a symlink or overwrites, mode 0600 on Unix.
- ✅ HTML sanitizer: tag/attribute allowlist, safe URL schemes, scripts/event handlers/forms/frames/media removed, remote/embedded content reported; text and link extraction tested.
- 🔄 Sanitizer attack corpus, generated-markup fuzz, and generated malformed-MIME tests pass; coverage-guided fuzzing, a real-world corpus, and tracking-pixel reporting pending.
- 📋 Header/SMTP injection, TLS failure, token storage, archive checks.
- 📋 Fuzzing; dependency audit; SBOM.
- 📋 Threat model and security review.

## M8 — Cross-platform parity

- 🔄 `tools/dev/package-linux.sh` builds a Linux archive with a SHA-256 checksum; Windows/macOS installers, signing, and notarization are pending.
- 📋 Platform modules for tray, notifications, keychain, default client.
- 🔄 CI matrix (Windows/Linux/macOS), a Tauri/WebKit build job, CodeQL, dependency review, OpenSSF Scorecard, cargo-audit, and Dependabot are configured; `main` requires a pull request and the checks. Signing/notarization and the release pipeline remain.

## M9 — Public release

- 🔄 Legal/trademark checklist drafted (`docs/LEGAL-REVIEW.md`); independent clean-room audit and lawyer sign-off pending.
- 🔄 Privacy policy drafted (`docs/PRIVACY.md`); original brand/website and legal review pending; `SECURITY.md` exists.
- 📋 Signed releases, checksums, update channel.
