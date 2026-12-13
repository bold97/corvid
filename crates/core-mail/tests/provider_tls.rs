//! Real TLS handshakes against public mail servers. Ignored by default; run by hand:
//!
//!   cargo test -p corvid-core-mail --test provider_tls -- --ignored
//!
//! These do not authenticate and do not touch a mailbox: IMAP reads the greeting and CAPABILITY;
//! SMTP reads the greeting and sends EHLO. They prove certificate verification and STARTTLS work
//! against a real deployment.

use std::time::Duration;

use corvid_core_mail::{ImapClient, Security, SmtpClient};

#[test]
#[ignore = "needs network access to imap.gmail.com"]
fn imaps_handshake_and_capability() {
    let mut client = ImapClient::connect_with(
        "imap.gmail.com",
        993,
        Security::ImplicitTls,
        Duration::from_secs(15),
    )
    .expect("connect imap");
    let capabilities = client.capability().expect("capability");
    assert!(!capabilities.is_empty());
    let _ = client.logout();
}

#[test]
#[ignore = "needs network access to smtp.gmail.com"]
fn smtps_handshake_and_ehlo() {
    let mut client = SmtpClient::connect_with(
        "smtp.gmail.com",
        465,
        Security::ImplicitTls,
        Duration::from_secs(15),
    )
    .expect("connect smtp");
    let capabilities = client.ehlo("corvid.test").expect("ehlo");
    assert!(!capabilities.is_empty());
    let _ = client.quit();
}

#[test]
#[ignore = "needs network access to smtp.gmail.com"]
fn smtp_starttls_handshake() {
    let mut client = SmtpClient::connect_with(
        "smtp.gmail.com",
        587,
        Security::StartTls,
        Duration::from_secs(15),
    )
    .expect("connect smtp starttls");
    let capabilities = client.ehlo("corvid.test").expect("ehlo");
    assert!(!capabilities.is_empty());
    let _ = client.quit();
}
