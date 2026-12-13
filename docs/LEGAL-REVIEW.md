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
- [x] An independent fresh-context AI reviewer audited the public tree and screenshots on
      2026-12-13 at commit `0507f49`: CLEAN WITH NOTES. See `docs/CLEANROOM-AUDIT.md`. It did not
      review the private study log and is not a legal opinion.
- [ ] A human independent reviewer audits the specs against the private study log.
- [ ] Dependency licenses are compatible with GPL-3.0-or-later; `ATTRIBUTION.md` is current.
- [ ] No code, text, or assets were copied from another mail client.

## Branding and trademarks — REQUIRED

- [ ] Search "Corvid" (and confusingly similar marks) in CNIPA, USPTO, EUIPO, and WIPO databases
      for software/email classes.
- [ ] Check company-name registers, domain names, GitHub/npm/crates.io names, and app stores.
- [ ] Confirm the name and icon do not resemble Foxmail/Tencent branding, trade dress, or icons.
- [ ] Decide whether "Corvid" is final; rename if the search is unclear.
- [ ] Website, privacy policy, and store listing use original text and images.
- [ ] Public web-mail UIs (Gmail help pages/marketing images, and private QQ Mail screenshots)
      informed only generic layout/density patterns; no vendor names, logos, icons, colors, exact
      strings, real email content, or pixel layout are used in the product. QQ Mail screenshots
      stay in the private study workspace.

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
- [x] Removing an account deletes its local rows, unshared EML files, and keychain entries (best
      effort); mail on the server is untouched.
- [ ] Diagnostics and logs never contain message bodies, addresses, passwords, or tokens.

## Export, cryptography, and distribution

- [ ] TLS usage is documented for export-control questionnaires (standard library cryptography).
- [ ] Windows signing, macOS notarization, and Linux signing plans are documented in
      `docs/RELEASE.md`.
- [ ] No license/DRM circumvention features; no "ignore certificate" option ships.

## Sign-off

| Area | Reviewer | Date | Result |
|---|---|---|---|
| Fresh-context AI audit | independent AI reviewer | 2026-12-13 | CLEAN WITH NOTES (`docs/CLEANROOM-AUDIT.md`; not legal) |
| Clean room (human) |  |  | pending |
| Trademark |  |  | pending |
| Copyright/licenses |  |  | pending |
| Privacy |  |  | pending |
| Final legal |  |  | pending |

## Current blockers

- The clean-room Study still needs an isolated Windows VM with a licensed reference client and
  test accounts; until then the specs are drafts (see `ROADMAP.md` M0).
- No trademark search has been run.
- No lawyer has reviewed this checklist.
- The Gmail/QQ Mail public-UI studies and the implementations were done in the same sessions.
  The fresh-context AI audit found no copied expression, but a human clean-room audit of the
  specs and the new Tauri UI against the private study log is still required.
