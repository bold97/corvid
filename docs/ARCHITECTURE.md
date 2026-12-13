# Architecture

## Goals

- A native, cross-platform desktop mail client: Windows, macOS, Linux.
- Local-first: mail lives on the user's disk; no telemetry, no cloud service.
- Safe by default: hostile mail cannot script the client or escape a folder.
- Agent-friendly: small crates, explicit specs, deterministic lab tests, evidence-based review.

## Crates

| Crate | Role |
|---|---|
| `crates/core-mail` | Accounts, IMAP/POP3/SMTP, MIME parse/generate |
| `crates/core-store` | SQLite metadata + EML/Maildir bodies; atomic writes; import/export |
| `crates/core-search` | Full-text index (the first FTS5 index lives in `core-store`; richer ranking/highlighting later) |
| `crates/core-rules` | Filters: match, action, order, loop prevention |
| `crates/core-security` | HTML sanitizer, attachment policy, TLS/injection guards |
| `crates/core-secrets` | Password storage: OS keychain (Windows/macOS native; Linux keyutils + Secret Service) and an in-memory test store |
| `crates/ui` | egui shell: window, folders, list, reader, composer, dialogs |
| `apps/corvid-gpui` | GPUI 0.3 native shell: folders, list, reader, theme; standalone workspace |
| `apps/corvid-tauri` | Tauri 2 host + static web UI; standalone workspace |

Dependencies point inward: the shells call the core crates; core crates never depend on a UI
toolkit.

## Data flow

```
UI action
  → core-mail (protocol command / MIME)
  → core-store (atomic write, index update)
  → core-search (incremental index)
  → UI event (refresh list / reader)
```

Incoming mail:

```
IMAP/POP3 fetch
  → core-mail MIME parse + core-security sanitize/attachment policy
  → core-store write EML + metadata
  → core-search index
  → core-rules evaluate
  → UI notify
```

Outgoing mail:

```
composer
  → core-mail MIME generate (safe HTML)
  → core-store save draft/sent copy
  → core-mail SMTP send (STARTTLS/TLS, AUTH)
  → core-store mark sent / retry queue
```

## Storage

SQLite holds metadata and the search index; message bodies and attachments are EML/Maildir files.

Suggested tables:

- `accounts(id, address, display_name, incoming_kind, incoming_host, incoming_port, incoming_tls,
  outgoing_kind, outgoing_host, outgoing_port, outgoing_tls, auth_kind, created_at)`
- `folders(id, account_id, name, delimiter, role)`
- `folder_sync(folder_id, uidvalidity, uidnext, last_uid, last_sync_at, highest_modseq)`
- `messages(id, account_id, folder_id, uid, message_id, subject, from_json, to_json, date,
  size, flags, eml_path, thread_id, search_text)`
- `attachments(id, message_id, name, mime, size, path, content_id)`
- `rules(id, account_id, position, enabled, match_json, action_json)`
- `contacts(id, account_id, vcard_path, display_name, email_json)`

Rules:

- Write EML first to a temp file, fsync, rename into place, then update SQLite in a transaction.
- A crash leaves either the old state or the new state, never a half-written "finished" file.
- The EML path is derived from a content hash or a stable id; never from an untrusted file name.
- The index is rebuildable from the EML store; a stale index never loses mail.
- Search uses an FTS5 external-content table over subject/body with a trigram tokenizer (CJK
  works without a dictionary), maintained by insert/delete/update triggers. A store created
  before the index is rebuilt once. Queries are literal phrases, ranked by BM25; fewer than three
  characters (or punctuation-only) use an escaped LIKE scan.

## Sync engine

- Per account: one scheduler, one connection pool, per-folder state.
- IMAP: `CAPABILITY`, `LOGIN`/`AUTHENTICATE`, `SELECT`, `FETCH`, `IDLE`, `STORE`, `EXPUNGE`;
  `UIDVALIDITY`, `UIDNEXT`, and `HIGHESTMODSEQ` are persisted; `CONDSTORE` limits flag refreshes
  to `CHANGEDSINCE`, `QRESYNC` delivers `VANISHED` UIDs, and a changed `UIDVALIDITY` forces a full
  resync.
- Offline: queue outgoing mail and flag changes; replay on reconnect; idempotent operations.
- Conflicts: server wins for flags; local unsent drafts are never dropped silently.
- Rate limits/backoff: per-host; respect `NO`/`BYE`/`UNAVAILABLE`; no busy loop.

