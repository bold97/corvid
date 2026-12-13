//! Message generation.
//!
//! Builds a plain-text message, a `multipart/alternative` (text + HTML), or a `multipart/mixed`
//! with base64 attachments. Addresses and headers are validated for CR/LF injection; a non-ASCII
//! subject is RFC 2047 encoded; a non-ASCII attachment name uses RFC 2231. HTML is the caller's
//! safe subset; `corvid-core-security` sanitizes it before send. DKIM and S/MIME come later.

use std::path::Path;

use base64::Engine as _;

/// A file the composer attaches. Header fields are generated from the name; the bytes stay here,
/// so a file path never reaches the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingAttachment {
    pub file_name: String,
    pub content_type: String,
    pub data: Vec<u8>,
}

/// A message the composer wants to send. Bcc is intentionally absent: it belongs to the SMTP
/// envelope, never to the message headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingMessage {
    /// `Alice <alice@example.test>` or `alice@example.test`.
    pub from: String,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    /// RFC 2822 date, when the caller wants to pin it. The SMTP layer may add one otherwise.
    pub date: Option<String>,
    /// `<id@example.test>`, when the caller wants to pin it.
    pub message_id: Option<String>,
    pub body_text: String,
    pub body_html: Option<String>,
    pub attachments: Vec<OutgoingAttachment>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ComposeError {
    #[error("header injection or invalid address in {0}")]
    InvalidHeader(&'static str),
    #[error("a message needs at least one To or Cc recipient")]
    NoRecipients,
    #[error("invalid attachment: {0}")]
    InvalidAttachment(String),
}

/// Best-effort content type from the file extension. Unknown files are `application/octet-stream`;
/// a wrong type is harmless because the bytes are base64 and never interpreted here.
pub fn content_type_for(file_name: &str) -> &'static str {
    match Path::new(file_name)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("txt") => "text/plain",
        Some("html" | "htm") => "text/html",
        Some("pdf") => "application/pdf",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("zip") => "application/zip",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        _ => "application/octet-stream",
    }
}

/// Build a raw RFC 5322 message with CRLF line endings.
pub fn build(message: &OutgoingMessage) -> Result<Vec<u8>, ComposeError> {
    validate_address("From", &message.from)?;
    for address in &message.to {
        validate_address("To", address)?;
    }
    for address in &message.cc {
        validate_address("Cc", address)?;
    }
    if message.to.is_empty() && message.cc.is_empty() {
        return Err(ComposeError::NoRecipients);
    }
    validate_text("Subject", &message.subject)?;
    if let Some(date) = &message.date {
        validate_text("Date", date)?;
    }
    if let Some(message_id) = &message.message_id {
        validate_text("Message-ID", message_id)?;
    }
    for attachment in &message.attachments {
        validate_attachment(attachment)?;
    }

    let mut output = String::new();
    output.push_str("From: ");
    output.push_str(&message.from);
    output.push_str("\r\n");
    if !message.to.is_empty() {
        output.push_str("To: ");
        output.push_str(&message.to.join(", "));
        output.push_str("\r\n");
    }
    if !message.cc.is_empty() {
        output.push_str("Cc: ");
        output.push_str(&message.cc.join(", "));
        output.push_str("\r\n");
    }
    output.push_str("Subject: ");
    output.push_str(&encode_unstructured(&message.subject));
    output.push_str("\r\n");
    if let Some(date) = &message.date {
        output.push_str("Date: ");
        output.push_str(date);
        output.push_str("\r\n");
    }
    if let Some(message_id) = &message.message_id {
        output.push_str("Message-ID: ");
        output.push_str(message_id);
        output.push_str("\r\n");
    }
    output.push_str("MIME-Version: 1.0\r\n");

    if message.attachments.is_empty() {
        write_body(message, &boundary(message, "body"), &mut output);
    } else {
        let outer = boundary(message, "mixed");
        output.push_str(&format!(
            "Content-Type: multipart/mixed; boundary=\"{outer}\"\r\n\r\n"
        ));
        if message.body_html.is_some() {
            let inner = boundary(message, "alternative");
            output.push_str(&format!(
                "--{outer}\r\nContent-Type: multipart/alternative; boundary=\"{inner}\"\r\n\r\n"
            ));
            write_alternative_parts(message, &inner, &mut output);
            output.push_str(&format!("--{inner}--\r\n"));
        } else {
            output.push_str(&format!(
                "--{outer}\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{}\r\n",
                message.body_text
            ));
        }
        for attachment in &message.attachments {
            let fallback = ascii_fallback_name(&attachment.file_name);
            output.push_str(&format!("--{outer}\r\n"));
            output.push_str(&format!(
                "Content-Type: {}; name=\"{fallback}\"\r\n",
                attachment.content_type
            ));
            output.push_str("Content-Transfer-Encoding: base64\r\n");
            output.push_str(&content_disposition(&attachment.file_name));
            output.push_str("\r\n\r\n");
            output.push_str(&base64_wrapped(&attachment.data));
            output.push_str("\r\n");
        }
        output.push_str(&format!("--{outer}--\r\n"));
    }

    Ok(output.into_bytes())
}

