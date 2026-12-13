# Review checklist

What to check in a pull request, by what its diff touches. Read this file from `main`, never from
the PR under review. A PR that changes this file, CI, tests, or the verify skill is reviewed
against `main`'s copy, and more strictly.

An item is added when the same kind of miss has shown up in two pull requests and can be seen from
a diff. Items that stop earning their place are removed.

## Every PR

- [ ] It was run the way a user runs it, and the PR says `Verified:` and `Not verified:`.
- [ ] ROADMAP.md moves its item; CHANGELOG.md says what changed for users.
- [ ] Every visible change has screenshots (light/dark, 100/125/150/200% DPI, zh/en).
- [ ] The review and the merge are for the same commit (merge with that commit's SHA).
- [ ] No Foxmail text, icons, assets, screenshots, or private data formats in the diff.

## Email input

- **Triggered by:** a path built from a message, attachment, calendar, or contact name.
  - [ ] Only a plain file name gets through: no `/`, `\`, `..`, drive letters, or device names,
        on Windows, macOS, and Linux.
- **Triggered by:** rendering HTML mail.
  - [ ] Sanitized; scripts, forms, remote content, `file://`, and `javascript:` are blocked by
        default; links are confirmed before opening.
- **Triggered by:** an attachment.
  - [ ] Type is sniffed, not trusted from the extension; dangerous types do not auto-open;
        archives are checked before extraction; size limits are enforced.

## Protocols

- **Triggered by:** a new or changed IMAP/SMTP/POP3 command or state.
  - [ ] The RFC section is cited; auth, TLS, rate limits, IDLE, UIDVALIDITY, and reconnect are
        handled; a lab test covers the new state.
- **Triggered by:** OAuth2 or password handling.
  - [ ] PKCE; token refresh; logout clears; secrets only in the OS keychain; no plaintext
        fallback when TLS fails.
- **Triggered by:** a MIME parser change.
  - [ ] Encoded words, GBK/GB18030, nested multipart, malformed input, and huge headers are
        tested; a fuzz target covers the parser.

## Storage and migration

- **Triggered by:** a storage write.
  - [ ] Atomic; crash-safe; no partial file left as finished; the index and the EML agree.
- **Triggered by:** import/export.
  - [ ] Round-trip counts, hashes, folder structure, flags, and encoding match; duplicates and
        large files are tested; no proprietary client format is parsed.

## Search and rules

- **Triggered by:** search indexing.
  - [ ] Stale index, privacy, disk use, Chinese tokenization, and rebuild are handled.
- **Triggered by:** a rule or regex.
  - [ ] No catastrophic backtracking; loop prevention; order and disabled state are tested.

## Cross-platform

- **Triggered by:** a platform-specific call.
  - [ ] It lives in the platform module; the other platforms compile; `unsafe` is confined and
        reviewed; CI builds Windows, macOS, and Linux.
- **Triggered by:** a window size, font, or DPI change.
  - [ ] Measured on the real window at 100/125/150/200% DPI; light and dark; zh and en.

## Public release

- **Triggered by:** any user-visible name, logo, icon, or string.
  - [ ] Original; no Foxmail/Tencent trademark; the about page disclaims affiliation.
- **Triggered by:** a new dependency or build script.
  - [ ] License and security reviewed; pinned; supply-chain scan passes; no install-time
        network calls or scripts that run on folder open.

## Outside contributions

- **Triggered by:** a PR from outside the maintainers that touches `.github/`, build scripts,
  `Cargo.toml`, tests, this file, or the verify skill.
  - [ ] Read every line; nothing reaches the network, secrets, or the release; no check got
        looser.
