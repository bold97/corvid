## What changed

<!-- One paragraph: the user-visible or developer-visible change and why. -->

## Verification

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] `bash tools/dev/guard.sh`
- [ ] UI change: screenshots at the affected DPI/theme (`tools/dev/screenshot.sh`)
- [ ] Mail/protocol change: local lab or real provider run

**Verified:**

**Not verified:**

## Clean room and security

- [ ] No reference-client code, assets, text, private formats, or study evidence is included.
- [ ] Email remains hostile input: HTML is sanitized, remote content is blocked, no scripts,
      no path traversal, no header/SMTP injection.
- [ ] No secrets in the diff; credentials stay in the OS keychain.
- [ ] TLS verification stays on; plaintext only for loopback tests.

<!-- Keep the attribution line below if this PR was prepared with Claude Code. -->
🤖 Generated with [Claude Code](https://claude.com/claude-code)
