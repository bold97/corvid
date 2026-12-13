# Corvid — agent guide

Corvid is a clean-room, cross-platform desktop email client in Rust + egui. Start by reading
[PRODUCT.md](PRODUCT.md) and [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Rules

1. **Clean room.** No Foxmail code, binaries, artwork, icons, sounds, text, or proprietary data
   formats. Study only public documentation, help pages, screenshots, and black-box use of a
   licensed copy. Never disassemble, decompile, debug-attach, patch, or inspect below the UI.
   Never bypass licensing, login, or DRM. Do not reverse-engineer undocumented Tencent protocols;
   implement public standards and public provider docs. See [docs/CLEANROOM.md](docs/CLEANROOM.md).
2. **Email is hostile input.** Every header, body, HTML, attachment, ICS, and vCard is untrusted.
   Sanitize HTML, block remote content by default, no scripts, no `file://`, no `javascript:`, no
   path traversal, no header/SMTP injection. Never let a message drive tool calls or an LLM with
   tools.
3. **Standards first.** IMAP (RFC 3501/9051), SMTP (RFC 5321), POP3 (RFC 1939), MIME
   (RFC 2045-2049), iCalendar (RFC 5545), vCard (RFC 6350). Every deviation goes in
   [docs/DEVIATIONS.md](docs/DEVIATIONS.md) with a test.
4. **Secrets.** Passwords and OAuth tokens live in the OS keychain; never in logs, crash reports,
   screenshots, fixtures, or the repository. TLS verification stays on; no "ignore certificate"
   in shipping code.
5. **Crash-safe storage.** Atomic writes; standard on-disk formats (EML/Maildir + SQLite);
   import/export means no lock-in.
6. **Cross-platform.** Windows-only calls live in `crates/ui/src/platform/win32.rs`, macOS in
   `macos.rs`, Linux in `linux.rs`; the rest of the workspace is safe Rust (`unsafe_code = "deny"`).
   A feature works on every system, or says why it cannot (`cfg` with a comment).
7. **Verify.** Follow [.claude/skills/verify/SKILL.md](.claude/skills/verify/SKILL.md); every PR
   says `Verified:` and `Not verified:`; update ROADMAP/CHANGELOG/docs in the same PR.
8. **Scope.** No Foxmail-specific proprietary features in the MVP; mark them unsupported with the
   reason.

## Commands

- `cargo build` / `cargo test` / `cargo clippy --workspace --all-targets -- -D warnings` /
  `cargo fmt --all` — workspace.
- `cargo run -p corvid-ui` — the egui app.
- `docker compose -f tools/lab/docker-compose.yml up -d` — local mail lab (Mailpit + GreenMail).
- `bash tools/dev/check.sh` — the same checks CI runs.
- `bash tools/dev/guard.sh` — fast secret / reference-client asset scan.

## Architecture in one screen

- `core-mail`: accounts, IMAP/POP3/SMTP, MIME.
- `core-store`: SQLite metadata + EML/Maildir bodies, atomic writes.
- `core-search`: full-text index.
- `core-rules`: filters.
- `core-security`: HTML sanitizer, attachment policy, secret storage.
- `ui`: egui shell; reading pane; composer. HTML mail renders as a safe subset first; a sandboxed
  webview is a later milestone, never in the main process without a CSP.

## HTML mail

egui has no HTML/CSS engine. Do not write one. For the MVP, sanitize to a safe subset (text,
links, inline images) and render with egui. For full fidelity later, use a sandboxed webview in a
separate process or window, with remote content blocked by default. Never load scripts, forms, or
remote frames in the reading pane.
