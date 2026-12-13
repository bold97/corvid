# Changelog

Each release's notes come from its section here.

## [Unreleased]

### Added

- Initial clean-room scaffold: workspace, egui shell, agent workflow, specs, local mail lab,
  CI skeleton.
- M1: MIME parsing (`mail-parser` with full legacy-encoding support), a charset fallback
  (`encoding_rs` + `chardetng`), message generation (plain text and `multipart/alternative`,
  RFC 2047 subject encoding, CR/LF header-injection guard), SQLite storage for
  accounts/folders/messages, atomic EML writes, EML import with Message-ID/content-hash
  deduplication, synthetic fixtures, and tests.
- M2 start: loopback SMTP (EHLO, MAIL/RCPT/DATA, dot-stuffing) and IMAP (CAPABILITY, LOGIN,
  LIST, SELECT, LOGOUT) clients, with fake-server tests and a real Mailpit SMTP lab test.
- M2 TLS and sync: implicit TLS and STARTTLS via rustls + webpki-roots; SMTP AUTH PLAIN/LOGIN;
  IMAP AUTHENTICATE PLAIN/LOGIN; UID SEARCH and UID FETCH with literal parsing; flags and size;
  `core-store::sync::sync_folder` imports fetched EML into the store; `sync_account` adds saved
  settings and LOGIN. Fake-IMAP sync test and real Gmail TLS handshake tests (ignored by default).
- M2 UI: File → Add account & sync (IMAP host/port/TLS, username, app password); the sync runs in
  a background thread and refreshes the three-pane view. The password is used for the sync only
  and is not saved.
- A per-address connect timeout; an unreachable provider fails fast instead of hanging.
- M2 incremental sync: per-folder `folder_sync` records `UIDVALIDITY`, `UIDNEXT`, and `last_uid`;
  later syncs use `UID SEARCH UID <last+1>:*`; a changed `UIDVALIDITY` triggers a full resync;
  each run fetches the oldest new messages first so the cursor never skips a UID; flags are stored
  for new messages. The UI status shows fetched/imported/failed and the last UID.
- Flags refresh: each sync reads `(UID, FLAGS)` for the mailbox and updates existing messages
  (best effort; a server that refuses the flags-only FETCH does not fail the sync). The UI status
  shows the flag count.
- M2 IDLE primitive: `ImapClient::idle` waits for one `EXISTS`/`EXPUNGE`/`FETCH` event, skips
  `* OK Still here` keepalives, sends `DONE`, and returns `IdleEvent`.
- M2 IDLE watch loop: `watch_folder` does the initial sync, waits on `idle()`, and syncs again
  after each event; `watch_account` wraps connect/login/logout; `max_events` bounds events and
  timeouts. Expunges trigger a resync but do not delete local messages yet.
- UI: the account dialog can watch INBOX for up to 10 IDLE events (`watch_account` in the
  background); when it ends, the status shows events/timeouts/imported/flags and the list
  refreshes.
- M2 long-lived watch: `ImapClient::idle_until` keeps IDLE open and checks a stop flag about once
  a second, so a worker can run indefinitely without a busy loop. `watch_folder_until` /
  `watch_account_until` run until stopped (or an optional event cap) and report accumulated
  progress after the initial sync and every event. The UI's **Watch INBOX (until stopped)**
  streams that progress, refreshes the list, and a **Stop watching** toolbar button ends the
  worker within about a second.
- M2 EXPUNGE handling: an `EXPUNGE` event syncs, then compares the server's UID list with the
  local one and deletes rows for UIDs the server no longer has. The delete is transactional,
  local messages without a UID (drafts, imported EML) are never touched, and pruning is skipped
  after a UIDVALIDITY resync or a fetch failure. The watch status shows the removed count.
- Send: the compose window sends through SMTP. The account dialog saves SMTP host, port, security,
  and an optional username (empty means no AUTH, for a local relay or Mailpit); the password comes
  from the OS keychain. `core-store::send::send_and_save` runs the protocol and copies the message
  to Sent only after the server accepts it; the UI runs it in a background thread. Existing
  stores gain the SMTP columns by migration.