### Implemented (M2 slice)

- `ImapClient` supports implicit TLS and STARTTLS (rustls + webpki-roots), AUTHENTICATE
  PLAIN/XOAUTH2, LOGIN, UID SEARCH ALL, one-UID and batched FETCH with length-delimited literal
  parsing (flags, size, raw RFC 822), `ENABLE`, `SELECT (CONDSTORE)`, `SELECT (QRESYNC ...)`, and
  `CHANGEDSINCE` flag fetches.
- `SmtpClient` supports AUTH XOAUTH2 too. Both XOAUTH2 implementations use the SASL continuation
  form, abort a server error challenge with an empty line, and never put the access token in an
  error message.
- Sync, watch, flag updates, and send accept a `core-store::Credential`: a password selects
  LOGIN/AUTH PLAIN, an `OAuthBearer` token selects XOAUTH2 on IMAP and SMTP. Password-only entry
  points delegate to `*_with` variants.
- The account dialog selects Password or OAuth2. OAuth2 keeps the token endpoint/client ID/scope
  in `account_settings` and the refresh token/client secret in the OS keychain. Workers refresh
  the access token before connecting and persist a rotated refresh token; SQLite never holds a
  token. The browser authorization flow is still pending, so the refresh token is pasted in.
- The authorization-code flow is implemented: `Pkce` (ring verifier, S256 challenge),
  `authorization_url` (loopback redirect enforced, state and scope included), and `exchange_code`.
  The account UI opens the system browser, listens on an ephemeral loopback port (non-blocking,
  five-minute timeout), ignores state-mismatched requests, exchanges the code, and saves the
  refresh token to the keychain. `revoke_token` (RFC 7009) backs **Revoke & forget tokens**,
  which removes the keychain entries after a successful provider call. Device-code flow is still
  pending.
- `core-mail::oauth2::refresh_access_token` performs the refresh-token grant with a small,
  purpose-built HTTP/1.1 client: HTTPS required (loopback HTTP for tests), no redirects, fixed
  headers, bounded response, chunked or `Content-Length` bodies. It returns the new access token,
  any rotated refresh token, and expiry. The authorization-code/device-code flow, keychain
  storage, and account UI are the remaining OAuth2 work.
- `core-store::sync::sync_account` reads the saved IMAP settings, connects with TLS/STARTTLS, logs
  in, and calls `sync_folder`.
- `sync_folder` keeps per-folder state in `folder_sync` (`UIDVALIDITY`, `UIDNEXT`, `last_uid`,
  `highest_modseq`). The first sync searches all UIDs; later syncs use `UID SEARCH UID
  <last+1>:*`. A changed `UIDVALIDITY` resets the cursor and does a full resync. A run takes the
  oldest new UIDs first, up to `limit`, so the cursor advances without skipping; a failed fetch
  keeps the cursor at the start for a retry. With CONDSTORE, existing flags are refreshed with
  `UID FETCH 1:* (UID FLAGS) (CHANGEDSINCE <modseq>)`; with QRESYNC, the `SELECT` response itself
  carries changed flags and `VANISHED` UIDs, so no full flag scan is needed (an oversized
  VANISHED range falls back to comparing the server UID list). The reader toggles
  `\Seen`/`\Flagged` with `UID STORE +FLAGS.SILENT` / `-FLAGS.SILENT` (separate commands,
  validated atoms) on a fresh connection; the UI updates the row first and reverts it if the
  server refuses. Without a saved password the toggle is local only.
- The egui **Add account & sync** dialog saves the account and IMAP settings, then runs
  `sync_account` or `watch_account_until` in a background thread; the UI polls progress and
  refreshes. A watch runs until the toolbar's **Stop watching** button sets its stop flag; a
  progress message is sent after the initial sync and after every event. **Remember password**
  stores the secret through `corvid-core-secrets`; an empty password field loads a saved one.
- `SmtpClient` supports implicit TLS and STARTTLS, AUTH PLAIN/LOGIN, MAIL/RCPT/DATA, and
  dot-stuffing.
- SMTP settings live beside the IMAP settings in `account_settings` (existing stores gain the
  columns with `ALTER TABLE`). `core-store::send::send_and_save` connects, EHLOs (STARTTLS already
  does after the upgrade), authenticates when a username is set, sends, and imports the accepted
  bytes into Sent; a failed send writes no Sent copy. The compose window runs it in a background
  thread; an empty SMTP username means no AUTH, for a local relay or the Mailpit lab.
