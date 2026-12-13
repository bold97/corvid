# Behavior: 011 — Mail shell layout and navigation

Status: ready for review (shell implemented; zh-Hans/en locale and provider regression pending)
Standards: none for layout; mail operations follow the IMAP/MIME specs
Study evidence: `study/2026-12-13-gmail-ui-01..06` (private; never commit)

## Goal

A person can scan a mailbox, open a message, act on it, and start a new message without leaving the
main window, using a three-region shell and a small keyboard subset.

## Observable behavior

1. **Shell.** The window has a navigation sidebar, a message list, and a resizable reading pane.
   The sidebar contains the account selector, a primary compose action, and the folders of the
   selected account. A top bar holds the menus, global search, and connection actions. A status
   bar shows progress and the undo action.
2. **Global search.** Entering a query and pressing Enter or the Search button replaces the message
   list with results across the selected account. Clear returns to the current folder. `/` focuses
   the search field when no text field has focus.
3. **Message list.** Each row shows the sender, subject, a body snippet, and the message date. An
   unread row is emphasized. A flag control in the row toggles `\Flagged` locally and on the
   server, using the existing flag-update path. Selecting a row opens it in the reading pane.
4. **Reading pane.** The pane shows an action row (reply, reply all, forward, read/unread, flag,
   move, delete), the subject as a heading, sender, recipients, date, attachments, and the
   sanitized body or a safe text fallback. Actions behave exactly as their existing toolbar
   counterparts.
5. **Compose.** The compose action opens a resizable panel anchored to the bottom-right of the
   window. It contains To, Cc, Subject, a multiline body, an attachments field, Save draft, Send,
   and Close. Closing the panel leaves the draft fields in memory; reopening Compose starts a new
   message. If the composer already holds content, Compose, Reply, and Forward keep it and report
   that a draft is open instead of overwriting it. Existing send/save behavior is unchanged.
6. **Keyboard.** When no text field has focus:
   - `j` selects the next (older) message; `k` selects the previous (newer) message.
   - `o` or Enter selects the first message if none is selected; otherwise keeps the selection.
   - `c` opens a new compose panel.
   - `r` replies to the selected message; `f` forwards it.
   - `/` focuses search; `?` opens a shortcut summary.
   With a text field focused, all of the above are typed normally.
7. **Visual system.** Light and dark themes share one original design: layered neutral surfaces,
   a teal accent, rounded controls, comfortable spacing, and readable type. No reference-client
   logos, icons, colors, strings, or pixel layout are used.
8. **No implied features.** Archive, snooze, labels, priority inbox, multiple inboxes, threading,
   and auto-save drafts are not shown or implied. Delete remains the reversible soft delete.

## States

`no account → account + folders → list → selected message (reading) → reply/forward/compose →
sent | draft saved | failed`

## Errors

- No account: compose and empty states point to adding an account; actions that need a message are
  disabled or explain the missing selection.
- Empty folder/search: a plain empty state, not a blank pane.
- Send/save failure: the existing error is shown in the status bar; the draft stays open.

## Acceptance

- [x] Local lab: demo store shows the shell, list rows, reader, and docked compose
      (`docs/screenshots/main-100-dark.png`, `compose-100-dark.png`).
- [ ] Real provider: actions still round-trip through the existing IMAP/SMTP paths.
- [x] UI DPI/theme: main window at 100/125/150/200% DPI in light and dark, composer at 100% in
      both (`tools/dev/screenshot.sh --matrix`).
- [ ] zh-Hans/en locale screenshots; UI strings are not externalized yet.
- [x] Keyboard: `c`, `j`, and `/` were exercised under Xvfb + fluxbox + xdotool; the text-field-focus
      guard is in code (`egui_wants_keyboard_input`).
- [x] Security: list snippets come from the plain-text `search_text` column and are rendered in an
      egui label; the reader uses sanitized/plain text. No HTML executes in either path.
- [ ] `Verified:` / `Not verified:` in the PR.

## Clean-room notes

- Functional patterns only: three regions, a primary compose action, sender/subject/snippet/date
  rows, a reading pane, a docked composer, and a small shortcut set.
- No Google/Gmail names, logos, icons, colors, typography, UI strings, screenshots, or
  pixel-for-pixel layout. All labels are Corvid's own.
- No Gmail DOM, source, assets, or account data were inspected.

## Open questions for study

- Conversation grouping and labels need separate storage/spec work.
- Density presets need measurements at each DPI before shipping.
- Auto-save draft timing and recovery behavior are not designed yet.
