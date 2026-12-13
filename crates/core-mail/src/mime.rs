//! MIME parsing for Corvid.
//!
//! The parser is deliberately conservative: it returns owned data, never executes anything, and
//! leaves HTML sanitization to `corvid-core-security`. A message that cannot be parsed returns
//! [`MimeError::Parse`]; callers keep the raw bytes so nothing is lost.

use mail_parser::{Address as MailAddress, MessageParser, MimeHeaders};
use serde::{Deserialize, Serialize};

/// A single address, with the display name the sender wrote (if any).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub name: Option<String>,
    pub email: String,
}

/// An attachment: a regular attachment, an inline binary part, or a nested message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attachment {
    pub name: String,
    pub content_type: String,
    pub size: usize,
    pub content_id: Option<String>,
    pub data: Vec<u8>,
}

/// The fields Corvid needs from a message. Bodies are decoded text; HTML is not sanitized here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedMessage {
    pub message_id: Option<String>,
    pub subject: String,
    pub from: Vec<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    /// RFC 3339, when the message carries a parseable Date header.
    pub date: Option<String>,
    pub body_text: Option<String>,
    pub body_html: Option<String>,
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MimeError {
    #[error("the message could not be parsed")]
    Parse,
}

/// Parse a raw RFC 5322/MIME message.
pub fn parse(raw: &[u8]) -> Result<ParsedMessage, MimeError> {
    let message = MessageParser::default()
        .parse(raw)
        .ok_or(MimeError::Parse)?;

    // mail-parser synthesizes the missing alternative (text from HTML, or HTML from text). Use
    // the root part to tell what the message actually carried, so a plain-text message does not
    // look like it has an HTML body.
    let root = message.root_part();
    let has_html = root.is_text_html() || (root.is_multipart() && message.html_body_count() > 0);
    let has_text = (root.is_text() && !root.is_text_html())
        || (root.is_multipart() && message.text_body_count() > 0);

    Ok(ParsedMessage {
        message_id: message.message_id().map(ToOwned::to_owned),
        subject: message.subject().unwrap_or_default().to_owned(),
        from: convert_addresses(message.from()),
        to: convert_addresses(message.to()),
        cc: convert_addresses(message.cc()),
        date: message.date().map(|date| date.to_rfc3339()),
        body_text: if has_text {
            message.body_text(0).map(|text| text.into_owned())
        } else {
            None
        },
        body_html: if has_html {
            message.body_html(0).map(|html| html.into_owned())
        } else {
            None
        },
        attachments: message.attachments().map(convert_attachment).collect(),
    })
}

fn convert_addresses(address: Option<&MailAddress<'_>>) -> Vec<Address> {
    let Some(address) = address else {
        return Vec::new();
    };
    address
        .iter()
        .map(|addr| Address {
            name: addr.name().map(ToOwned::to_owned),
            email: addr.address().unwrap_or_default().to_owned(),
        })
        .collect()
}

fn convert_attachment(part: &mail_parser::MessagePart<'_>) -> Attachment {
    let content_type = part
        .content_type()
        .map(|content_type| match content_type.subtype() {
            Some(subtype) => format!("{}/{}", content_type.ctype(), subtype),
            None => content_type.ctype().to_owned(),
        })
        .unwrap_or_else(|| "application/octet-stream".to_owned());

    let name = part
        .content_disposition()
        .and_then(|disposition| disposition.attribute("filename"))
        .or_else(|| {
            part.content_type()
                .and_then(|content_type| content_type.attribute("name"))
        })
        .unwrap_or("attachment")
        .to_owned();

    Attachment {
        name,
        content_type,
        size: part.len(),
        content_id: part.content_id().map(ToOwned::to_owned),
        data: part.contents().to_vec(),
    }
}