- `ImapClient::fetch_messages` batches a comma-separated UID set into one `UID FETCH` and parses
  multiple literal bodies. `sync_folder` fetches 20 UIDs per batch; a failed batch is retried one
  UID at a time, so a single malformed response does not lose the chunk and the cursor behavior
  stays per-UID.
- `ImapClient::idle` waits for one `EXISTS`/`EXPUNGE`/`FETCH` event, skips `* OK Still here`,
  sends `DONE`, and returns `IdleEvent`.
- `ImapClient::idle_until` keeps IDLE open across one-second read timeouts and checks a stop
  flag on each tick, so a long-lived watch stays responsive without a busy loop. It returns
  `IdleEvent::Cancelled` after leaving IDLE when the flag is set.
- Deleting a message soft-deletes the local row (`deleted_at`; list, search, and reader hide it)
  and marks the server copy `\Deleted` with `UID STORE` when possible; `EXPUNGE` is deliberately
  not sent, so the delete is reversible on the server and cannot remove other clients' messages.
  **Undo delete** restores the row and removes `\Deleted`; File → **Empty deleted messages...**
  permanently purges hidden rows for the account.
- Moving a message prefers the MOVE extension; the fallback is COPY, `\Deleted`, and
  `UID EXPUNGE` only with UIDPLUS (never a mailbox-wide EXPUNGE). The local source row is deleted
  after a successful move and the destination fetches it on its next sync.
- `sync_all_folders` reuses one connection across local folders (50 messages each), counts a
  failed mailbox and continues, and returns aggregate totals for the status line.
- Folder listing creates local rows from the server's LIST output. Roles come from special-use
  attributes (`\Sent`, `\Drafts`, ...), with a name fallback, and `\Noselect` entries are
  skipped; per-folder sync reuses `sync_folder`. Message deduplication is per account + folder,
  so the same Message-ID in INBOX and Archive is two rows with independent UIDs/flags.
- Rules are evaluated once per fetched message before import (first enabled match wins). A
  matching rule can choose the target folder (created on demand) and add `\Seen`/`\Flagged` to
  the server flags. Because evaluation happens once and never on its own output, a rule cannot
  loop; a moved message keeps its UID in the target local folder.
- `core-store::sync::watch_folder_until` does the initial sync, then waits on `idle_until` and
  re-syncs after each event until stopped (or an optional `max_events` cap). It reports
  accumulated progress after the initial sync and every event; `watch_account_until` wraps
  connect/login/logout.
- EXPUNGE handling: after an `EXPUNGE` event the update syncs, then asks for every server UID
  and deletes local rows whose UID is gone (`Store::retain_server_uids`, in a transaction).
  Messages without a UID (local drafts, imported EML) are never touched, and pruning is skipped
  after a UIDVALIDITY resync or a failed fetch, where the local UID set is not trustworthy.
- QRESYNC/CONDSTORE: `sync_folder` records `HIGHESTMODSEQ` from a CONDSTORE SELECT. On the next
  run it enables QRESYNC and selects from the saved `(UIDVALIDITY, modseq)`, applying `VANISHED`
  deletions and changed flags from the SELECT response; `SyncReport::qresync` reports which path
  ran. Servers without QRESYNC use CONDSTORE `CHANGEDSINCE` for flags; without CONDSTORE, a full
  flags refresh. The real Dovecot lab asserts a QRESYNC SELECT succeeds.
- Remaining: device-code flow, re-auth prompt, POP3.

## GPUI frontend

`apps/corvid-gpui` is a standalone Cargo workspace using GPUI Kit 0.13 (GPUI 0.3.16) and the
X11/Wayland (or native Windows/macOS) platform backends.

- GPUI is presentation only. It opens the same `Store`, parses EML with `corvid-core-mail`, runs
  `corvid-core-security::sanitize_html`, and renders plain text. Raw HTML never enters the view.
- Folder/list/read state and read/unread, flag, and soft-delete mutations go through
  `corvid-core-store`. A first-run synthetic mailbox is imported through the normal MIME parser,
  so the demo exercises real storage.
- Default light palette with a runtime dark toggle; CJK text uses the platform's system font
  (Noto Sans CJK on Linux, PingFang SC on macOS, Microsoft YaHei UI on Windows).
- FTS search uses `Store::search_messages` and keeps the active query until the user clears it or
  switches folders. Opening a search result marks it read without dropping the result list.
