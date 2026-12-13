# Product

## Platform

Windows first, then macOS and Linux. One codebase; platform-specific code lives in small modules.
The primary shells are native (GPUI and egui); a Tauri + web shell is an additional experimental
frontend. HTML mail may use a sandboxed webview for the reading pane only (see
`docs/ARCHITECTURE.md`).

## Users

- People who used Foxmail/Outlook/Thunderbird and expect a three-pane desktop mail workflow.
- Chinese users first: Chinese UI, GBK/GB18030 mail, QQ/163/Exmail-compatible IMAP/SMTP.
- Multi-account users: personal + work IMAP/SMTP, later OAuth2 providers.
- Privacy-minded users: local-first, no telemetry, standard formats, import/export.

## Jobs

- Add multiple accounts (IMAP/SMTP, OAuth2 or app password).
- Sync folders, read mail (HTML/plain), attachments, inline images.
- Compose, reply, forward, signatures, templates, drafts.
- Search everything locally; filter with rules.
- Manage contacts; import/export vCard/CSV.
- Migrate from an existing client's exported mail (EML/MBOX).
- Work offline; notify on new mail; stay out of the way.

## Non-goals (MVP)

- Exchange/EWS, Tencent-private protocols, calendar/RSS, S/MIME/PGP, plugins, mobile.
- Pixel-perfect Foxmail cloning. We keep a familiar workflow, not its visual identity.
- Cloud accounts, telemetry, ads, or a hosted service.

## Principles

1. **Clean room.** Only public docs, public standards, screenshots, and black-box behavior of a
   licensed copy. No source, binaries, private data formats, or assets from Foxmail.
2. **Standards first.** IMAP (RFC 3501/9051), SMTP (RFC 5321), POP3 (RFC 1939), MIME
   (RFC 2045-2049), iCalendar (RFC 5545), vCard (RFC 6350); document every deviation.
3. **Email is hostile input.** Sanitize HTML, block remote content by default, no scripts, no
   path traversal, no header/SMTP injection. Never let a message drive an LLM with tools.
4. **Data is yours.** EML/Maildir + SQLite, import/export, no lock-in.
5. **Secure defaults.** TLS verification on; OAuth2 PKCE; secrets in the OS keychain; no secrets
   in logs or crash reports.
6. **Cross-platform by construction.** A feature works on Windows, macOS, and Linux, or says why
   it cannot.
7. **Verifiable.** Every user-facing change has a real test, screenshots, and a `Verified:` line.

## Public-release constraints

- Original name, logo, icons, strings, and visual design; no Foxmail/Tencent trademarks.
- Legal review for trademark, copyright, trade dress, patents, and the reference client's EULA
  before a public release.
- Independent clean-room audit before 1.0; study artifacts never in the public repository.
- Signed installers, SBOM, dependency audit, privacy policy, security disclosure process.
