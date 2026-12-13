# corvid-gpui

A GPU-accelerated native shell for Corvid, built with [GPUI](https://crates.io/crates/gpui)
0.3 (Zed's UI library). Light theme by default; dark is one click away.

The UI is presentation only. Mailbox reads and mutations go through `corvid-core-store`,
`corvid-core-mail`, and `corvid-core-security`, the same crates used by the egui and Tauri shells.
HTML mail is sanitized to plain text before it reaches the reader.

## What works

- Three panes: folder sidebar, date-grouped message list, and reading pane.
- Folder switching, message opening, read/unread, flag toggle, soft delete, and reload from the
  local store.
- Light/dark themes, CJK UI text, and a status line that reports each action.
- A synthetic demo mailbox is imported into SQLite on first run, so every screen uses the real
  store and MIME parser.

Not wired in this shell yet: compose/send, search, IMAP sync/watch, attachment saving, account
settings, and packaging. Reply/forward/compose buttons explain that SMTP is not connected rather
than pretending to work.

## Run

From the repository root:

```bash
cargo run --manifest-path apps/corvid-gpui/Cargo.toml
```

The demo store lives under `apps/corvid-gpui/target/corvid-gpui-data`. Override it with
`CORVID_DATA_DIR`; set `CORVID_THEME=dark` to start in dark mode.

Linux needs the egui build packages plus:

```bash
sudo apt-get install libfontconfig1-dev libfreetype-dev libxkbcommon-dev \
  libxkbcommon-x11-dev libxcb1-dev
```

GPUI supports X11 and Wayland on Linux, and native Windows/macOS backends. The CI workflow builds
all three.

## Screenshots

Captured with `tools/dev/screenshot-gpui.sh` under Xvfb and Vulkan lavapipe:

- [`docs/screenshots/gpui-main-light.png`](../../docs/screenshots/gpui-main-light.png)
- [`docs/screenshots/gpui-main-dark.png`](../../docs/screenshots/gpui-main-dark.png)