- Account settings edit the account address/display name and the IMAP/SMTP host, port, security,
  and username. The password is written to the OS keychain; it never enters SQLite or the status
  line. TLS certificate verification stays on, and plaintext is refused unless both endpoints
  are loopback.
- Sync and watch run in worker threads with their own `Store` connection. The UI drains a channel
  on the GPUI executor, so a slow server never blocks painting. One-shot sync imports the selected
  folder; watch runs `watch_account_until` and refreshes the list after each IDLE event. Secrets
  are read on the UI thread immediately before the worker starts and are held only in memory.
- Compose builds an `OutgoingMessage` with the shared MIME generator, saves drafts into the Drafts
  folder, and sends through `core-store::send::send_and_save` with a bare SMTP envelope sender.
  Reply/forward prefill the same form. Attachment bytes are read only when the user asks to save
  one; the platform path picker chooses a destination and `core-security` enforces the filename
  policy (with a Downloads fallback when no desktop portal exists).
- `tools/dev/screenshot-gpui.sh` captures light and dark screenshots under Xvfb with software
  Vulkan; `.github/workflows/gpui.yml` builds the app on Ubuntu, Windows, and macOS. Release CI
  packages a Linux tarball, Windows zip, and macOS `.app` zip.
- Not wired yet: OAuth2, compose attachments, server-side flag updates, server folder discovery
  beyond seeded/local rows, keyboard shortcuts, and signed installers.

## Tauri frontend

`apps/corvid-tauri` is a separate Cargo workspace so the egui workspace keeps building on hosts
without WebKitGTK. It contains a Tauri 2 host (`src/main.rs`), a static frontend
(`frontend/index.html`, `app.css`, `app.js`), and capability/config files.

- The web UI is presentation only. It calls `#[tauri::command]` functions; those lock the same
  `Store` and parse EML with the same crates as the egui shell.
- Commands return DTOs (accounts, folders with counts, message summaries, sanitized read view,
  attachment metadata, new flags). Passwords and OAuth tokens never enter the webview.
- The read view sends plain text plus sanitized links, not raw HTML. The CSP allows only local
  scripts/styles/images; there is no remote content.
- Current commands: bootstrap, account folders, folder messages, search, read, read/unread, star,
  soft delete, save draft. IMAP sync/watch, SMTP send, attachment save, settings, and packaging
  remain.
- The frontend defaults to the light theme and has a dark toggle; it is intentionally a dense
  list → full-message shell, unlike the egui three-pane layout.

## Security and TLS

- rustls + webpki-roots; certificate verification is always on.
- A per-address connect timeout, so an unreachable provider fails fast instead of hanging.
- Plaintext is allowed only for loopback tests; a remote plaintext connection is refused.
- AUTH requires TLS (or a loopback test connection); no credentials on a remote plaintext link.
- Passwords, OAuth2 refresh tokens, and client secrets may be stored in the OS keychain via
  `core-secrets`; never in SQLite, logs, or the repository. Sending with SMTP AUTH reads that
  saved password; without a saved one, Send asks the user to enable **Remember password**. OAuth2
  access tokens exist only in worker memory; a rotated refresh token is written back to the
  keychain. On Linux, keyutils is the session cache and the Secret Service (GNOME Keyring,
  KWallet) provides persistence across reboots; a headless session without a provider cannot
  save credentials.
- The ring provider is used for now (classical TLS 1.2/1.3; no post-quantum). AWS-LC/PQ is a
  follow-up because it needs cmake in the build environment.
- STARTTLS refuses to continue if plaintext bytes were buffered after the 220/OK response.
- CR/LF is rejected in SMTP envelopes and IMAP commands; FETCH literals are length-delimited, so
  message bytes cannot be mistaken for protocol lines.
- Saving an attachment treats the MIME name as hostile: only the last path component survives,
  control and Windows-reserved characters are replaced, device names are prefixed, and long names
  keep their extension. Files use `create_new` (an existing file or symlink is never followed or
  overwritten; collisions get a numeric suffix) and mode 0600 on Unix.

## MIME

- Parse: headers (RFC 5322), encoded words (RFC 2047), multipart, base64/quoted-printable, GBK/
  GB18030, broken boundaries, huge headers, nested `message/rfc822`.
