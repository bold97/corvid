//! Reply, reply-all, and forward drafts derived from the message in the reading pane.
//!
//! These are pure functions: no egui, no store access. Subject prefixing, own-address filtering,
//! recipient deduplication, quoting, and attachment forwarding are tested without a window.

use std::collections::HashSet;

use corvid_core_mail::{Address, OutgoingAttachment, ParsedMessage};

/// Keep a reply small enough for the composer even when the original is huge.
const MAX_QUOTED_CHARS: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplyMode {
    Reply,
    ReplyAll,
    Forward,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplyDraft {
    pub to: Vec<String>,
    pub cc: Vec<String>,
    pub subject: String,
    pub body: String,
    pub attachments: Vec<OutgoingAttachment>,
}

/// Build the composer fields for `mode`. `own_address` is the account's address; it is never
/// added to To or Cc in a reply-all.
pub fn compose_reply(reader: &ParsedMessage, mode: ReplyMode, own_address: &str) -> ReplyDraft {
    let subject = match mode {
        ReplyMode::Reply | ReplyMode::ReplyAll => with_prefix(&reader.subject, "Re:"),
        ReplyMode::Forward => with_prefix(&reader.subject, "Fwd:"),
    };

    let (body, attachments) = match mode {
        ReplyMode::Reply | ReplyMode::ReplyAll => (quote_reply(reader), Vec::new()),
        ReplyMode::Forward => (forward_block(reader), forwarded_attachments(reader)),
    };

    let mut to = Vec::new();
    let mut cc = Vec::new();
    let mut seen = HashSet::new();
    match mode {
        ReplyMode::Reply => {
            if let Some(sender) = reader.from.first() {
                push_recipient(&mut to, &mut seen, sender, own_address);
            }
        }
        ReplyMode::ReplyAll => {
            if let Some(sender) = reader.from.first() {
                push_recipient(&mut to, &mut seen, sender, own_address);
            }
            for address in &reader.to {
                push_recipient(&mut to, &mut seen, address, own_address);
            }
            for address in &reader.cc {
                push_recipient(&mut cc, &mut seen, address, own_address);
            }
        }
        ReplyMode::Forward => {}
    }

    ReplyDraft {
        to,
        cc,
        subject,
        body,
        attachments,
    }
}

/// Put a signature above a new body or a reply's quote. An empty signature leaves the body alone.
pub fn with_signature(body: &str, signature: &str) -> String {
    let signature = signature.trim_end();
    if signature.trim().is_empty() {
        return body.to_owned();
    }
    if body.trim().is_empty() {
        return format!("{signature}\n");
    }
    format!("{signature}\n\n{}", body.trim_start_matches('\n'))
}

fn push_recipient(
    list: &mut Vec<String>,
    seen: &mut HashSet<String>,
    address: &Address,
    own_address: &str,
) {
    if address.email.eq_ignore_ascii_case(own_address) {
        return;
    }
    if !seen.insert(address.email.to_ascii_lowercase()) {
        return;
    }
    list.push(address_label(address));
}

fn address_label(address: &Address) -> String {
    match address
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        Some(name) => format!("{name} <{}>", address.email),
        None => address.email.clone(),
    }
}

fn with_prefix(subject: &str, prefix: &str) -> String {
    let lower = subject.trim_start().to_ascii_lowercase();
    let already = match prefix {
        "Re:" => lower.starts_with("re:"),
        _ => lower.starts_with("fwd:") || lower.starts_with("fw:"),
    };
    if already {
        subject.to_owned()
    } else if subject.trim().is_empty() {
        prefix.to_owned()
    } else {
        format!("{prefix} {subject}")
    }
}

fn quote_reply(reader: &ParsedMessage) -> String {
    let sender = reader.from.first().map(address_label).unwrap_or_default();
    let date = reader.date.as_deref().unwrap_or("an unknown date");
    let mut quoted = String::new();
    let mut chars = 0usize;
    for line in reader.body_text.as_deref().unwrap_or("").lines() {
        let extra = line.chars().count() + 3; // "> " and "\n"
        if chars + extra > MAX_QUOTED_CHARS {
            break;
        }
        quoted.push_str("> ");
        quoted.push_str(line);
        quoted.push('\n');
        chars += extra;
    }
    if quoted.is_empty() {
        quoted.push_str("> (no plain-text body)\n");
    }
    format!("\n\nOn {date}, {sender} wrote:\n{quoted}")
}

fn forward_block(reader: &ParsedMessage) -> String {
    let from = reader
        .from
        .iter()
        .map(address_label)
        .collect::<Vec<_>>()
        .join(", ");
    let to = reader
        .to
        .iter()
        .map(address_label)
        .collect::<Vec<_>>()
        .join(", ");
    let date = reader.date.as_deref().unwrap_or("");
    let body = reader
        .body_text
        .as_deref()
        .unwrap_or("(no plain-text body)");
    format!(
        "\n\n---------- Forwarded message ----------\nFrom: {from}\nDate: {date}\nSubject: {}\nTo: {to}\n\n{body}",
        reader.subject
    )
}

