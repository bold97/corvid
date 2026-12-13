# Release checklist

Corvid is pre-alpha. This checklist describes the gates for a signed public release. Items marked
**BLOCKING** must be done; do not publish around them.

## 1. Legal and clean-room gates — BLOCKING

- [ ] `docs/LEGAL-REVIEW.md` signed off (clean room, trademark, licenses, privacy).
- [ ] Study evidence complete and private; specs reviewed by a fresh context.
- [ ] No reference-client assets or proprietary formats in the tree (`tools/dev/guard.sh`).

## 2. Code and verification

- [ ] `cargo fmt --all --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] Real labs: Mailpit SMTP, Dovecot IMAP (`tools/lab/start-dovecot.sh`), and provider TLS
      handshakes (ignored tests, run manually with credentials).
- [x] `cargo audit` runs in CI; `cargo deny check` is still pending.
- [ ] Fuzz the MIME parser and the HTML sanitizer corpus.
- [ ] Tauri/WebKit build passes on Windows, macOS, and Linux; install
      `libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev patchelf` on Linux.
- [ ] Windows, macOS, and Linux CI builds pass; manual smoke on each.

## 3. Screenshots and docs

- [x] 100/125/150/200% DPI, light/dark main-window screenshots and 100% composer captures
      (`tools/dev/screenshot.sh --matrix`).
- [ ] zh-Hans/en locale screenshots; the UI strings are not externalized yet.
- [x] README, ROADMAP, CHANGELOG, SECURITY.md, and ATTRIBUTION.md current; privacy policy drafted
      in `docs/PRIVACY.md`.
- [ ] Privacy policy reviewed with a real contact and jurisdiction.
- [ ] Known limitations documented (OAuth browser flow status, headless keychain, IMAP extensions).

## 4. Packaging

```bash
tools/dev/package-linux.sh
```

- [ ] Archive name/version matches the git tag.
- [ ] Checksums published (`*.sha256`).
- [ ] Windows installer (MSIX or Inno Setup) and macOS `.app`/DMG built on their platforms.
- [ ] No debug symbols, test data, or local databases in the archive.

## 5. Signing and update channel

- [ ] Windows Authenticode certificate and timestamping.
- [ ] macOS Developer ID signing, hardened runtime, notarization, and stapling.
- [ ] Linux detached signature (minisign or GPG) and a published key fingerprint.
- [ ] An update manifest is signed; the updater verifies the signature before applying.
- [ ] Rollback instructions documented.

## 6. Publish

- [ ] Tag `vX.Y.Z`, push, and let the release workflow build reproducible artifacts.
- [ ] Publish notes from `CHANGELOG.md`; link checksums and signatures.
- [ ] Website/store listing uses original branding; no Foxmail/Tencent names.
- [ ] Privacy policy and support contact are reachable.
- [ ] Post-release: verify downloads, signatures, and the first-run flow on a clean machine.

## Current blockers

- No signing keys or notarization account exist yet.
- The updater and signed manifest are not implemented.
- The full screenshot matrix is not automated.
- Legal/trademark review and the clean-room Study are incomplete.