- Rules: `corvid-core-rules` evaluates ordered rules with a case-insensitive substring match on
  From, To/Cc, or Subject; the first enabled match wins and carries an optional target folder and
  read/flag actions. Rules live in a new `rules` table, are managed in File → Rules... (enable,
  disable, delete, add for the first account), and are applied once per fetched message before
  import, so a move cannot trigger another rule. The folder is created on demand; rule flags are
  merged with the server's. Sync status now reports the filed count. Existing stores gain the
  table automatically.
- Linux Secret Service persistence: the keyring backend switches to
  `linux-native-sync-persistent` with `crypto-rust` (keyutils session cache + Secret Service).
  Passwords, OAuth refresh tokens, and client secrets now persist across reboots when a Secret
  Service provider (GNOME Keyring, KWallet) is present; without one, saving fails rather than
  silently using a volatile store. Ubuntu builds need `libdbus-1-dev`; CI installs it. The
  ignored keyring round-trip test passes against an unlocked GNOME Keyring.
- Real IMAP lab: `tools/lab/start-dovecot.sh` runs Dovecot 2.4.2 without root or Docker by
  downloading Ubuntu packages, assembling a minimal root, and using proot. The ignored
  `lab_imap` test syncs a seeded message from real Dovecot, lists folders, sets `\Seen` through
  `UID STORE`, and confirms an incremental resync does not refetch the body. This closes the
  fake-server-only gap for the primary IMAP path.
- Batched FETCH: `ImapClient::fetch_messages(&[u32])` issues one comma-separated
  `UID FETCH ... (UID FLAGS RFC822.SIZE BODY.PEEK[])` and parses each untagged FETCH literal into
  UID/flags/size/raw bytes; closing lines and unrelated untagged responses are ignored. The sync
  loop now fetches 20 messages per batch and, if a batch fails, retries that chunk one UID at a
  time so one malformed response does not lose the whole chunk. Fake servers cover the batch, the
  updated single/batch labs, and the fallback path.
- Multi-account: the accounts pane is selectable; the active account drives compose, send,
  signatures, rules, the account dialog, and folder actions, while Reply uses the account of the
  selected message. Refresh validates both the selected account and that its folder belongs to
  it; adding an account selects it. Previously every action assumed the first account.
- Sync all folders: **Sync all folders** syncs every local folder over one IMAP connection,
  50 messages per folder. A folder that fails is counted and skipped; the status reports
  folders/failed/fetched/imported/filed. The fake-server test selects two mailboxes and confirms
  both are imported.
- Move message: the reader has **Move...**, a folder picker, and a background move. The client
  uses `UID MOVE` when the server advertises MOVE; otherwise it copies, sets `\Deleted`, and
  issues `UID EXPUNGE` only with UIDPLUS (a plain EXPUNGE is never sent). On success the local
  source row is deleted and the destination folder fetches the message on its next sync.
  Capability fallback paths are covered by fake-server tests.
- Delete message: the reader has **Delete** with a confirmation window. Confirming removes the
  local row (the FTS trigger drops its search entry) and, when the message has a UID and a saved
  credential, sends `UID STORE +FLAGS.SILENT (\Deleted)` in the background. No `EXPUNGE` is
  issued; a failure leaves the local deletion in place and reports the server error. Soft
  delete/undo arrived later in this release (see below).
- Folder roles: IMAP `LIST` parsing now keeps the attribute list (`list_folders_detailed`), so
  folder roles come from special-use attributes (`\Inbox`, `\Sent`, `\Drafts`, `\Trash`,
  `\Junk`, `\Archive`, `\All`, `\Flagged`) with the name heuristic as a fallback. `\Noselect`
  mailboxes are skipped instead of being created. Quoted mailbox names with backslash escapes
  are parsed correctly.
- Folder sync: **Refresh folders** connects with the account's credential, lists the server
  mailboxes, and creates local folder rows (roles inferred from names: Inbox, Sent, Drafts,
  Trash, Junk, Archive, otherwise custom). **Sync folder** fetches up to 200 new messages from
  the selected folder, mapping the inbox role to `INBOX`. Duplicate detection is now scoped to
  the folder, so a message present in INBOX and Archive becomes two rows with their own UIDs and
  flags; re-importing within one folder still deduplicates by Message-ID or content hash.