- Generate: plain text and a safe HTML subset; correct `Content-Type`, `Content-Transfer-Encoding`,
  `Content-Disposition`; no script, no remote content. Attachments are base64 `multipart/mixed`
  parts; the content type comes from a small extension map, non-ASCII names use RFC 2231
  (`filename*0*`), and names/types are validated against header injection. The composer caps each
  file at 10 MiB and the total at 25 MiB.
- Fuzz the parser; keep a corpus of real-world malformed messages (synthetic or openly licensed).

## UI (egui)

- One window, three regions: a mailbox sidebar with a primary Compose action, a message list with
  sender/subject/snippet/date rows and a row flag control, and a resizable reading pane. A top bar
  holds the menus, global search, and the active account; list-local actions live above the list.
- Compose is a resizable egui window anchored bottom-right (plain text first; a safe rich-text
  toolbar later). It can be closed and reopened; fields stay in memory meanwhile.
- The UI has an active account, selected by clicking it in the accounts pane. Compose, send,
  signatures, rules, the account dialog, and folder operations use it; Reply uses the message's
  own account. Refresh keeps the selected account/folder consistent.
- Reply, reply-all, and forward prefill the composer from the reading pane. Reply-all filters the
  account's own address and deduplicates by email while keeping Cc; forward includes a header
  block and the original attachments. Quotes are plain text, capped at 64k characters. A stored
  plain-text signature (per account, in `account_settings`) starts new messages and sits above
  the quote in replies and forwards.
- A shortcut subset is active only when no text field has focus: `j`/`k` (older/newer), `o` or
  Enter (open the first message), `c` (compose), `r` (reply), `f` (forward), `/` (search focus),
  `?` (shortcut list). Full keyboard coverage and explicit focus order remain future work.
- `tools/dev/screenshot.sh --matrix` captures the main window at 100/125/150/200% DPI in light and
  dark (Xvfb + `WINIT_X11_SCALE_FACTOR`), plus the composer at 100% in both themes. The zh/en
  locale matrix is still pending; theme can also be switched at runtime by View → Theme.
- i18n: all user-visible strings through one module; zh-Hans and en first.

### HTML mail

egui has no HTML/CSS engine. Do not write one.

- **MVP (implemented):** `core-security::sanitize_html` runs `ammonia` with a tag/attribute
  allowlist and `http`/`https`/`mailto` URL schemes. Scripts, event handlers, forms, frames,
  media, and images are removed; remote/embedded content is reported. The reader shows extracted
  plain text and a non-clickable, copyable link list. Inline images and "open in browser" are
  later; an explicit open action will never load HTML into a privileged context.
- **Later:** a sandboxed webview in a separate process or window, with a CSP, no scripts, no
  forms, no remote content by default. The webview never shares the app's process or credentials.
- **Never:** load message HTML into the main egui process with network access, or let it run
  scripts.

## Cross-platform

- `crates/ui/src/platform/win32.rs`: Windows-only calls (WebView2, tray, notifications, keychain).
- `macos.rs`: WKWebView, dock/tray, notifications, Keychain.
- `linux.rs`: WebKitGTK (later), tray, notifications, Secret Service.
- The rest of the workspace is safe Rust (`unsafe_code = "deny"`).
- A feature works on every system, or says why it cannot (`cfg` with a comment).
- CI builds and tests Windows, macOS, and Linux.

## Test lab

- `tools/lab/docker-compose.yml`: Mailpit (SMTP capture) + GreenMail (IMAP/POP3/SMTP).
- `tools/lab/start-dovecot.sh`: rootless real Dovecot 2.4 for environments where Docker pulls
  fail (apt packages + proot). The ignored `lab_imap` test verifies LIST/sync/flags/incremental
  resync against it.
- Fixtures: EML/MBOX/ICS/vCard; synthetic or openly licensed; never real personal mail.
- Fault injection: slow/partial responses, disconnects, TLS errors, rate limits, malformed MIME.
- Performance: generate 10k/100k message mailboxes; measure sync, search, open, memory.

## Dependencies to add, phase by phase

Do not add all at once; review each.

- M1: `rusqlite` (bundled), `mail-parser`, `encoding_rs`, `chardetng`.
- M2: `tokio`, `rustls`, `imap`/custom protocol layer, `lettre`.
- M3–M4: `eframe`/`egui` (already), `gpui-kit` 0.13 for the native shell, `ammonia` (HTML sanitizer),
  `keyring`.
- M5: `jieba-rs` or FTS5 trigram, `vcard`.
- M7: `cargo-fuzz`, `cargo-deny`, `cargo-audit`.
