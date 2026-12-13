use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use corvid_core_mail::{OutgoingAttachment, OutgoingMessage, Security, build};
use corvid_core_store::send::{send_and_save, send_and_save_with};
use corvid_core_store::{Credential, SmtpSettings, Store};
use tempfile::tempdir;

/// A fake ESMTP server that accepts one message and records the commands and body.
fn start_smtp_server() -> (u16, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let captured = Arc::new(Mutex::new(Vec::new()));
    let captured_for_server = Arc::clone(&captured);
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer.write_all(b"220 fake ESMTP\r\n").expect("greeting");
        let mut in_data = false;
        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            if in_data {
                if line == "." {
                    in_data = false;
                    writer.write_all(b"250 queued\r\n").expect("queued");
                } else {
                    captured_for_server.lock().expect("lock").push(line);
                }
                continue;
            }
            captured_for_server.lock().expect("lock").push(line.clone());
            let upper = line.to_ascii_uppercase();
            if upper.starts_with("EHLO") {
                writer
                    .write_all(b"250-fake\r\n250 SIZE 1048576\r\n")
                    .expect("ehlo");
            } else if upper.starts_with("AUTH PLAIN") {
                writer.write_all(b"235 authenticated\r\n").expect("auth");
            } else if upper.starts_with("AUTH XOAUTH2") {
                use base64::Engine as _;
                let encoded = line.split_whitespace().nth(2).expect("xoauth2 token");
                let decoded = base64::engine::general_purpose::STANDARD
                    .decode(encoded)
                    .expect("base64");
                assert_eq!(
                    String::from_utf8(decoded).expect("utf8"),
                    "user=alice@example.test\u{1}auth=Bearer token-123\u{1}\u{1}"
                );
                writer.write_all(b"235 authenticated\r\n").expect("auth");
            } else if upper.starts_with("MAIL FROM") || upper.starts_with("RCPT TO") {
                writer.write_all(b"250 ok\r\n").expect("ok");
            } else if upper == "DATA" {
                in_data = true;
                writer.write_all(b"354 end with .\r\n").expect("data");
            } else if upper == "QUIT" {
                writer.write_all(b"221 bye\r\n").expect("bye");
                break;
            } else {
                writer.write_all(b"250 ok\r\n").expect("ok");
            }
        }
    });
    (port, captured, handle)
}

#[test]
fn sends_with_auth_and_saves_a_sent_copy() {
    let (port, captured, handle) = start_smtp_server();
    let dir = tempdir().expect("temp dir");
    let store = Store::open(dir.path().join("mail.db"), dir.path().join("eml")).expect("store");
    let account = store
        .add_account("alice@example.test", "Alice")
        .expect("account");

    let message = OutgoingMessage {
        from: "Alice <alice@example.test>".to_owned(),
        to: vec!["Bob <bob@example.test>".to_owned()],
        cc: Vec::new(),
        subject: "Sent hello".to_owned(),
        date: None,
        message_id: None,
        body_text: "Hello from the send test.".to_owned(),
        body_html: None,
        attachments: vec![OutgoingAttachment {
            file_name: "notes.txt".to_owned(),
            content_type: "text/plain".to_owned(),
            data: b"attached bytes".to_vec(),
        }],
    };
    let raw = build(&message).expect("build");
    let settings = SmtpSettings {
        account_id: account,
        host: "127.0.0.1".to_owned(),
        port,
        security: "plaintext".to_owned(),
        username: "alice@example.test".to_owned(),
    };

    send_and_save(
        &store,
        account,
        &settings,
        Security::Plaintext,
        "secret",
        "alice@example.test",
        &["bob@example.test".to_owned()],
        &raw,
    )
    .expect("send");
    handle.join().expect("server");

    let commands = captured.lock().expect("lock");
    assert!(
        commands.iter().any(|line| line.starts_with("AUTH PLAIN ")),
        "the server must see AUTH PLAIN: {commands:?}"
    );
    assert!(
        commands
            .iter()
            .any(|line| line == "MAIL FROM:<alice@example.test>")
    );
    assert!(
        commands
            .iter()
            .any(|line| line == "RCPT TO:<bob@example.test>")
    );
    assert!(commands.iter().any(|line| line == "Subject: Sent hello"));
    assert!(
        commands
            .iter()
            .any(|line| { line == "Content-Disposition: attachment; filename=\"notes.txt\"" })
    );
    // base64("attached bytes")
    assert!(commands.iter().any(|line| line == "YXR0YWNoZWQgYnl0ZXM="));
    drop(commands);

    let sent = store
        .list_folders(account)
        .expect("folders")
        .into_iter()
        .find(|folder| folder.role == "sent")
        .expect("Sent folder");
    let messages = store.list_messages(sent.id, 10).expect("messages");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].subject, "Sent hello");
}

