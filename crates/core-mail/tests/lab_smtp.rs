//! Real-lab SMTP test. Run only when the local mail lab is up:
//!
//!   docker compose -f tools/lab/docker-compose.yml up -d mailpit
//!   cargo test -p corvid-core-mail --test lab_smtp -- --ignored
//!
//! It sends through SMTP to Mailpit (127.0.0.1:1025) and reads the captured message from
//! Mailpit's HTTP API (127.0.0.1:8025). It is ignored by default so CI without the lab stays
//! green.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use corvid_core_mail::{OutgoingMessage, SmtpClient, build};

#[test]
#[ignore = "needs the local mail lab (Mailpit on 127.0.0.1:1025)"]
fn sends_a_message_to_mailpit() {
    let subject = "Corvid lab SMTP";
    let mut client =
        SmtpClient::connect("127.0.0.1", 1025, Duration::from_secs(5)).expect("connect smtp");
    client.ehlo("corvid.test").expect("ehlo");

    let message = OutgoingMessage {
        from: "Alice <alice@example.test>".to_owned(),
        to: vec!["Bob <bob@example.test>".to_owned()],
        cc: Vec::new(),
        subject: subject.to_owned(),
        date: Some("Fri, 12 Dec 2026 10:00:00 +0000".to_owned()),
        message_id: Some("<lab-smtp@example.test>".to_owned()),
        body_text: "Hello from the local mail lab.".to_owned(),
        body_html: Some("<p>Hello from the <b>local mail lab</b>.</p>".to_owned()),
        attachments: Vec::new(),
    };
    let raw = build(&message).expect("build message");

    client
        .send("alice@example.test", &["bob@example.test".to_owned()], &raw)
        .expect("send");
    client.quit().expect("quit");

    let mut http = TcpStream::connect("127.0.0.1:8025").expect("connect mailpit http");
    http.set_read_timeout(Some(Duration::from_secs(5)))
        .expect("timeout");
    http.write_all(
        b"GET /api/v1/messages HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
    )
    .expect("request");
    let mut response = String::new();
    http.read_to_string(&mut response).expect("read response");
    assert!(
        response.contains(subject),
        "Mailpit did not show the subject; response: {response}"
    );
}
