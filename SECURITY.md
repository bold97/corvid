# Security

Please report security problems privately, not in a public issue. Use GitHub's
**Report a vulnerability** form once the repository is public, or the contact in the release
notes. Say what you found, how to reproduce it, and which version you used.

## What matters most here

- **Mail content is hostile.** HTML, headers, attachments, calendar invites, and vCards are
  untrusted. The client sanitizes HTML, blocks remote content by default, and never runs scripts.
- **Credentials.** Passwords and OAuth tokens live in the OS keychain. TLS verification is on;
  there is no plaintext fallback when TLS fails.
- **Protocol input.** IMAP/SMTP responses, MIME boundaries, encoded words, and file names are
  parsed defensively; a malformed message must not crash or escape a folder. POP3 is not
  implemented yet.
- **Updates.** Signing, notarization, and the updater are release gates that are not implemented
  yet; see `docs/RELEASE.md`. Do not trust an unsigned artifact before then.

## Scope

- The desktop client and, once one exists, its installer.
- The local mail lab and test fixtures are not shipped to users; report lab issues as normal bugs.

## Supported versions

During the pre-1.0 preview, only the latest release gets security fixes.

## Disclosure

You will get an answer as soon as possible. A fix is released before the details are made public.
