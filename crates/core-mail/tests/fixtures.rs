use std::fs;
use std::path::PathBuf;

use corvid_core_mail::parse;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/lab/fixtures")
        .join(name);
    fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

#[test]
fn parses_plain_text() {
    let message = parse(&fixture("plain.eml")).expect("parse plain.eml");
    assert_eq!(message.subject, "Plain hello");
    // mail-parser returns the Message-ID without the angle brackets.
    assert_eq!(message.message_id.as_deref(), Some("plain-1@example.test"));
    assert_eq!(message.from.len(), 1);
    assert_eq!(message.from[0].email, "alice@example.test");
    assert_eq!(message.from[0].name.as_deref(), Some("Alice"));
    assert!(
        message
            .body_text
            .as_deref()
            .unwrap_or_default()
            .contains("Hello, Bob.")
    );
    assert!(message.attachments.is_empty());
}

#[test]
fn parses_html_and_plain_alternative() {
    let message = parse(&fixture("html.eml")).expect("parse html.eml");
    assert!(
        message
            .body_text
            .as_deref()
            .unwrap_or_default()
            .contains("Hello in plain text")
    );
    let html = message.body_html.as_deref().unwrap_or_default();
    assert!(html.contains("<b>HTML</b>"));
    // The parser does not sanitize; core-security does. The script is still visible here.
    assert!(html.contains("<script>"));
}

#[test]
fn parses_attachment() {
    let message = parse(&fixture("attachment.eml")).expect("parse attachment.eml");
    assert_eq!(message.attachments.len(), 1);
    let attachment = &message.attachments[0];
    assert_eq!(attachment.name, "report.txt");
    assert_eq!(attachment.content_type, "text/plain");
    assert!(attachment.data.starts_with(b"hello attachment"));
}

#[test]
fn decodes_encoded_words() {
    let message = parse(&fixture("encoded-words.eml")).expect("parse encoded-words.eml");
    assert_eq!(message.subject, "你好，世界");
    assert_eq!(message.from[0].name.as_deref(), Some("张三"));
}

#[test]
fn decodes_gbk_body_and_subject() {
    let message = parse(&fixture("gbk.eml")).expect("parse gbk.eml");
    assert_eq!(message.subject, "你好，世界");
    assert_eq!(
        message.body_text.as_deref().unwrap_or_default().trim(),
        "你好，世界"
    );
}

#[test]
fn parses_nested_message_as_attachment() {
    let message = parse(&fixture("nested.eml")).expect("parse nested.eml");
    let forwarded = message
        .attachments
        .iter()
        .find(|attachment| attachment.content_type == "message/rfc822")
        .expect("nested message attachment");
    assert_eq!(forwarded.name, "forwarded.eml");
    assert!(forwarded.data.starts_with(b"From: Carol"));
}

#[test]
fn malformed_message_does_not_panic() {
    let _ = parse(&fixture("malformed.eml"));
}

#[test]
fn long_header_is_kept() {
    let message = parse(&fixture("long-header.eml")).expect("parse long-header.eml");
    assert_eq!(message.subject.len(), 2000);
}
