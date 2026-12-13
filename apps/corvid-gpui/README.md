# corvid-gpui

A GPU-accelerated native shell for Corvid, built with [GPUI Kit](https://crates.io/crates/gpui-kit)
0.13 (the GPUI 0.3.16 snapshot from Zed). Light theme by default; dark is one click away.

The UI is presentation only. Mailbox reads and mutations go through `corvid-core-store`,
`corvid-core-mail`, and `corvid-core-security`, the same crates used by the egui and Tauri shells.
HTML mail is sanitized to plain text before it reaches the reader.

## What works

- Three panes: folder sidebar, date-grouped message list, and reading pane.
- Folder switching, message opening, read/unread, flag toggle, soft delete, and reload from the
  local store.
- Full-text search (FTS5 trigram) over subject and body, with Enter to search and a clear button.
- Account settings for display name, IMAP/SMTP hosts, ports, TLS/STARTTLS/loopback-plaintext,
  usernames, and the password in the OS keychain.
- One-shot IMAP sync for the selected folder and a long-lived IDLE watch that refreshes the list
  as new mail arrives and can be stopped.
- Compose, reply, and forward as plain text; save a draft locally; send over SMTP and keep a
  copy in Sent. Delivery failures stay visible in the compose window.
- Save attachments through the platform file picker, with a collision-safe fallback to the
  Downloads directory when no portal is available.
- Light/dark themes, CJK UI text, and a status line that reports each action.
- A synthetic demo mailbox is imported into SQLite on first run, so every screen uses the real
  store and MIME parser.
- Release CI packages a Linux tarball, a Windows zip, and a macOS `.app` zip alongside the Tauri
  installers.

Not wired in this shell yet: OAuth2 accounts, attachments when composing, server-side flag
updates for read/star actions, folder discovery beyond the seeded/local rows, keyboard shortcuts,
and signed installers.

## Run

From a release archive, extract it and run `./corvid-gpui` (or `corvid-gpui.exe` on Windows);
on macOS open `Corvid.app`. Release builds are unsigned, so Gatekeeper or SmartScreen may warn.
The Linux archive needs the system X11 or Wayland, fontconfig, xkbcommon, and D-Bus libraries
listed below.

From the repository root:

```bash
cargo run --manifest-path apps/corvid-gpui/Cargo.toml
```

The store lives in the OS data directory (`~/.local/share/Corvid` on Linux,
`~/Library/Application Support/Corvid` on macOS, `%LOCALAPPDATA%\Corvid` on Windows).
Override it with `CORVID_DATA_DIR`; set `CORVID_THEME=dark` to start in dark mode.

Linux needs the egui build packages plus:

```bash
sudo apt-get install libfontconfig1-dev libfreetype-dev libxkbcommon-dev \
  libxkbcommon-x11-dev libxcb1-dev libdbus-1-dev
```

The GPUI Kit stack links fontconfig, xkbcommon/xcb, and D-Bus (for the keychain). GPUI supports
X11 and Wayland on Linux, and native Windows/macOS backends. The CI workflow builds and tests all
three.

Package locally with `tools/dev/package-gpui.sh` (Linux release tarball); the release workflow
builds the other platforms.

## Screenshots

Captured with `tools/dev/screenshot-gpui.sh` under Xvfb and Vulkan lavapipe:

- [`docs/screenshots/gpui-main-light.png`](../../docs/screenshots/gpui-main-light.png)
- [`docs/screenshots/gpui-main-dark.png`](../../docs/screenshots/gpui-main-dark.png)
