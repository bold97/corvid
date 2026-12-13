# Clean room

Corvid is an independent reimplementation of a familiar desktop mail workflow. It is **not** a
copy of Foxmail, and it is not affiliated with Foxmail or Tencent.

This document is the project's inspection policy. It is **not** an OS sandbox and **not** legal
immunity: you still need permission to examine the reference client, and a lawyer should review
trademark, copyright, trade dress, patent, and EULA questions before a public release.

## Two workspaces, one boundary

```
~/corvid-study/        # private; never committed, never opened by the implementer
  screenshots/
  measurements/
  behavior-notes/
  capture/
  STUDY-LOG.md
  spec-writer/          # spec-writer agent session

~/corvid/              # public build repository
  specs/                # sanitized behavior specs only
  crates/
  docs/
  tools/lab/
```

- The **spec-writer** agent works only in `~/corvid-study/` and writes `specs/<id>.md`.
- The **implementer** works only in `~/corvid/` and reads `specs/`, never `~/corvid-study/`,
  never the reference client, never the study VM.
- A spec may cite evidence ids (`study/<id>/...`) but must not include screenshots, copied text,
  icons, or private file formats.
- If you are the same person doing both roles, use separate sessions and keep the study folder
  outside the git repository. Do not paste screenshots or copied strings into the build repo.

## Allowed / forbidden

| Allowed | Forbidden |
|---|---|
| Public documentation, help pages, public screenshots | Reading the reference client's source, binary, resources, or private database |
| A licensed copy used as a black box | Disassembly, decompilation, debug-attach, patching |
| Visible UI: windows, menus, dialogs, layout, colors, fonts, sizes | Copying icons, artwork, text, screenshots, or pixel-perfect layouts |
| Your own IMAP/SMTP/POP3 test server, observing protocol behavior | MITM/decrypting the reference client's TLS to third-party servers |
| Public standards: RFC 5321/5322/3501/9051/1939/2045-2049/5545/6350 | Reverse-engineering undocumented Tencent protocols |
| The reference client's public export (EML/MBOX) | Parsing its private local store |

## What to record

A behavior spec records:

- Trigger and workflow (in your own words).
- Inputs, states, outputs, errors, edge cases.
- The public standard or provider doc that governs it.
- Measured facts: window size, colors, fonts, spacing (facts, not copies).
- Evidence ids for the screenshots/measurements (kept private).
- Open questions that need more study.

A behavior spec never records:

- Copied UI text or error strings.
- Icons, screenshots, or artwork.
- Pixel-for-pixel layout instructions.
- Private data formats or undocumented protocol details.

## Public-release checklist

1. You own or are permitted to examine the reference client; the EULA and local law allow it.
2. All names, logos, icons, screenshots, and text are original; no Foxmail/Tencent trademarks.
3. `~/corvid-study/`, captures, checks, logs, keys, and test accounts are not in the public repo.
4. Dependencies, build scripts, and generated code are reviewed; supply-chain scan passes.
5. Every user-facing feature was tested manually (not only unit tests).
6. License and attribution are complete; the about page disclaims affiliation.
7. A second person/agent performs an independent clean-room audit of the diff and the assets.
8. Legal review is done. Clean room reduces copyright risk; it does not answer trademark,
   trade dress, patent, or contract questions.

## Branding

- Use an original product name, logo, icon, and visual identity. Do not use "Foxmail" in the
  product name, package name, domain, or installer.
- You may say "imports Foxmail exports" or "a familiar mail workflow" with a clear disclaimer.
- Do not copy the reference client's look and feel closely enough to confuse users. A generic
  three-pane mail layout is fine; its specific visual expression is not.

## If contamination is suspected

If a copied string, icon, screenshot, or private-format detail is found in the build repository:

1. Stop the affected work.
2. Remove the material from the working tree and from git history before publishing.
3. Record what happened and how it was removed in the private study log.
4. Re-derive the behavior from public evidence, or mark the feature unsupported.
5. Re-run the independent audit before the next release.

## Reference

The method is the same one described by ArtCraft's Craft Anything clean-room mode: observable
evidence only; source/binary inspection is a separate, opt-in deep mode that this project does not
use. See <https://craft-anything.com/tutorials/clean-room-safety-legal/>.