- OAuth2 revocation: `revoke_token` posts the RFC 7009 form (token, client id/secret, type hint)
  with the same small HTTPS client and treats any 2xx as success. The account dialog stores an
  optional revocation endpoint; **Revoke & forget tokens** revokes in the background and then
  deletes the refresh token and client secret from the keychain. With no endpoint it only forgets
  them locally. Keychain entries now have delete methods. Tests cover the form, provider errors,
  and secret deletion.
- OAuth2 browser authorization: the account dialog now stores an authorization endpoint and has
  **Authorize in browser...**. The client generates PKCE and state, opens the system browser
  (`xdg-open`/`open`/`start`), listens on an ephemeral `127.0.0.1` port, validates `state`,
  acknowledges the callback with a small page, exchanges the code, and stores the refresh token
  in the OS keychain. `random_state` and `parse_authorization_response` live in `core-mail` with
  tests; the listener has a loopback callback test. Device-code and revocation remain.
- OAuth2 PKCE: `Pkce` generates a 43-character verifier with `ring` and its S256 challenge
  (RFC 7636 test vector included). `authorization_url` builds the code-flow URL with
  `response_type=code`, client id, URL-encoded scope, state, and PKCE, enforces a loopback
  `http` redirect (so the code cannot be sent to a remote host), and preserves an existing query.
  `exchange_code` posts the authorization-code grant with the verifier and secret (if any); a
  local test server verifies the form. Opening the browser and receiving the callback are next.
- OAuth2 accounts: the account dialog offers Password or OAuth2 (XOAUTH2). OAuth2 stores the
  token endpoint, client ID, and scope in `account_settings` (existing stores migrate), while the
  refresh token and optional client secret go to the OS keychain (`account-<id>-refresh` and
  `account-<id>-client-secret`). Sync, watch, send, and flag updates refresh the access token in
  the worker, persist a rotated refresh token, and never write tokens to SQLite. The browser
  authorization flow is not implemented; the user pastes a refresh token from the provider.
- OAuth2 plumbing: `core-store::Credential::{Password, OAuthBearer}` and `*_with` variants of
  sync, watch, flag update, and send. A password keeps LOGIN/AUTH PLAIN; an OAuth Bearer token
  selects XOAUTH2 on both IMAP and SMTP. The password-only entry points remain as wrappers, so
  existing callers and tests are unchanged. Fake servers verify the full Bearer path for an IMAP
  flag update and an SMTP send with a Sent copy.
- OAuth2 refresh client: `core-mail::oauth2::refresh_access_token` sends the refresh-token grant
  as an `application/x-www-form-urlencoded` POST using a deliberately small HTTP/1.1 client (no
  new dependency): HTTPS only (loopback HTTP for tests), no redirect following, fixed headers,
  `Connection: close`, `Content-Length`, chunked or close-delimited responses, and a 64 KiB
  response cap. Errors report the provider's `error`/`error_description` but never the secret,
  refresh token, or access token. Tests drive a local server and cover form encoding, chunked
  replies, provider errors, redirects, and endpoint policy. Authorization-code/device-code UI and
  account wiring are still pending.
- HTML mail: `core-security::sanitize_html` uses an `ammonia` allowlist (paragraphs, emphasis,
  lists, tables, blockquotes, code, links), allows only `http`/`https`/`mailto` URLs, and removes
  scripts, event handlers, forms, frames, media, and images. It extracts plain text for the egui
  reader and a deduplicated link list; remote/embedded content is reported so the reader can say
  it was blocked. The reader shows sanitized text for HTML-only messages and lists links without
  opening them.
- Read/flagged state: the message list marks unread (`●`, bold) and flagged (`⚑`) messages. The
  reader has **Mark read/unread** and **Flag/Unflag**, which update the local row immediately and
  send `UID STORE +FLAGS.SILENT` / `-FLAGS.SILENT` on a background connection; a server failure
  reverts the local change. Without a saved password the change stays local and the status says
  so. `ImapClient::store_flags` sends separate add/remove commands (one STORE item each) and
  validates flag atoms against injection.
