# Privacy policy (draft)

Status: draft for review. This is not legal advice. Fill in the contact and jurisdiction before a
public release. Corvid is a local-first desktop application; it has no Corvid-operated service.

## What Corvid stores on your computer

- Account addresses, display names, folder names, flags, and settings in a local SQLite database.
- Message bodies and attachments as EML files in the data directory shown in the status bar.
- A search index derived from message subjects and bodies, stored in the same SQLite database.
- Optional signatures, rules, and OAuth client settings.
- Saved attachments in the folder you choose; Corvid never chooses one silently.

The data directory is chosen by the app (or `CORVID_DATA_DIR`). The GPUI shell defaults to
`~/.local/share/Corvid` on Linux, `~/Library/Application Support/Corvid` on macOS, and
`%LOCALAPPDATA%\Corvid` on Windows. Deleting that directory removes
local mail data; see "Deleting your data" below for the keychain.

## Credentials

- Passwords, OAuth refresh tokens, and OAuth client secrets are stored in the operating system's
  credential store (Windows Credential Manager, macOS Keychain, Linux Secret Service). They are
  never written to SQLite, logs, screenshots, or the repository.
- A password used for a one-off sync without "Remember password" is kept in memory only.
- Corvid does not operate a login service and never asks you to send credentials to the project.

## Network connections

Corvid connects only to servers you configure or that your provider's OAuth flow uses:

- Your IMAP server, to read mail and synchronize flags/folders.
- Your SMTP server, to send mail.
- Your OAuth provider's token/authorization/revocation endpoints, when OAuth2 is configured.

TLS certificate verification is always on. Plaintext connections are allowed only to loopback
addresses for local testing. Corvid has no telemetry, analytics, advertising, crash reporting, or
cloud sync. Your provider may have its own privacy policy and may log connections independently.

## HTML mail and remote content

HTML is sanitized and rendered as a safe text subset. Scripts, forms, frames, media, and remote
images are removed or reported; remote content is not loaded by default. Links are shown but not
opened automatically.

## Diagnostics and logs

Corvid does not upload diagnostics. The status bar may show local paths and error messages; error
text is designed not to include passwords, tokens, or message bodies. If you share a screenshot or
log for support, review it first.

## Deleting your data

- **File → Remove current account...** deletes the account's local messages, folders, rules,
  settings, and EML files that no other account still references, and removes its OS keychain
  entries (best effort). Mail on the server is not touched. Removing an account is not the same as
  deleting the data directory; the directory may still hold other accounts.
- **Undo delete** keeps a deleted message hidden locally and reversible; **Empty deleted
  messages...** permanently removes hidden local rows.
- Uninstalling the application does not necessarily remove the data directory. Delete it and the
  OS keychain entries separately if you want a full wipe.
- Mail on the server is controlled by your provider, not by Corvid.

## Children, changes, and contact

Corvid is general-purpose software and is not directed at children. Material changes to this
policy will be published with the source repository. Contact: `<add project contact>`.

## Third-party components

Corvid is GPL-3.0-or-later and bundles open-source dependencies under their own licenses; see
`LICENSE` and `ATTRIBUTION.md`. The Gmail interface study used public documentation and official
marketing images for generic layout patterns; no Google account data, assets, or copied
expression are part of the application.
