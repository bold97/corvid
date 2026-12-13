# Clean-room audit — Gmail public UI study and shell

Date: 2026-12-13
Audited commit: `0507f49` (shell work in `c7a56fe` and `4d91ce4`)
Reviewer: independent fresh-context AI reviewer with read-only access to the public repository.
The reviewer did not open the private study workspace (`~/corvid-study`), access Gmail, or use an
external account. This is an AI review, not a legal opinion, and it is not a substitute for a human
clean-room audit or lawyer sign-off.

## Scope

- `docs/CLEANROOM.md`, `docs/LEGAL-REVIEW.md`, `docs/PRIVACY.md`
- `specs/011-mail-shell-layout.md` and the shell-related draft specs
- `crates/ui/src/main.rs` (shell, list, reader, composer, theme, shortcuts)
- `README.md`, `CHANGELOG.md`
- `docs/screenshots/main-100-dark.png`, `main-100-light.png`, `main-200-light.png`,
  `compose-100-dark.png`

## Verdict

**CLEAN WITH NOTES.** No copied Gmail/Google expression was found. The spec is behavior-only and
the screenshots read as a generic default-egui three-pane mail client. No Gmail logos, icons,
marketing images, distinctive strings, colors, typography, or pixel layout are present in the
tracked tree or history.

## Findings and disposition

| Severity | Finding | Disposition |
|---|---|---|
| Medium (process) | The study and implementation were done in one session, contrary to the separate-role rule in `docs/CLEANROOM.md`. | Disclosed in `docs/LEGAL-REVIEW.md`; this fresh-context audit found no copied expression. A human clean-room audit is still required. |
| Low (trade dress) | The bottom-right composer and the `j/k/o/c/r/f/?` shortcut set are Gmail-associated functional patterns. | Allowed as functional behavior; rendered with default egui chrome. Confusion risk assessed as low. |
| Low (docs) | Draft specs 004/007 described autosave, offline outbox, labels, and regex as if implemented. | Specs now mark unimplemented items and remove the label action (Corvid has folders). |
| Low (wording) | Privacy policy said the study used documentation only, while the legal checklist also mentions official marketing images. | Privacy policy now names public documentation and official marketing images, and confirms no assets ship. |
| Low (evidence) | Spec 011 cited renamed screenshots and its status contradicted the completed DPI/theme matrix. | Screenshot names and status corrected. |
| Low (hygiene) | `.gitignore` hid in-repo study paths even though evidence must live outside the repo. | Removed those ignore entries so accidental captures appear in `git status`. |

## Residual risk

- Gmail's UI is Google copyright/trade dress; functional patterns are lower risk than visual
  copying, but a lawyer must review branding, trade dress, and provider terms before release.
- The public spec cites private evidence ids; the ids are allowed by `docs/CLEANROOM.md`, and the
  evidence itself is not in the repository.
- No trademark search has been run.
