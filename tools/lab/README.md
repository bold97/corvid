# Local mail lab

A deterministic, local mail environment for development and CI. No real accounts, no real mail.

## Start

```bash
docker compose -f tools/lab/docker-compose.yml up -d
docker compose -f tools/lab/docker-compose.yml logs -f greenmail
```

If Docker Hub pulls are unavailable (common in some China-network containers), use the rootless
Dovecot lab instead. It needs no root and no Docker: it downloads Ubuntu packages with
`apt-get download`, assembles a minimal root under `tools/lab/.dovecot`, and runs the real
Dovecot server under proot.

```bash
tools/lab/start-dovecot.sh          # terminal 1; 127.0.0.1:1143, test@example.test / secret
cargo test -p corvid-core-store --test lab_imap -- --ignored   # terminal 2
```

The script seeds one synthetic message into INBOX. It is for local/CI verification only; the
downloaded tree is gitignored. The ignored test covers folder listing, a real UID SEARCH/FETCH,
`UID STORE \Seen`, and an incremental resync without refetching the body.

| Service | Ports | Use |
|---|---|---|
| Mailpit | 1025 SMTP, 8025 HTTP | Send tests; inspect headers/MIME in the web UI |
| GreenMail | 3025 SMTP, 3110 POP3, 3143 IMAP, 3465 SMTPS, 3993 IMAPS, 3995 POP3S | Account add, IMAP/POP3 sync, flags, folders |

GreenMail's test image creates its own test users; read its startup log for the exact names and
passwords, or configure them with `GREENMAIL_OPTS`. Use only accounts you create for testing.

## Suggested first run

1. Add a GreenMail IMAP account in Corvid: host `127.0.0.1`, port `3143`, STARTTLS off for the
   test server (or `3993` with implicit TLS if you configure a test certificate).
2. Send a message through Mailpit's SMTP (1025) to the GreenMail user; or use GreenMail's own
   SMTP.
3. Read the message; check plain/HTML, Chinese encoding, attachment, flags.
4. Compose and send through Mailpit; inspect the captured message.
5. Restart the app; verify incremental sync and no duplicates.

## Faults

The lab is deliberately simple. For slow/partial/disconnecting servers, add a small proxy or a
custom test server in `tools/lab`; keep the fault deterministic and documented.

## Fixtures

Put synthetic or openly licensed EML/MBOX/ICS/vCard files in `tools/lab/fixtures/`. Record the
source and license in `tools/lab/fixtures/SOURCES.txt`. Never commit real personal mail.