fn write_body(message: &OutgoingMessage, boundary: &str, output: &mut String) {
    if message.body_html.is_some() {
        output.push_str(&format!(
            "Content-Type: multipart/alternative; boundary=\"{boundary}\"\r\n\r\n"
        ));
        write_alternative_parts(message, boundary, output);
        output.push_str(&format!("--{boundary}--\r\n"));
    } else {
        output.push_str(
            "Content-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n",
        );
        output.push_str(&message.body_text);
        output.push_str("\r\n");
    }
}

fn write_alternative_parts(message: &OutgoingMessage, boundary: &str, output: &mut String) {
    output.push_str(&format!(
        "--{boundary}\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{}\r\n",
        message.body_text
    ));
    if let Some(html) = &message.body_html {
        output.push_str(&format!(
            "--{boundary}\r\nContent-Type: text/html; charset=UTF-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n{}\r\n",
            html
        ));
    }
}

fn validate_text(field: &'static str, value: &str) -> Result<(), ComposeError> {
    if value.contains('\r') || value.contains('\n') {
        return Err(ComposeError::InvalidHeader(field));
    }
    Ok(())
}

fn validate_address(field: &'static str, value: &str) -> Result<(), ComposeError> {
    validate_text(field, value)?;
    if !value.contains('@') {
        return Err(ComposeError::InvalidHeader(field));
    }
    Ok(())
}

fn validate_attachment(attachment: &OutgoingAttachment) -> Result<(), ComposeError> {
    if attachment.file_name.contains('\r') || attachment.file_name.contains('\n') {
        return Err(ComposeError::InvalidAttachment(
            "a file name contains a line break".to_owned(),
        ));
    }
    if !valid_content_type(&attachment.content_type) {
        return Err(ComposeError::InvalidAttachment(format!(
            "invalid content type: {}",
            attachment.content_type
        )));
    }
    Ok(())
}

/// `type/subtype`, both RFC 2045 tokens. Parameters are not accepted: the builder owns them.
fn valid_content_type(value: &str) -> bool {
    let mut parts = value.split('/');
    matches!(
        (parts.next(), parts.next(), parts.next()),
        (Some(kind), Some(subtype), None) if valid_token(kind) && valid_token(subtype)
    )
}

fn valid_token(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#' | b'$' | b'&' | b'^' | b'_' | b'.' | b'+' | b'-'
                )
        })
}

/// RFC 2047 encoded-word for a non-ASCII subject. Long subjects may need folding; M1 keeps one
/// word and the SMTP layer can fold later.
fn encode_unstructured(value: &str) -> String {
    if value.is_ascii() {
        return value.to_owned();
    }
    let encoded = base64::engine::general_purpose::STANDARD.encode(value.as_bytes());
    format!("=?UTF-8?B?{encoded}?=")
}

