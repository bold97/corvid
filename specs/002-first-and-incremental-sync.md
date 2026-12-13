# Behavior: SYNC-001 — First sync and incremental sync

Status: draft (study needed)
Standards: RFC 3501/9051, RFC 7162 (CONDSTORE/QRESYNC), RFC 2177 (IDLE)
Study evidence: `study/sync-001/` (private)

## Goal

After adding an account, the client lists folders, downloads message metadata and bodies on
demand, and stays current without re-downloading the mailbox.

## Observable behavior

1. First sync lists folders, then fetches headers for the inbox (newest first, paged), then bodies
   when a message is opened.
2. Incremental sync uses `UIDNEXT`, flags, and `QRESYNC`/`CONDSTORE` where available; otherwise a
   UID range fetch.
3. `IDLE` (or polling with backoff) keeps the inbox current; reconnect resumes without duplicates.
4. `UIDVALIDITY` change triggers a resync of that folder, with a visible notice, without losing
   local drafts.
5. Folder hierarchy uses the server delimiter; special folders are mapped by role
   (Inbox/Sent/Drafts/Trash/Junk) and can be remapped.
6. Offline: the list and cached bodies are readable; outgoing mail and flag changes are queued.
7. A cancelled/closed app resumes from persisted state; no full resync unless `UIDVALIDITY`
   changed.

## States

`idle → connecting → listing → fetching_headers → fetching_bodies → idle | offline | failed`

## Errors

- Server `NO`/`BYE`/`UNAVAILABLE`: back off, retry, show a non-blocking status.
- Network loss: offline; retry with backoff; never busy-loop.
- Malformed response: skip the item, log a redacted diagnostic, keep the rest of the folder.
- Quota/rate limit: pause and say when it will retry.

## Acceptance

- [ ] GreenMail/Dovecot: 10k-message mailbox; first sync, reopen, incremental sync.
- [ ] Kill the app mid-sync; reopen; no duplicates and no lost flags.
- [ ] Change `UIDVALIDITY` on the server; folder resyncs with a notice.
- [ ] Disconnect the network during IDLE; reconnect; no duplicate messages.
- [ ] Flags (read/starred/deleted) round-trip.
- [ ] Search/index updates after sync.

## Clean-room notes

- Only public IMAP behavior; no reference-client private sync protocol.
- Test mailbox content is synthetic or openly licensed.

## Open questions for study

- How the reference client pages headers and bodies; what it shows while offline.
- Which special folders it maps by default in Chinese providers.
- How it presents a folder whose `UIDVALIDITY` changed.