#[test]
fn sends_with_xoauth2_and_saves_a_sent_copy() {
    let (port, captured, handle) = start_smtp_server();
    let dir = tempdir().expect("temp dir");
    let store = Store::open(dir.path().join("mail.db"), dir.path().join("eml")).expect("store");
    let account = store
        .add_account("alice@example.test", "Alice")
        .expect("account");

    let message = OutgoingMessage {
        from: "Alice <alice@example.test>".to_owned(),
        to: vec!["Bob <bob@example.test>".to_owned()],
        cc: Vec::new(),
        subject: "OAuth send".to_owned(),
        date: None,
        message_id: None,
        body_text: "Hello with a Bearer token.".to_owned(),
        body_html: None,
        attachments: Vec::new(),
    };
    let raw = build(&message).expect("build");
    let settings = SmtpSettings {
        account_id: account,
        host: "127.0.0.1".to_owned(),
        port,
        security: "plaintext".to_owned(),
        username: "alice@example.test".to_owned(),
    };

    send_and_save_with(
        &store,
        account,
        &settings,
        Security::Plaintext,
        &Credential::OAuthBearer("token-123".to_owned()),
        "alice@example.test",
        &["bob@example.test".to_owned()],
        &raw,
    )
    .expect("send");
    handle.join().expect("server");

    let commands = captured.lock().expect("lock");
    assert!(
        commands
            .iter()
            .any(|line| line.starts_with("AUTH XOAUTH2 ")),
        "the server must see AUTH XOAUTH2: {commands:?}"
    );
    drop(commands);

    let sent = store
        .list_folders(account)
        .expect("folders")
        .into_iter()
        .find(|folder| folder.role == "sent")
        .expect("Sent folder");
    assert_eq!(store.list_messages(sent.id, 10).expect("messages").len(), 1);
}

/// The same application path with no AUTH against Mailpit, then read Mailpit's HTTP API to prove
/// the message reached the server. Ignored by default so CI without the lab stays green.
#[test]
#[ignore = "needs the local mail lab (Mailpit on 127.0.0.1:1025)"]
fn sends_without_auth_to_mailpit_and_saves_a_copy() {
    let dir = tempdir().expect("temp dir");
    let store = Store::open(dir.path().join("mail.db"), dir.path().join("eml")).expect("store");
    let account = store
        .add_account("alice@example.test", "Alice")
        .expect("account");

    let subject = "Corvid send_and_save lab";
    let message = OutgoingMessage {
        from: "Alice <alice@example.test>".to_owned(),
        to: vec!["Bob <bob@example.test>".to_owned()],
        cc: Vec::new(),
        subject: subject.to_owned(),
        date: None,
        message_id: None,
        body_text: "Hello from the local mail lab.".to_owned(),
        body_html: None,
        attachments: Vec::new(),
    };
    let raw = build(&message).expect("build");
    let settings = SmtpSettings {
        account_id: account,
        host: "127.0.0.1".to_owned(),
        port: 1025,
        security: "plaintext".to_owned(),
        username: String::new(),
    };

    send_and_save(
        &store,
        account,
        &settings,
        Security::Plaintext,
        "",
        "alice@example.test",
        &["bob@example.test".to_owned()],
        &raw,
    )
    .expect("send");

    let mut http = std::net::TcpStream::connect("127.0.0.1:8025").expect("connect mailpit http");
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

    let sent = store
        .list_folders(account)
        .expect("folders")
        .into_iter()
        .find(|folder| folder.role == "sent")
        .expect("Sent folder");
    assert_eq!(store.list_messages(sent.id, 10).expect("messages").len(), 1);
}