- Save attachments: the reader has a target folder and a **Save** button per attachment.
  `corvid-core-security` now implements the first attachment policy: only the last path component
  of a MIME name survives (both `/` and `\`), control and Windows-reserved characters become
  `_`, device names get a `_` prefix, long names keep their extension, and an empty or dot-only
  name becomes `attachment`. Files are created with `create_new`, so existing files and symlinks
  are never followed or overwritten; collisions get a ` (1)` suffix, and new files are mode 0600
  on Unix. Tests cover traversal, Windows paths, device names, control bytes, truncation,
  collisions, and a symlink target that must stay untouched.
- Search: an FTS5 external-content table (`messages_fts`, trigram tokenizer) indexes subject and
  body, kept current by insert/delete/update triggers; an existing store is reindexed once when
  the table is created. `Store::search_messages` treats the query as a literal phrase, ranks with
  BM25, and uses an escaped LIKE fallback for queries shorter than three characters or with no
  alphanumeric/CJK character. The toolbar has a search box, the result list replaces the folder
  list, Enter or **Search** runs it, and **Clear** or selecting a folder returns to the mailbox.
- OAuth2 primitive: `ImapClient::authenticate_xoauth2` and `SmtpClient::auth_xoauth2` build the
  RFC 7628 `user=...\x01auth=Bearer ...\x01\x01` payload. Both use the continuation form, and on
  a server error challenge they send an empty line to abort before reporting the tagged failure;
  access tokens are never included in error messages. Fake-server tests cover success and the
  error-challenge path. Token acquisition/refresh and UI wiring are still pending.
- Signatures: the account dialog saves a plain-text signature (new `signature` column, migrated
  for existing stores). New messages start with the signature; replies and forwards place it
  above the quote or forwarded header block. Reopening the account dialog pre-fills the first
  account's IMAP/SMTP settings and signature so they can be edited without retyping.
- Reply/forward: the reading pane offers **Reply**, **Reply all**, and **Forward**. Reply targets
  the sender with a `Re:` prefix and a quoted plain-text body (capped at 64k characters); Reply
  all adds the original To recipients and preserves Cc while filtering the account's own address
  and deduplicating by email; Forward prefixes `Fwd:` and includes a forwarded header block plus
  the original attachments as MIME parts. The composer now has a Cc field and clears a fresh
  message's fields when opened from the toolbar. Pure-function tests cover prefixing, filtering,
  quoting, empty bodies, and attachment forwarding.
- Attachments: `OutgoingMessage` carries `OutgoingAttachment` values; the builder emits a
  `multipart/mixed` with base64 parts (CRLF-wrapped at 76 columns), a content type from a small
  extension map, RFC 2231 `filename*0*` for non-ASCII names, and rejects names/types containing
  CR/LF. The composer takes one path per line, caps each file at 10 MiB and the total at 25 MiB,
  and includes attachments in both drafts and sent mail. Round-trip parser tests cover ASCII,
  non-ASCII, binary, and injection cases.
- Password storage: new `corvid-core-secrets` crate (`SecretStore`, `MemorySecretStore`,
  `KeyringSecretStore`). The account dialog's **Remember password in the OS keychain** stores it
  on Windows/macOS natively; Linux uses the kernel session keyring for now. Passwords stay out of
  SQLite, logs, and the repository.
- UI: the three-pane egui shell reads accounts, folders, messages, and EML bodies from the local
  store; `--demo` seeds the fixtures; File → Import EML folder; Save draft stores a real EML.
- Soft delete and undo: `messages.deleted_at` hides a deleted message from folder lists, search,
  and the reader without removing its EML or row. **Delete** now soft-deletes and marks the
  server copy `\Deleted`; the status bar offers **Undo delete**, which restores the row and
  removes `\Deleted` on the server. File → **Empty deleted messages...** asks for confirmation and
  calls `Store::purge_deleted_messages` for the selected account (automatic Trash cleanup is still
  pending). Existing stores gain the column by migration.
- Multi-account store test: two accounts with the same folder names and message IDs stay
  isolated; messages, folders, and search results never leak across accounts.
- HTML sanitizer corpus and generated fuzz: 22 malicious payloads (scripts, event handlers,
  `javascript:`/`data:` URLs, forms, frames, media, CSS injection, encoded schemes) assert the
  sanitizer removes forbidden tags/attributes and keeps only safe links. A deterministic,
  bounded test also generates 400 malformed documents from tag/attribute fragments (broken
  quoting, entities, NUL bytes, Unicode) and checks every raw output tag; it is not
  coverage-guided fuzzing.
- CONDSTORE/QRESYNC: `folder_sync` stores `highest_modseq`. The first sync records it with
  `SELECT (CONDSTORE)`; later syncs `ENABLE QRESYNC` and select from the saved
  `(UIDVALIDITY, modseq)`, removing `VANISHED` UIDs and applying changed flags from the SELECT
  response. Without QRESYNC, `CHANGEDSINCE` limits flag refreshes; an oversized VANISHED range
  falls back to a full UID-list compare. `SyncReport::qresync` reports which path ran. The fake
  server covers vanished/changed flags, and the real Dovecot 2.4 lab confirms QRESYNC is accepted
  and the mod-sequence is persisted.
- MIME robustness: a deterministic generated test builds 300 malformed messages from header,
  boundary, transfer-encoding, encoded-word, NUL, and Unicode fragments and asserts the parser
  never panics. It is not coverage-guided fuzzing.
- Release publishing: `.github/workflows/release.yml` now builds Tauri bundles on Ubuntu, Windows,
  and macOS and publishes them to a GitHub Release. Pushing a `v*` tag (for example `v0.1.0`)
  publishes automatically; Actions -> Release -> Run workflow supports a version input, draft, and
  prerelease. The workflow checks that the tag matches `apps/corvid-tauri/tauri.conf.json`,
  generates release notes, and uploads `SHA256SUMS.txt`. Bundles remain unsigned until the signing
  gates are completed.
- Tauri + web UI: added `apps/corvid-tauri`, a standalone Tauri 2 host with a static HTML/CSS/JS
  frontend and Rust commands over the existing core crates. The UI defaults to light, follows a
  QQ-Mail-like list → full-message layout, and wires accounts/folders, message list, FTS search,
  reading with sanitized text/links, read/unread, star, soft delete, and saving a draft. The
  webview never owns credentials or SQLite. IMAP sync, send, attachments, settings, and account
  management are next. A dedicated Tauri/WebKit CI job builds Ubuntu, Windows, and macOS.
- Visual refresh: an original Corvid theme for light and dark with layered neutral surfaces, a
  teal accent, rounded controls, comfortable spacing, and larger readable type. The top bar has a
  brand mark and a pill search field; the sidebar leads with a filled Compose button and compact
  account rows with initials; folders are left-aligned and role-tagged; message rows show an
  unread dot, flag control, sender, date, subject, and snippet; the reader is a card with an
  avatar, date, and action rows; the composer has visible field surfaces and an accent Send
  button. All ten DPI/theme screenshots were regenerated. No Gmail/Google assets, colors, or
  layout were copied.
- GitHub delivery: `https://github.com/bold97/corvid` runs CI on every pull request and push to
  main, plus CodeQL, dependency review, OpenSSF Scorecard, cargo-audit, and weekly Dependabot
  updates. Branch protection requires a pull request and the CI/CodeQL checks before merging.
  Dependencies moved to rusqlite 0.41 / libsqlite3-sys 0.39.1 / zbus_xml 5.2.1, clearing the
  RustSec vulnerabilities and raising the workspace MSRV to 1.89; remaining audit output is
  unmaintained-crate warnings only. The Linux runner setup removes a broken Microsoft apt source
  before installing the GTK/wayland/dbus headers.
- CI and PR automation: the repository now runs a pinned-action CI matrix (Ubuntu checks plus
  Windows/Ubuntu/macOS builds and tests), CodeQL for Rust and Actions, dependency review on pull
  requests, OpenSSF Scorecard, cargo-audit, and weekly grouped Dependabot updates. A pull-request
  template records verification and clean-room/security checks. The repository is
  `https://github.com/bold97/corvid`, and commits use Ryan <bold9780@qq.com>.
- Remove account: File → **Remove current account...** asks for confirmation, refuses while a
  sync/watch/send/flag/delete/move is running, deletes the account's rows (folders, messages,
  rules, settings by cascade), removes EML files no other account still references, and clears
  the password/refresh-token/client-secret keychain entries. Server mail is untouched. The store
  test covers shared content-addressed EML files and the two-account case.