/// A boundary derived from every body and attachment byte, with a tag that keeps the outer
/// `mixed` boundary distinct from the inner `alternative` one.
fn boundary(message: &OutgoingMessage, tag: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    hash_bytes(&mut hash, tag.as_bytes());
    hash_bytes(&mut hash, message.body_text.as_bytes());
    if let Some(html) = &message.body_html {
        hash_bytes(&mut hash, html.as_bytes());
    }
    for attachment in &message.attachments {
        hash_bytes(&mut hash, attachment.file_name.as_bytes());
        hash_bytes(&mut hash, &attachment.data);
    }
    format!("corvid-{hash:016x}")
}

fn hash_bytes(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

/// Base64 with CRLF line endings, wrapped at 76 columns as MIME expects.
fn base64_wrapped(data: &[u8]) -> String {
    let encoded = base64::engine::general_purpose::STANDARD.encode(data);
    let mut output = String::with_capacity(encoded.len() + encoded.len() / 76 * 2 + 2);
    for chunk in encoded.as_bytes().chunks(76) {
        output.push_str(std::str::from_utf8(chunk).unwrap_or_default());
        output.push_str("\r\n");
    }
    output
}

/// A plain ASCII name for the `name` parameter and as a fallback `filename`.
fn ascii_fallback_name(name: &str) -> String {
    let fallback: String = name
        .chars()
        .map(|character| {
            if character.is_ascii()
                && !character.is_control()
                && character != '"'
                && character != '\\'
            {
                character
            } else {
                '_'
            }
        })
        .collect();
    if fallback.trim().is_empty() {
        "attachment".to_owned()
    } else {
        fallback
    }
}

fn content_disposition(name: &str) -> String {
    if name.is_ascii() && !name.contains(['"', '\\']) {
        return format!("Content-Disposition: attachment; filename=\"{name}\"");
    }
    // RFC 2231 continuation form (`filename*0*`). mail-parser decodes the charset/percent
    // encoding for continuations; a bare `filename*=` is not decoded by 0.11. The ASCII
    // fallback stays in the Content-Type `name` parameter.
    format!(
        "Content-Disposition: attachment; filename*0*=UTF-8''{}",
        percent_encode(name)
    )
}

/// RFC 2231 percent-encoding for the `filename*` parameter.
fn percent_encode(value: &str) -> String {
    let mut output = String::new();
    for byte in value.as_bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            )
        {
            output.push(char::from(*byte));
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn plain() -> OutgoingMessage {
        OutgoingMessage {
            from: "Alice <alice@example.test>".to_owned(),
            to: vec!["Bob <bob@example.test>".to_owned()],
            cc: Vec::new(),
            subject: "Hello".to_owned(),
            date: Some("Fri, 12 Dec 2026 10:00:00 +0000".to_owned()),
            message_id: Some("<compose-1@example.test>".to_owned()),
            body_text: "Hello, Bob.".to_owned(),
            body_html: None,
            attachments: Vec::new(),
        }
    }

    #[test]
    fn builds_a_plain_message_that_parses_back() {
        let raw = build(&plain()).expect("build");
        let parsed = parse(&raw).expect("parse");
        assert_eq!(parsed.subject, "Hello");
        assert_eq!(parsed.from[0].email, "alice@example.test");
        assert_eq!(parsed.to[0].email, "bob@example.test");
        assert!(
            parsed
                .body_text
                .as_deref()
                .unwrap_or_default()
                .contains("Hello, Bob.")
        );
        assert!(parsed.body_html.is_none());
    }

    #[test]
    fn builds_a_multipart_alternative() {
        let mut message = plain();
        message.body_html = Some("<p>Hello, <b>Bob</b>.</p>".to_owned());
        let raw = build(&message).expect("build");
        let parsed = parse(&raw).expect("parse");
        assert!(
            parsed
                .body_text
                .as_deref()
                .unwrap_or_default()
                .contains("Hello, Bob.")
        );
        assert!(
            parsed
                .body_html
                .as_deref()
                .unwrap_or_default()
                .contains("<b>Bob</b>")
        );
    }

    #[test]
    fn builds_a_multipart_mixed_with_attachments() {
        let mut message = plain();
        message.body_html = Some("<p>Hello, <b>Bob</b>.</p>".to_owned());
        message.attachments = vec![OutgoingAttachment {
            file_name: "notes.txt".to_owned(),
            content_type: "text/plain".to_owned(),
            data: b"attached bytes".to_vec(),
        }];

        let raw = build(&message).expect("build");
        let parsed = parse(&raw).expect("parse");
        assert!(
            parsed
                .body_text
                .as_deref()
                .unwrap_or_default()
                .contains("Hello, Bob.")
        );
        assert!(
            parsed
                .body_html
                .as_deref()
                .unwrap_or_default()
                .contains("<b>Bob</b>")
        );
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].name, "notes.txt");
        assert_eq!(parsed.attachments[0].content_type, "text/plain");
        assert_eq!(parsed.attachments[0].data, b"attached bytes");
    }

    #[test]
    fn builds_an_attachment_without_html() {
        let mut message = plain();
        message.attachments = vec![OutgoingAttachment {
            file_name: "data.bin".to_owned(),
            content_type: "application/octet-stream".to_owned(),
            data: vec![0, 1, 2, 255],
        }];
        let parsed = parse(&build(&message).expect("build")).expect("parse");
        assert!(
            parsed
                .body_text
                .as_deref()
                .unwrap_or_default()
                .contains("Hello, Bob.")
        );
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].data, vec![0, 1, 2, 255]);
    }

    #[test]
    fn encodes_a_non_ascii_attachment_name() {
        let mut message = plain();
        message.attachments = vec![OutgoingAttachment {
            file_name: "报告.pdf".to_owned(),
            content_type: "application/pdf".to_owned(),
            data: b"%PDF-1.4".to_vec(),
        }];
        let parsed = parse(&build(&message).expect("build")).expect("parse");
        assert_eq!(parsed.attachments.len(), 1);
        assert_eq!(parsed.attachments[0].name, "报告.pdf");
        assert_eq!(parsed.attachments[0].data, b"%PDF-1.4");
    }

    #[test]
    fn encodes_a_non_ascii_subject() {
        let mut message = plain();
        message.subject = "你好，世界".to_owned();
        let raw = build(&message).expect("build");
        let parsed = parse(&raw).expect("parse");
        assert_eq!(parsed.subject, "你好，世界");
    }

    #[test]
    fn rejects_header_injection() {
        let mut message = plain();
        message.subject = "Hi\r\nBcc: evil@example.test".to_owned();
        assert_eq!(build(&message), Err(ComposeError::InvalidHeader("Subject")));

        let mut message = plain();
        message.to = vec!["bob@example.test\r\nBcc: evil@example.test".to_owned()];
        assert_eq!(build(&message), Err(ComposeError::InvalidHeader("To")));
    }

    #[test]
    fn rejects_attachment_header_injection() {
        let mut message = plain();
        message.attachments = vec![OutgoingAttachment {
            file_name: "a.txt\r\nX-Evil: yes".to_owned(),
            content_type: "text/plain".to_owned(),
            data: Vec::new(),
        }];
        assert!(matches!(
            build(&message),
            Err(ComposeError::InvalidAttachment(_))
        ));

        let mut message = plain();
        message.attachments = vec![OutgoingAttachment {
            file_name: "a.txt".to_owned(),
            content_type: "text/plain\r\nX-Evil: yes".to_owned(),
            data: Vec::new(),
        }];
        assert!(matches!(
            build(&message),
            Err(ComposeError::InvalidAttachment(_))
        ));
    }

    #[test]
    fn rejects_a_message_without_recipients() {
        let mut message = plain();
        message.to.clear();
        assert_eq!(build(&message), Err(ComposeError::NoRecipients));
    }
}
