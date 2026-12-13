# Legal and branding review checklist

This is a working checklist, not legal advice. A public release is blocked until a qualified
lawyer has reviewed the points marked **REQUIRED** and the clean-room study is complete.

Status: **not cleared for public release.** "Corvid" is a working name. The project is not
affiliated with Foxmail, Tencent, or any other mail client.

## Clean room

- [ ] Study evidence lives only in the private workspace (`~/corvid-study`) and is never committed.
- [ ] Specs contain observable behavior only: no source, strings, assets, icons, sounds, private
      formats, or decompiled material from the reference client.
- [ ] No disassembly, decompilation, debugger attachment, patching, or license/DRM bypass was used.
- [ ] A fresh-context reviewer audited the specs against the study log.
- [ ] Dependency licenses are compatible with GPL-3.0-or-later; `ATTRIBUTION.md` is current.
- [ ] No code, text, or assets were copied from another mail client.

## Branding and trademarks — REQUIRED

- [ ] Search "Corvid" (and confusingly similar marks) in CNIPA, USPTO, EUIPO, and WIPO databases
      for software/email classes.
- [ ] Check company-name registers, domain names, GitHub/npm/crates.io names, and app stores.
- [ ] Confirm the name and icon do not resemble Foxmail/Tencent branding, trade dress, or icons.
- [ ] Decide whether "Corvid" is final; rename if the search is unclear.
- [ ] Website, privacy policy, and store listing use original text and images.
- [ ] A public web-mail UI (Gmail help pages and official marketing images) informed only generic
      layout patterns; no Google/Gmail names, logos, icons, colors, strings, or pixel layout are
      used in the product.

## Copyright and assets

- [ ] Icons, fonts, screenshots, and fixture mail are original or openly licensed; record sources
      in `tools/lab/fixtures/SOURCES.txt` or an equivalent credits file.
- [ ] No reference-client screenshots are committed.
- [ ] Third-party notices cover every dependency (`cargo-deny`/`cargo-about` output reviewed).
- [ ] The GPL-3.0 text and source offer satisfy distribution obligations, including any bundled
      TLS/GTK libraries' licenses.

## Patents and standards

- [ ] Implemented protocols are public standards (IMAP, SMTP, MIME, OAuth2); deviations are in
      `docs/DEVIATIONS.md`.
- [ ] No undocumented Tencent protocols or private data formats were reverse engineered.
- [ ] OAuth provider terms (Google, Microsoft) are followed: scopes, app verification, no password
      collection, token storage in the OS keychain.

## Privacy and data

- [x] Local-first behavior is documented: no telemetry, no cloud service, mail stays on disk.
- [x] A privacy policy draft describes data locations, keychain use, network calls, and
      deletion (`docs/PRIVACY.md`); contact, jurisdiction, and legal review are still pending.
- [ ] Removing an account deletes its local data and keychain entries. Account removal is not
      implemented yet; the policy says so.
- [ ] Diagnostics and logs never contain message bodies, addresses, passwords, or tokens.

## Export, cryptography, and distribution

- [ ] TLS usage is documented for export-control questionnaires (standard library cryptography).
- [ ] Windows signing, macOS notarization, and Linux signing plans are documented in
      `docs/RELEASE.md`.
- [ ] No license/DRM circumvention features; no "ignore certificate" option ships.

## Sign-off

| Area | Reviewer | Date | Result |
|---|---|---|---|
| Clean room |  |  | pending |
| Trademark |  |  | pending |
| Copyright/licenses |  |  | pending |
| Privacy |  |  | pending |
| Final legal |  |  | pending |

## Current blockers

- The clean-room Study still needs an isolated Windows VM with a licensed reference client and
  test accounts; until then the specs are drafts (see `ROADMAP.md` M0).
- No trademark search has been run.
- No lawyer has reviewed this checklist.
- The Gmail public-UI study and the shell implementation were done in one session; a
  fresh-context clean-room audit should re-check the spec and UI for copied expression.