- Clean-room audit: an independent fresh-context AI review of the public tree and shell
  screenshots returned CLEAN WITH NOTES (no copied Gmail/Google expression; process and
  documentation notes fixed). Recorded in `docs/CLEANROOM-AUDIT.md`; human clean-room and legal
  review remain pending. Draft specs 004/007 now mark unimplemented autosave/outbox/labels/regex,
  spec 011 uses the current screenshot names, and in-repo study paths are no longer gitignored.
- Privacy and security docs: added a draft privacy policy (`docs/PRIVACY.md`) covering local
  storage, OS keychain credentials, network destinations, HTML/remote-content handling, deletion,
  and the absence of telemetry. Corrected `SECURITY.md` so it no longer claims signing, an
  updater, a CLI, or POP3 support that do not exist.
- Themes and screenshot matrix: View → Theme switches between system, light, and dark at runtime;
  `CORVID_THEME` forces a theme for captures, and the screenshot harness disables egui memory/window
  persistence so one shot cannot restore the composer in the next. `tools/dev/screenshot.sh
  --matrix` produces main-window captures at 100/125/150/200% DPI in light and dark, plus the
  composer at 100% in both themes. The zh/en locale pass is still pending.
- Shell layout: the mailbox sidebar now leads with a primary **Compose** action; the top bar holds
  the menus, a wider global search, and the active account; folder/list actions moved above the
  list. List rows show sender, date, subject, and a body snippet, with a per-row flag toggle and
  truncation that respects the pane width. The reader gained a heading/date header and an action
  row; the composer is a resizable panel docked bottom-right. A shortcut subset (`j`/`k`,
  `o`/Enter, `c`, `r`, `f`, `/`, `?`) works only when no text field has focus, and Help lists it.
  `tools/dev/screenshot.sh --compose` captures the composer; the README shows both screenshots.
