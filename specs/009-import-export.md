# Behavior: MIG-001 — Import and export

Status: draft (study needed)
Standards: RFC 5322, MBOX (mboxrd), Maildir
Study evidence: `study/mig-001/` (private)

## Goal

A user can move mail in and out of Corvid using standard formats, and can import a reference
client's public export without Corvid ever parsing its private store.

## Observable behavior

1. Import wizard: choose source (EML files, MBOX, Maildir, a reference client's export folder),
   destination folder/account, duplicate policy.
2. Preview: counts, date range, folder structure, attachments, estimated size.
3. Import runs in the background with progress, pause/cancel, and a resumable journal.
4. Duplicates are detected by Message-ID (fallback: hash of canonical headers/body); the user
   chooses skip/keep both/replace.
5. Folder structure is preserved where the source has it; empty folders are reported.
6. Encoding is preserved (UTF-8, GBK/GB18030, RFC 2047); file names are sanitized.
7. Export produces EML/MBOX with the original bytes where possible; a manifest lists counts and
   hashes.
8. The import report says imported/skipped/failed, with reasons; nothing is silently dropped.

## States

`idle → scanning → preview → importing → done | cancelled | failed`

## Errors

- Corrupt message: skip, report, continue; never abort the whole import for one file.
- Disk full: stop cleanly, keep the journal, resume later.
- Duplicate folder name: merge or rename, user's choice.
- Unsupported source: say so; do not guess a private format.

## Acceptance

- [ ] EML/MBOX/Maildir fixtures: counts, hashes, folder tree, flags, dates, attachments.
- [ ] Duplicate policy: skip/keep both/replace.
- [ ] Cancel mid-import; resume; no duplicates and no loss.
- [ ] GBK/UTF-8/encoded-word names round-trip.
- [ ] Export -> import -> compare counts/hashes.
- [ ] Screenshots: wizard, preview, progress, report.

## Clean-room notes

- Only standard formats and the reference client's **public export**; never its private store.
- Fixtures are synthetic or openly licensed; no real personal mail.

## Open questions for study

- Which export formats the reference client offers (EML/MBOX/CSV) and how it names folders.
- How it handles duplicates on import.
- Whether it preserves flags and dates in the export.
