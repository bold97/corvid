# Corvid (working name)

[![CI](https://github.com/bold97/corvid/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/bold97/corvid/actions/workflows/ci.yml)
[![CodeQL](https://github.com/bold97/corvid/actions/workflows/codeql.yml/badge.svg?branch=main)](https://github.com/bold97/corvid/actions/workflows/codeql.yml)
[![GPUI](https://github.com/bold97/corvid/actions/workflows/gpui.yml/badge.svg?branch=main)](https://github.com/bold97/corvid/actions/workflows/gpui.yml)
[![OpenSSF Scorecard](https://api.securityscorecards.dev/projects/github.com/bold97/corvid/badge)](https://securityscorecards.dev/viewer/?uri=github.com/bold97/corvid)

A clean-room, cross-platform desktop email client with a Rust mail core and three frontends:
a new GPUI native shell, the original egui shell, and a Tauri + web UI. It is built for people who
want a familiar mail workflow without a proprietary client.

> **Working name.** "Corvid" is a codename. Run a trademark search before any public release.
> The project is not affiliated with Foxmail, Tencent, or any other mail client.

## GPUI native UI (new)

![GPUI light](docs/screenshots/gpui-main-light.png)

The newest shell lives in [`apps/corvid-gpui`](apps/corvid-gpui): [GPUI Kit](https://crates.io/crates/gpui-kit)
0.13 (GPUI 0.3.16), Zed's GPU-accelerated UI library, over the same Rust mail core. It defaults to
a light theme, groups the list by date, and has a dark mode. Folder switching, message opening,
read/unread, star, soft delete, and reload all write through `corvid-core-store`; HTML is
sanitized to plain text before the reader sees it. A synthetic mailbox is seeded into SQLite on
first run.

The GPUI shell now also has FTS search, account settings (IMAP/SMTP, keychain password), one-shot
IMAP sync and an IDLE watch with live refresh, plain-text compose/reply/forward with SMTP send and
local drafts, and attachment saving through the platform picker. Release CI attaches experimental
GPUI archives for Linux, Windows, and macOS.

```bash
cargo run --manifest-path apps/corvid-gpui/Cargo.toml
```

Linux additionally needs `libfontconfig1-dev libfreetype-dev libxkbcommon-dev
libxkbcommon-x11-dev libxcb1-dev libdbus-1-dev`; X11 and Wayland backends are both built. OAuth2
accounts, compose attachments, server-side flag updates, and signed installers are still pending
in this shell.

![GPUI dark](docs/screenshots/gpui-main-dark.png)

## Tauri + web UI

![Tauri list](docs/screenshots/tauri-list-light.png)

![Tauri reader](docs/screenshots/tauri-reader-light.png)

The new frontend lives in [`apps/corvid-tauri`](apps/corvid-tauri): a Tauri host with a static
HTML/CSS/JS UI and Rust commands backed by the same `corvid-core-*` crates. It defaults to the
light theme (a dark theme is one click away) and follows a denser list → full message layout.

Wired today: accounts/folders, message list, FTS search, reading, read/unread, star, soft delete,
and saving a draft. IMAP sync, sending, attachments, settings, and multi-account management are
the next Rust commands. The webview never owns credentials or SQLite; HTML bodies arrive as
sanitized text and links.

```bash
cd apps/corvid-tauri
cargo run -- --demo        # requires WebKitGTK on Linux
```

Linux needs `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `libxdo-dev`,
and `patchelf` in addition to the egui build packages.

## egui shell

![Corvid egui three-pane demo](docs/screenshots/main-100-light.png)

_The original egui shell, now light by default, with a three-pane layout and a docked composer.
The 100/125/150/200% DPI and light/dark set is in [`docs/screenshots/`](docs/screenshots/); a
zh-Hans/en locale pass is still pending._

![Corvid egui composer](docs/screenshots/compose-100-light.png)

## Releases

Pushing a `v*` tag (for example `v0.1.0`) builds the Tauri bundles plus experimental GPUI native
archives on Linux, Windows, and macOS, then creates a **draft** GitHub Release with generated notes
and `SHA256SUMS.txt`. Review and publish the draft after the legal/signing gates. To run it
manually, use Actions -> **Release** -> Run workflow, or:

```bash
gh workflow run release.yml -f version=0.1.0 -f draft=true -f prerelease=true
```

The version must match both `apps/corvid-tauri/tauri.conf.json` and
`apps/corvid-gpui/Cargo.toml`. Builds are unsigned until the signing gates in
[docs/RELEASE.md](docs/RELEASE.md) are complete. Set `draft=false` only when you intend to publish
directly.

## Status

Pre-alpha. Multiple accounts are supported: click an account in the left pane to switch, or use
File → **Remove current account...** to delete its local data and keychain secrets (server mail is
untouched); compose,
reply, signatures, rules, folder actions, and sending follow the selected account. M1 (MIME +
SQLite + atomic EML storage), a store-backed egui three-pane shell, and the
M2 protocol slice are in place: SMTP/IMAP over implicit TLS or STARTTLS, SMTP AUTH PLAIN/LOGIN,
IMAP AUTHENTICATE PLAIN/LOGIN, UID SEARCH/FETCH, and `core-store::sync` importing fetched EML into
the store, with incremental UID sync, UIDVALIDITY resync, CONDSTORE/QRESYNC flag and expunge
updates, EXPUNGE cleanup, and IMAP IDLE watch. The
UI can add an account and sync, or watch its INBOX until stopped (File → Add account & sync...);
a watch streams progress and the toolbar's **Stop watching** button ends it. **Remember password**
stores it in the OS keychain. **Send** in the
compose window uses the account's SMTP settings (AUTH when a username is set) and saves a local
copy to Sent; attachments are sent as base64 MIME parts (10 MiB each, 25 MiB total), and the
reader can save them to a folder with sanitized, never-overwritten file names. The reading
pane offers Reply, Reply all (own address filtered, Cc kept), and Forward (header block plus the
original attachments). The account dialog saves a plain-text signature, inserted in new messages
and above replies/forwards. Toolbar search uses an FTS5 trigram index (subject + body) with a
LIKE fallback for very short queries. Unread and flagged messages are marked in the list; the
reader toggles both, updating the local store immediately and sending `UID STORE` in the
background when a saved password is available. **Delete** asks for confirmation, hides the local
message (soft delete; list, search, and reader stop showing it), and marks the server copy
`\Deleted` without `EXPUNGE`. The status bar offers **Undo delete**, which restores the local row
and removes `\Deleted` again; File → **Empty deleted messages...** permanently purges the hidden
rows for the selected account. Automatic Trash cleanup is later.
**Move...** moves a message to another local/server folder, using the IMAP MOVE extension or a
COPY + `\Deleted` + `UID EXPUNGE` fallback. The shell has a left mailbox pane with a primary
**Compose** action, a top search bar, list rows with sender/subject/snippet/date, a reader action
header, and a bottom-right docked composer. With no text field focused: `j`/`k` select the next or
previous message, `o`/Enter opens the first one, `c` composes, `r` replies, `f` forwards, `/`
focuses search, and `?` lists the shortcuts. Rules can file incoming mail into a folder and/or
mark it read or flagged as it is fetched (File → Rules...). HTML mail is sanitized to a safe
subset and shown as text; scripts, forms, frames, images/media, and remote content are blocked,
and links are listed but never opened automatically. OAuth2 accounts can use **Authorize in
browser** (PKCE, loopback callback, state check) or a pasted refresh token; the access token is
refreshed in the background for sync/watch/send/flag updates. **Revoke & forget tokens** calls
the provider's revocation endpoint (RFC 7009) and removes the saved secrets; without a revocation
endpoint it only forgets them locally. Device-code flow and a re-auth prompt are not implemented
yet. Fuller hardening remains.

**The clean-room Study is not complete.** The behavior specs in `specs/` are drafts written from
public standards and general email-client workflows; they do not yet contain Foxmail observation
evidence. See [ROADMAP.md](ROADMAP.md) M0 and [docs/CLEANROOM.md](docs/CLEANROOM.md).

## What it is

- Cross-platform: Windows, macOS, Linux from one codebase, with small platform modules where
  needed.
- GPUI, egui, and Tauri + web shells over one Rust mail core; HTML mail is rendered as sanitized
  text for now, with a sandboxed rich-text view later.
- IMAP/SMTP/POP3, MIME, local EML/Maildir + SQLite, full-text search, rules, contacts.
- Clean room: only public standards, public docs, and black-box observation of a licensed
  reference client. No code, assets, text, or private data formats from Foxmail.

## Clean room first

Read [docs/CLEANROOM.md](docs/CLEANROOM.md). The build agent must never open the private study
workspace. The study agent writes sanitized specs only. If you contribute, follow the same rule.
An independent public-tree AI audit is recorded in
[docs/CLEANROOM-AUDIT.md](docs/CLEANROOM-AUDIT.md); human clean-room and legal review remain
required.

## Build

```bash
cargo build
cargo run -p corvid-ui
cargo run -p corvid-ui -- --demo   # seed a throwaway store from tools/lab/fixtures
```

`--demo` imports the synthetic fixtures into `target/corvid-data` (or `CORVID_DATA_DIR`), so the
three-pane window has something to show without a mail server. Use **File → Import EML folder...**
to import another folder.

To sync a real mailbox, use **File → Add account & sync...**: IMAP host, port, implicit TLS or
STARTTLS, username, and an app password (OAuth2 is not implemented yet). The password is used for
that sync only and is not saved. A sync fetches up to 200 new INBOX messages into the local store;
a watch repeats that after each IDLE event until you stop it. Credentials live in the OS keychain;
on Linux the keyutils session cache is backed by the Secret Service (GNOME Keyring, KWallet).
**Refresh folders** lists the
server's folders (special-use attributes such as `\Sent` are honored, names are the fallback;
`\Noselect` mailboxes are skipped); select one and use **Sync folder** to fetch its newest 200
messages, or **Sync all folders** for a bounded pass (50 per folder) over one connection. Add the
SMTP host, port, and
security in the same dialog to enable **Send**; leave the SMTP username empty for a local relay
such as Mailpit, which does not offer AUTH.

Linux needs the usual egui/GTK development packages plus `libdbus-1-dev` (Secret Service); see
`.github/workflows/ci.yml`.

## Test mail lab

```bash
docker compose -f tools/lab/docker-compose.yml up -d
```

Mailpit (SMTP capture + web UI) and GreenMail (IMAP/POP3/SMTP test server) give you accounts to
add in the client without touching a real mailbox. If Docker Hub is unreachable, the rootless
Dovecot lab provides a real IMAP server: `tools/lab/start-dovecot.sh` (test@example.test /
secret, port 1143), verified by the ignored `lab_imap` test. See
[tools/lab/README.md](tools/lab/README.md).

## License and privacy

GPL-3.0-or-later. See [LICENSE](LICENSE) and [ATTRIBUTION.md](ATTRIBUTION.md). Data handling is
described in the draft [privacy policy](docs/PRIVACY.md): local-first storage, OS keychain
credentials, no telemetry.