- Release tooling and docs: `tools/dev/package-linux.sh` builds a versioned Linux archive with a
  SHA-256 checksum; `tools/dev/screenshot.sh` captures the demo window under Xvfb into
  `docs/screenshots/`; `docs/RELEASE.md` and `docs/LEGAL-REVIEW.md` record the signing, legal,
  trademark, and clean-room gates. No signing keys, notarization, updater, or legal sign-off
  exist yet.
- GPUI native shell (`apps/corvid-gpui`): a standalone GPUI 0.3 workspace over the same core
  crates, with a light-default three-pane UI, date-grouped list, dark toggle, reading, read/unread,
  star, soft delete, and reload. A synthetic mailbox is imported through the real MIME parser and
  SQLite store on first run; HTML is sanitized to plain text. X11 and Wayland backends are enabled;
  `tools/dev/screenshot-gpui.sh` captures light/dark screenshots under Xvfb + lavapipe, and
  `.github/workflows/gpui.yml` builds Linux, Windows, and macOS. This first cut was read-only;
  the following entry adds search, account settings, sync/watch, compose/send, attachments, and
  packaging.
- GPUI mail features: FTS search, account settings for IMAP/SMTP with the password in the OS
  keychain, one-shot IMAP sync, long-lived IDLE watch with live list refresh, plain-text compose/
  reply/forward, SMTP send with a Sent copy, local drafts, and attachment saving through the
  platform picker with a Downloads fallback. The shell now uses GPUI Kit 0.13 (GPUI 0.3.16) for
  IME-capable text inputs. Release CI packages experimental GPUI archives for Linux, Windows, and
  macOS; the store moved to the OS data directory so packaged binaries are writable.