fn forwarded_attachments(reader: &ParsedMessage) -> Vec<OutgoingAttachment> {
    reader
        .attachments
        .iter()
        .map(|attachment| OutgoingAttachment {
            file_name: if attachment.name.trim().is_empty() {
                "attachment".to_owned()
            } else {
                attachment.name.clone()
            },
            content_type: if attachment.content_type.trim().is_empty() {
                "application/octet-stream".to_owned()
            } else {
                attachment.content_type.clone()
            },
            data: attachment.data.clone(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use corvid_core_mail::Attachment;

    fn reader() -> ParsedMessage {
        ParsedMessage {
            message_id: Some("<original@example.test>".to_owned()),
            subject: "Hello".to_owned(),
            from: vec![Address {
                name: Some("Alice".to_owned()),
                email: "alice@example.test".to_owned(),
            }],
            to: vec![
                Address {
                    name: Some("Me".to_owned()),
                    email: "me@example.test".to_owned(),
                },
                Address {
                    name: Some("Carol".to_owned()),
                    email: "carol@example.test".to_owned(),
                },
            ],
            cc: vec![
                Address {
                    name: None,
                    email: "alice@example.test".to_owned(),
                },
                Address {
                    name: Some("Dave".to_owned()),
                    email: "dave@example.test".to_owned(),
                },
            ],
            date: Some("2026-12-12T10:00:00+00:00".to_owned()),
            body_text: Some("line one\nline two".to_owned()),
            body_html: None,
            attachments: Vec::new(),
        }
    }

    #[test]
    fn reply_targets_the_sender_and_quotes_the_body() {
        let draft = compose_reply(&reader(), ReplyMode::Reply, "me@example.test");
        assert_eq!(draft.to, vec!["Alice <alice@example.test>"]);
        assert!(draft.cc.is_empty());
        assert_eq!(draft.subject, "Re: Hello");
        assert!(draft.body.contains("Alice <alice@example.test> wrote:"));
        assert!(draft.body.contains("> line one"));
        assert!(draft.body.contains("> line two"));
    }

    #[test]
    fn reply_all_deduplicates_and_skips_own_address() {
        let draft = compose_reply(&reader(), ReplyMode::ReplyAll, "ME@example.test");
        assert_eq!(
            draft.to,
            vec!["Alice <alice@example.test>", "Carol <carol@example.test>"]
        );
        assert_eq!(draft.cc, vec!["Dave <dave@example.test>"]);
    }

    #[test]
    fn does_not_double_the_subject_prefix() {
        let mut original = reader();
        original.subject = "RE: Hello".to_owned();
        let draft = compose_reply(&original, ReplyMode::Reply, "me@example.test");
        assert_eq!(draft.subject, "RE: Hello");

        original.subject = "Fwd: Hello".to_owned();
        let draft = compose_reply(&original, ReplyMode::Forward, "me@example.test");
        assert_eq!(draft.subject, "Fwd: Hello");
    }

    #[test]
    fn forward_includes_headers_body_and_attachments() {
        let mut original = reader();
        original.attachments = vec![Attachment {
            name: "notes.txt".to_owned(),
            content_type: "text/plain".to_owned(),
            size: 5,
            content_id: None,
            data: b"hello".to_vec(),
        }];
        let draft = compose_reply(&original, ReplyMode::Forward, "me@example.test");
        assert!(draft.to.is_empty());
        assert_eq!(draft.subject, "Fwd: Hello");
        assert!(
            draft
                .body
                .contains("---------- Forwarded message ----------")
        );
        assert!(draft.body.contains("From: Alice <alice@example.test>"));
        assert!(draft.body.contains("line two"));
        assert_eq!(draft.attachments.len(), 1);
        assert_eq!(draft.attachments[0].file_name, "notes.txt");
        assert_eq!(draft.attachments[0].data, b"hello");
    }

    #[test]
    fn signature_is_added_above_the_quote() {
        let mut original = reader();
        original.body_text = Some("quoted line".to_owned());
        let draft = compose_reply(&original, ReplyMode::Reply, "me@example.test");
        let body = with_signature(&draft.body, "Corvid\n-- \nme@example.test");
        assert!(body.starts_with("Corvid\n-- \nme@example.test\n\nOn "));
        assert!(body.contains("> quoted line"));
    }

    #[test]
    fn empty_signature_leaves_the_body_alone() {
        assert_eq!(with_signature("hello", "  \n\t"), "hello");
        assert_eq!(with_signature("", "Sig"), "Sig\n");
    }

    #[test]
    fn empty_body_still_produces_a_quote() {
        let mut original = reader();
        original.body_text = None;
        let draft = compose_reply(&original, ReplyMode::Reply, "me@example.test");
        assert!(draft.body.contains("(no plain-text body)"));
    }
}
