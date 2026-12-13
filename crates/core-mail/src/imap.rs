//! IMAP client with TLS, STARTTLS, AUTHENTICATE PLAIN/XOAUTH2, UID SEARCH, FETCH, IDLE, and
//! CONDSTORE/QRESYNC.
//!
//! Certificate verification is always on. Plain TCP is allowed only for loopback tests; AUTH over
//! a remote plaintext connection is refused. Fetching one message at a time keeps the literal
//! parsing small and predictable; a batched fetch can come later.

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::time::Duration;

use base64::Engine as _;

use crate::tls::{Security, Transport, connect_tcp, is_loopback, tls_stream};

#[derive(Debug, thiserror::Error)]
pub enum ImapError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("server refused: {0}")]
    Refused(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("TLS error: {0}")]
    Tls(String),
    #[error("plaintext IMAP is only allowed for loopback tests")]
    Insecure,
    #[error("AUTH requires TLS (or a loopback test connection)")]
    InsecureAuth,
}

/// One mailbox from `LIST`, with any special-use attributes (`\Sent`, `\Drafts`, ...).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderListing {
    pub name: String,
    pub attributes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SelectInfo {
    pub exists: usize,
    pub uidvalidity: Option<u32>,
    pub uidnext: Option<u32>,
    /// Present when the server supports CONDSTORE/QRESYNC.
    pub highest_modseq: Option<u64>,
}

/// Result of a QRESYNC `SELECT`: the mailbox state plus changes since the caller's mod-sequence.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QResyncInfo {
    pub select: SelectInfo,
    /// UIDs expunged since the supplied mod-sequence (`VANISHED (EARLIER)`).
    pub vanished: Vec<u32>,
    /// True when a VANISHED range was too large to expand; the caller should compare UID lists.
    pub vanished_overflow: bool,
    /// Flags that changed since the supplied mod-sequence.
    pub flag_updates: Vec<(u32, Vec<String>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedMessage {
    pub uid: u32,
    pub flags: Vec<String>,
    pub size: usize,
    pub raw: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdleEvent {
    Exists(usize),
    Expunge(usize),
    Fetch,
    Other(String),
    Timeout,
    /// The caller's stop flag was set; the client has left IDLE.
    Cancelled,
}

/// How often a cancellable IDLE checks its stop flag while no server data arrives.
const IDLE_POLL_INTERVAL: Duration = Duration::from_secs(1);

pub struct ImapClient {
    reader: Option<BufReader<Transport>>,
    next_tag: u32,
    secure: bool,
    loopback: bool,
    timeout: Duration,
}

impl ImapClient {
    /// Loopback plaintext, for tests and the local lab.
    pub fn connect(host: &str, port: u16, timeout: Duration) -> Result<Self, ImapError> {
        Self::connect_with(host, port, Security::Plaintext, timeout)
    }

    pub fn connect_with(
        host: &str,
        port: u16,
        security: Security,
        timeout: Duration,
    ) -> Result<Self, ImapError> {
        let loopback = is_loopback(host);
        if security == Security::Plaintext && !loopback {
            return Err(ImapError::Insecure);
        }

        let tcp = connect_tcp(host, port, timeout)?;
        tcp.set_read_timeout(Some(timeout))?;
        tcp.set_write_timeout(Some(timeout))?;

        let (transport, secure) = match security {
            Security::Plaintext => (Transport::Plain(tcp), false),
            Security::ImplicitTls => (
                Transport::Tls(Box::new(tls_stream(host, tcp).map_err(ImapError::Tls)?)),
                true,
            ),
            Security::StartTls => (Transport::Plain(tcp), false),
        };

        let mut client = Self {
            reader: Some(BufReader::new(transport)),
            next_tag: 1,
            secure,
            loopback,
            timeout,
        };

        let greeting = client.read_line()?;
        if !(greeting.starts_with("* OK") || greeting.starts_with("* PREAUTH")) {
            return Err(ImapError::Refused(greeting));
        }

        if security == Security::StartTls {
            let capabilities = client.capability()?;
            if !capabilities
                .iter()
                .any(|capability| capability.eq_ignore_ascii_case("STARTTLS"))
            {
                return Err(ImapError::Protocol(
                    "the server does not advertise STARTTLS".to_owned(),
                ));
            }
            client.starttls(host)?;
            let _ = client.capability()?;
        }

        Ok(client)
    }

    pub fn is_secure(&self) -> bool {
        self.secure
    }

    pub fn capability(&mut self) -> Result<Vec<String>, ImapError> {
        let (status, lines) = self.command("CAPABILITY")?;
        self.check_status(&status, &lines)?;
        Ok(lines
            .iter()
            .find_map(|line| line.strip_prefix("* CAPABILITY "))
            .map(|list| list.split_whitespace().map(ToOwned::to_owned).collect())
            .unwrap_or_default())
    }

    pub fn login(&mut self, user: &str, password: &str) -> Result<(), ImapError> {
        self.require_auth_transport()?;
        validate_atom("user", user)?;
        validate_atom("password", password)?;
        let command = format!("LOGIN {} {}", quote(user), quote(password));
        let (status, lines) = self.command(&command)?;
        self.check_status(&status, &lines)
    }

    /// AUTHENTICATE PLAIN with a continuation. Prefer this over LOGIN where the server offers it.
    pub fn authenticate_plain(&mut self, user: &str, password: &str) -> Result<(), ImapError> {
        self.require_auth_transport()?;
        validate_atom("user", user)?;
        validate_atom("password", password)?;

        let tag = self.next_tag();
        self.write_command(&tag, "AUTHENTICATE PLAIN")?;
        let challenge = self.read_line()?;
        if !challenge.starts_with('+') {
            return Err(ImapError::Protocol(format!(
                "expected an AUTHENTICATE continuation, got: {challenge}"
            )));
        }

        let token =
            base64::engine::general_purpose::STANDARD.encode(format!("\0{user}\0{password}"));
        self.write_raw(&format!("{token}\r\n"))?;
        let (status, lines) = self.read_until_tag(&tag)?;
        self.check_status(&status, &lines)
    }

    /// SASL XOAUTH2 (RFC 7628): `user=<user>\x01auth=Bearer <token>\x01\x01`.
    ///
    /// Uses the continuation form, which every server that offers XOAUTH2 accepts. On failure
    /// the server sends a base64 error challenge; an empty line aborts the exchange before the
    /// tagged `NO`. The token is never included in an error message.
    pub fn authenticate_xoauth2(
        &mut self,
        user: &str,
        access_token: &str,
    ) -> Result<(), ImapError> {
        self.require_auth_transport()?;
        validate_atom("user", user)?;
        validate_atom("access token", access_token)?;

        let tag = self.next_tag();
        self.write_command(&tag, "AUTHENTICATE XOAUTH2")?;
        let challenge = self.read_line()?;
        if !challenge.starts_with('+') {
            return Err(ImapError::Protocol(format!(
                "expected an AUTHENTICATE continuation, got: {challenge}"
            )));
        }

        let token = base64::engine::general_purpose::STANDARD
            .encode(format!("user={user}\x01auth=Bearer {access_token}\x01\x01"));
        self.write_raw(&format!("{token}\r\n"))?;

        let mut line = self.read_line()?;
        if line.starts_with('+') {
            // Error challenge: an empty response tells the server to abort.
            self.write_raw("\r\n")?;
            line = self.read_line()?;
        }

        let (status, lines) = if line.starts_with(&format!("{tag} ")) {
            let status = line[tag.len() + 1..]
                .split_whitespace()
                .next()
                .unwrap_or_default()
                .to_ascii_uppercase();
            (status, vec![line])
        } else {
            self.read_until_tag(&tag)?
        };
        self.check_status(&status, &lines)
    }

    /// Mailbox names only, for callers that do not care about special-use attributes.
    pub fn list_folders(&mut self) -> Result<Vec<String>, ImapError> {
        Ok(self
            .list_folders_detailed()?
            .into_iter()
            .map(|folder| folder.name)
            .collect())
    }

    /// `LIST "" "*"` with attributes, so roles do not depend on folder names alone.
    pub fn list_folders_detailed(&mut self) -> Result<Vec<FolderListing>, ImapError> {
        let (status, lines) = self.command("LIST \"\" \"*\"")?;
        self.check_status(&status, &lines)?;
        Ok(lines
            .iter()
            .filter_map(|line| parse_list_line(line))
            .collect())
    }

    pub fn select(&mut self, mailbox: &str) -> Result<SelectInfo, ImapError> {
        validate_atom("mailbox", mailbox)?;
        let (status, lines) = self.command(&format!("SELECT {}", quote(mailbox)))?;
        self.check_status(&status, &lines)?;
        Ok(parse_select_info(&lines))
    }

    /// `SELECT` with the CONDSTORE parameter, so the server reports HIGHESTMODSEQ.
    pub fn select_condstore(&mut self, mailbox: &str) -> Result<SelectInfo, ImapError> {
        validate_atom("mailbox", mailbox)?;
        let (status, lines) = self.command(&format!("SELECT {} (CONDSTORE)", quote(mailbox)))?;
        self.check_status(&status, &lines)?;
        Ok(parse_select_info(&lines))
    }

    /// Enable a server capability for this connection (`ENABLE QRESYNC`).
    pub fn enable(&mut self, capability: &str) -> Result<(), ImapError> {
        validate_atom("capability", capability)?;
        let (status, lines) = self.command(&format!("ENABLE {capability}"))?;
        self.check_status(&status, &lines)
    }

    /// `SELECT` with QRESYNC: the server reports messages expunged or flag-changed since
    /// `modseq`. Call [`ImapClient::enable`] with `QRESYNC` first on this connection.
    pub fn select_qresync(
        &mut self,
        mailbox: &str,
        uidvalidity: u32,
        modseq: u64,
    ) -> Result<QResyncInfo, ImapError> {
        validate_atom("mailbox", mailbox)?;
        let (status, lines) = self.command(&format!(
            "SELECT {} (QRESYNC ({} {}))",
            quote(mailbox),
            uidvalidity,
            modseq
        ))?;
        self.check_status(&status, &lines)?;

        let mut info = QResyncInfo {
            select: parse_select_info(&lines),
            ..QResyncInfo::default()
        };
        for line in &lines {
            if let Some((uids, overflow)) = parse_vanished(line) {
                info.vanished.extend(uids);
                info.vanished_overflow |= overflow;
            } else if line.starts_with("* ")
                && line.contains("FETCH (")
                && let (Some(uid), Some(flags)) = (uid_from(line), flags_from(line))
            {
                info.flag_updates.push((uid, flags));
            }
        }
        Ok(info)
    }

    pub fn search_all_uids(&mut self) -> Result<Vec<u32>, ImapError> {
        self.search_uids("ALL")
    }

    /// UIDs at or above `uid` (`UID SEARCH UID <uid>:*`).
    pub fn search_uids_since(&mut self, uid: u32) -> Result<Vec<u32>, ImapError> {
        self.search_uids(&format!("UID {uid}:*"))
    }

    fn search_uids(&mut self, query: &str) -> Result<Vec<u32>, ImapError> {
        let (status, lines) = self.command(&format!("UID SEARCH {query}"))?;
        self.check_status(&status, &lines)?;
        let mut uids = Vec::new();
        for line in lines {
            if let Some(rest) = line.strip_prefix("* SEARCH ") {
                for token in rest.split_whitespace() {
                    if let Ok(uid) = token.parse::<u32>() {
                        uids.push(uid);
                    }
                }
            }
        }
        Ok(uids)
    }

    /// Wait for one IDLE event, or until the connection's read timeout fires.
    ///
    /// The caller should `SELECT` a mailbox first. A `* OK Still here` keepalive is skipped.
    /// After the event (or timeout) the client sends `DONE` and reads the tagged completion.
    pub fn idle(&mut self) -> Result<IdleEvent, ImapError> {
        let tag = self.begin_idle()?;
        let event = loop {
            match self.read_line() {
                Ok(line) => {
                    if let Some(event) = classify_idle_line(&line) {
                        break event;
                    }
                }
                Err(ImapError::Io(error)) if is_timeout(&error) => break IdleEvent::Timeout,
                Err(error) => return Err(error),
            }
        };
        self.end_idle(&tag)?;
        Ok(event)
    }

    /// Wait for one IDLE event while polling `should_stop` about once a second.
    ///
    /// Unlike [`ImapClient::idle`], which returns `Timeout` when the normal read timeout expires,
    /// this keeps IDLE open across poll timeouts. When `should_stop` returns true the client sends
    /// `DONE`, reads the tagged completion, and returns [`IdleEvent::Cancelled`]. A worker can
    /// therefore stay in IDLE indefinitely without a busy loop.
    pub fn idle_until(&mut self, should_stop: &dyn Fn() -> bool) -> Result<IdleEvent, ImapError> {
        let tag = self.begin_idle()?;
        self.set_read_timeout(Some(IDLE_POLL_INTERVAL))?;
        let event = loop {
            if should_stop() {
                break IdleEvent::Cancelled;
            }
            match self.read_line() {
                Ok(line) => {
                    if let Some(event) = classify_idle_line(&line) {
                        break event;
                    }
                }
                Err(ImapError::Io(error)) if is_timeout(&error) => {}
                Err(error) => {
                    let _ = self.set_read_timeout(Some(self.timeout));
                    return Err(error);
                }
            }
        };
        self.set_read_timeout(Some(self.timeout))?;
        self.end_idle(&tag)?;
        Ok(event)
    }

    fn begin_idle(&mut self) -> Result<String, ImapError> {
        let tag = self.next_tag();
        self.write_command(&tag, "IDLE")?;
        let continuation = self.read_line()?;
        if !continuation.starts_with('+') {
            return Err(ImapError::Protocol(format!(
                "expected an IDLE continuation, got: {continuation}"
            )));
        }
        Ok(tag)
    }

    fn end_idle(&mut self, tag: &str) -> Result<(), ImapError> {
        self.write_raw("DONE\r\n")?;
        let (status, lines) = self.read_until_tag(tag)?;
        self.check_status(&status, &lines)
    }

    fn set_read_timeout(&self, timeout: Option<Duration>) -> Result<(), ImapError> {
        self.reader
            .as_ref()
            .ok_or_else(|| ImapError::Protocol("the IMAP reader is missing".to_owned()))?
            .get_ref()
            .set_read_timeout(timeout)?;
        Ok(())
    }

    /// Add and/or remove flags on one message (`UID STORE ... +FLAGS.SILENT` /
    /// `-FLAGS.SILENT`). The server's untagged FETCH response is not needed, so SILENT avoids it.
    pub fn store_flags(
        &mut self,
        uid: u32,
        add: &[String],
        remove: &[String],
    ) -> Result<(), ImapError> {
        for flag in add.iter().chain(remove) {
            validate_flag(flag)?;
        }
        if !add.is_empty() {
            let (status, lines) = self.command(&format!(
                "UID STORE {uid} +FLAGS.SILENT ({})",
                add.join(" ")
            ))?;
            self.check_status(&status, &lines)?;
        }
        if !remove.is_empty() {
            let (status, lines) = self.command(&format!(
                "UID STORE {uid} -FLAGS.SILENT ({})",
                remove.join(" ")
            ))?;
            self.check_status(&status, &lines)?;
        }
        Ok(())
    }

    /// Copy a message into `mailbox` (`UID COPY`).
    pub fn copy_message(&mut self, uid: u32, mailbox: &str) -> Result<(), ImapError> {
        validate_atom("mailbox", mailbox)?;
        let (status, lines) = self.command(&format!("UID COPY {uid} {}", quote(mailbox)))?;
        self.check_status(&status, &lines)
    }

    /// Move a message into `mailbox`. Uses the MOVE extension when advertised; otherwise COPY,
    /// `+FLAGS.SILENT (\Deleted)`, and `UID EXPUNGE` when UIDPLUS is available. Without UIDPLUS
    /// the message stays `\Deleted` on the server (no plain EXPUNGE, which could remove other
    /// clients' messages).
    pub fn move_message(&mut self, uid: u32, mailbox: &str) -> Result<(), ImapError> {
        validate_atom("mailbox", mailbox)?;
        let capabilities = self.capability()?;
        let has = |name: &str| {
            capabilities
                .iter()
                .any(|capability| capability.eq_ignore_ascii_case(name))
        };

        if has("MOVE") {
            let (status, lines) = self.command(&format!("UID MOVE {uid} {}", quote(mailbox)))?;
            return self.check_status(&status, &lines);
        }

        let (status, lines) = self.command(&format!("UID COPY {uid} {}", quote(mailbox)))?;
        self.check_status(&status, &lines)?;
        let (status, lines) =
            self.command(&format!("UID STORE {uid} +FLAGS.SILENT (\\Deleted)"))?;
        self.check_status(&status, &lines)?;
        if has("UIDPLUS") {
            let (status, lines) = self.command(&format!("UID EXPUNGE {uid}"))?;
            self.check_status(&status, &lines)?;
        }
        Ok(())
    }

    /// Fetch `(UID, FLAGS)` for every message at or above `uid` (`UID FETCH <uid>:* (UID FLAGS)`).
    pub fn fetch_flags_since(&mut self, uid: u32) -> Result<Vec<(u32, Vec<String>)>, ImapError> {
        let (status, lines) = self.command(&format!("UID FETCH {uid}:* (UID FLAGS)"))?;
        self.check_status(&status, &lines)?;
        Ok(parse_flag_updates(&lines))
    }

    /// Fetch only flags changed after `modseq` (CONDSTORE `CHANGEDSINCE`).
    ///
    /// The caller must have selected the mailbox with CONDSTORE/QRESYNC and have a mod-sequence
    /// from that mailbox.
    pub fn fetch_flags_changed_since(
        &mut self,
        modseq: u64,
    ) -> Result<Vec<(u32, Vec<String>)>, ImapError> {
        let (status, lines) = self.command(&format!(
            "UID FETCH 1:* (UID FLAGS) (CHANGEDSINCE {modseq})"
        ))?;
        self.check_status(&status, &lines)?;
        Ok(parse_flag_updates(&lines))
    }

    /// Fetch several messages in one `UID FETCH`: UID, flags, size, and raw body per message.
    ///
    /// The caller's UID set is comma-separated. Each untagged FETCH carries one literal; the
    /// closing `)` and any other untagged lines are ignored. A batch failure is reported as one
    /// error; the caller can retry the same UIDs individually or as a smaller batch.
    pub fn fetch_messages(&mut self, uids: &[u32]) -> Result<Vec<FetchedMessage>, ImapError> {
        if uids.is_empty() {
            return Ok(Vec::new());
        }
        let tag = self.next_tag();
        let set = uids
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        self.write_command(
            &tag,
            &format!("UID FETCH {set} (UID FLAGS RFC822.SIZE BODY.PEEK[])"),
        )?;

        let mut messages = Vec::new();
        loop {
            let line = self.read_line()?;
            if let Some(rest) = line.strip_prefix(&format!("{tag} ")) {
                let status = rest
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_ascii_uppercase();
                self.check_status(&status, std::slice::from_ref(&line))?;
                return Ok(messages);
            }
            let Some(rest) = line.strip_prefix("* ") else {
                continue;
            };
            if !rest.contains("FETCH (") {
                continue;
            }
            let uid = uid_from(&line)
                .ok_or_else(|| ImapError::Protocol("a FETCH response has no UID".to_owned()))?;
            let flags = flags_from(&line).unwrap_or_default();
            let size = size_from(&line).unwrap_or(0);
            if let Some(length) = literal_len(&line) {
                let mut raw = vec![0u8; length];
                self.read_exact(&mut raw)?;
                messages.push(FetchedMessage {
                    uid,
                    flags,
                    size,
                    raw,
                });
            }
        }
    }

    /// Fetch one message's flags, size, and full RFC 822 bytes.
    pub fn fetch_message(&mut self, uid: u32) -> Result<FetchedMessage, ImapError> {
        let tag = self.next_tag();
        self.write_command(
            &tag,
            &format!("UID FETCH {uid} (UID FLAGS RFC822.SIZE BODY.PEEK[])"),
        )?;

        let mut flags = Vec::new();
        let mut size = 0usize;
        let mut raw = None;

        loop {
            let line = self.read_line()?;
            if let Some(rest) = line.strip_prefix(&format!("{tag} ")) {
                let status = rest
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_ascii_uppercase();
                if !status.eq_ignore_ascii_case("OK") {
                    return Err(ImapError::Refused(line));
                }
                break;
            }

            if let Some(parsed) = flags_from(&line) {
                flags = parsed;
            }
            if let Some(parsed) = size_from(&line) {
                size = parsed;
            }

            if let Some(length) = literal_len(&line) {
                let mut data = vec![0u8; length];
                self.read_exact(&mut data)?;
                raw = Some(data);
                continue;
            }
        }

        let raw = raw.ok_or_else(|| {
            ImapError::Protocol(format!("no message body was returned for UID {uid}"))
        })?;
        Ok(FetchedMessage {
            uid,
            flags,
            size,
            raw,
        })
    }

    pub fn logout(&mut self) -> Result<(), ImapError> {
        let (status, lines) = self.command("LOGOUT")?;
        self.check_status(&status, &lines)
    }

    fn starttls(&mut self, host: &str) -> Result<(), ImapError> {
        let (status, lines) = self.command("STARTTLS")?;
        self.check_status(&status, &lines)?;

        let reader = self
            .reader
            .take()
            .ok_or_else(|| ImapError::Protocol("the IMAP reader is missing".to_owned()))?;
        if !reader.buffer().is_empty() {
            return Err(ImapError::Protocol(
                "plaintext bytes were buffered after STARTTLS".to_owned(),
            ));
        }
        let transport = reader.into_inner();
        let tcp = transport
            .into_plain()
            .ok_or_else(|| ImapError::Protocol("the connection is already TLS".to_owned()))?;
        let tls = tls_stream(host, tcp).map_err(ImapError::Tls)?;
        self.reader = Some(BufReader::new(Transport::Tls(Box::new(tls))));
        self.secure = true;
        Ok(())
    }

    fn require_auth_transport(&self) -> Result<(), ImapError> {
        if self.secure || self.loopback {
            Ok(())
        } else {
            Err(ImapError::InsecureAuth)
        }
    }

    fn next_tag(&mut self) -> String {
        let tag = format!("a{:04}", self.next_tag);
        self.next_tag += 1;
        tag
    }

    fn write_command(&mut self, tag: &str, command: &str) -> Result<(), ImapError> {
        self.write_raw(&format!("{tag} {command}\r\n"))
    }

    fn write_raw(&mut self, text: &str) -> Result<(), ImapError> {
        let reader = self
            .reader
            .as_mut()
            .ok_or_else(|| ImapError::Protocol("the IMAP reader is missing".to_owned()))?;
        reader.get_mut().write_all(text.as_bytes())?;
        reader.get_mut().flush()?;
        Ok(())
    }

    fn read_line(&mut self) -> Result<String, ImapError> {
        let mut line = String::new();
        let read = self
            .reader
            .as_mut()
            .ok_or_else(|| ImapError::Protocol("the IMAP reader is missing".to_owned()))?
            .read_line(&mut line)?;
        if read == 0 {
            return Err(ImapError::Protocol(
                "the server closed the connection".to_owned(),
            ));
        }
        Ok(line.trim_end_matches(['\r', '\n']).to_owned())
    }

    fn read_exact(&mut self, buffer: &mut [u8]) -> Result<(), ImapError> {
        self.reader
            .as_mut()
            .ok_or_else(|| ImapError::Protocol("the IMAP reader is missing".to_owned()))?
            .read_exact(buffer)?;
        Ok(())
    }

    fn read_until_tag(&mut self, tag: &str) -> Result<(String, Vec<String>), ImapError> {
        let mut lines = Vec::new();
        loop {
            let line = self.read_line()?;
            if let Some(rest) = line.strip_prefix(&format!("{tag} ")) {
                let status = rest
                    .split_whitespace()
                    .next()
                    .unwrap_or_default()
                    .to_ascii_uppercase();
                lines.push(line);
                return Ok((status, lines));
            }
            lines.push(line);
        }
    }

    fn command(&mut self, command: &str) -> Result<(String, Vec<String>), ImapError> {
        let tag = self.next_tag();
        self.write_command(&tag, command)?;
        self.read_until_tag(&tag)
    }

    fn check_status(&self, status: &str, lines: &[String]) -> Result<(), ImapError> {
        if status.eq_ignore_ascii_case("OK") {
            return Ok(());
        }
        Err(ImapError::Refused(
            lines.last().cloned().unwrap_or_default(),
        ))
    }
}

fn validate_atom(field: &str, value: &str) -> Result<(), ImapError> {
    if value.contains('\r') || value.contains('\n') {
        return Err(ImapError::InvalidInput(format!("{field} contains CR/LF")));
    }
    Ok(())
}

/// Only flag atoms we generate: system flags (`\Seen`) and simple keywords.
fn validate_flag(flag: &str) -> Result<(), ImapError> {
    let valid = !flag.is_empty()
        && flag.len() <= 64
        && flag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'\\' | b'-' | b'_' | b'.'));
    if valid {
        Ok(())
    } else {
        Err(ImapError::InvalidInput(format!("invalid flag: {flag}")))
    }
}

fn quote(value: &str) -> String {
    format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Parse `* LIST (\HasNoChildren \Sent) "/" "Sent Items"` into attributes and a name.
/// Literal mailbox names are not handled yet; quoted names (the common case) are.
fn parse_list_line(line: &str) -> Option<FolderListing> {
    let rest = line.strip_prefix("* LIST ")?;
    let rest = rest.trim_start();
    let attributes_end = rest.strip_prefix('(')?;
    let end = attributes_end.find(')')?;
    let attributes = attributes_end[..end]
        .split_whitespace()
        .map(ToOwned::to_owned)
        .collect();
    let after = attributes_end[end + 1..].trim_start();
    let after = if after.starts_with('"') {
        let (_, rest) = parse_quoted(after)?;
        rest.trim_start()
    } else if let Some(nil) = after.strip_prefix("NIL") {
        nil.trim_start()
    } else {
        after
    };
    let name = if after.starts_with('"') {
        parse_quoted(after)?.0
    } else {
        after.split_whitespace().next()?.to_owned()
    };
    if name.is_empty() {
        return None;
    }
    Some(FolderListing { name, attributes })
}

/// Parse an IMAP quoted string, honoring backslash escapes, and return its value plus the rest.
fn parse_quoted(value: &str) -> Option<(String, &str)> {
    let inner = value.strip_prefix('"')?;
    let mut output = String::new();
    let mut escaped = false;
    for (index, character) in inner.char_indices() {
        if escaped {
            output.push(character);
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '"' => return Some((output, &inner[index + 1..])),
            _ => output.push(character),
        }
    }
    None
}

fn bracket_value(line: &str, key: &str) -> Option<String> {
    let start = line.find(&format!("[{key} "))? + key.len() + 2;
    let rest = &line[start..];
    let end = rest.find(']')?;
    Some(rest[..end].to_owned())
}

fn parse_select_info(lines: &[String]) -> SelectInfo {
    let mut info = SelectInfo::default();
    for line in lines {
        let Some(rest) = line.strip_prefix("* ") else {
            continue;
        };
        if let Some(count) = rest.strip_suffix(" EXISTS") {
            info.exists = count.parse().unwrap_or(0);
        } else if let Some(value) = bracket_value(rest, "UIDVALIDITY") {
            info.uidvalidity = value.parse().ok();
        } else if let Some(value) = bracket_value(rest, "UIDNEXT") {
            info.uidnext = value.parse().ok();
        } else if let Some(value) = bracket_value(rest, "HIGHESTMODSEQ") {
            info.highest_modseq = value.parse().ok();
        }
    }
    info
}

fn parse_flag_updates(lines: &[String]) -> Vec<(u32, Vec<String>)> {
    let mut updates = Vec::new();
    for line in lines {
        if !line.contains("FETCH (") {
            continue;
        }
        let Some(uid) = uid_from(line) else {
            continue;
        };
        updates.push((uid, flags_from(line).unwrap_or_default()));
    }
    updates
}

/// Cap on UID ranges expanded from one VANISHED response. A larger set sets the overflow flag so
/// the caller can compare the full server UID list instead of allocating a huge vector.
const VANISHED_UID_LIMIT: usize = 10_000;

/// Parse `* VANISHED (EARLIER) 1:3,7` into UIDs and an overflow flag.
fn parse_vanished(line: &str) -> Option<(Vec<u32>, bool)> {
    let rest = line.strip_prefix("* VANISHED ")?;
    let rest = rest.trim_start();
    let rest = rest
        .strip_prefix("(EARLIER)")
        .map(str::trim_start)
        .unwrap_or(rest);
    let mut uids = Vec::new();
    let mut overflow = false;
    for part in rest.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((start, end)) = part.split_once(':') {
            let Ok(start) = start.parse::<u32>() else {
                continue;
            };
            let end = if end == "*" {
                start
            } else {
                match end.parse::<u32>() {
                    Ok(value) => value,
                    Err(_) => continue,
                }
            };
            if start > end {
                continue;
            }
            let count = u64::from(end) - u64::from(start) + 1;
            if uids.len() as u64 + count > VANISHED_UID_LIMIT as u64 {
                overflow = true;
            }
            if uids.len() < VANISHED_UID_LIMIT {
                let take = (VANISHED_UID_LIMIT - uids.len()) as u64;
                let last = u64::from(start) + take.min(count) - 1;
                uids.extend(start..=last as u32);
            }
        } else if let Ok(uid) = part.parse::<u32>() {
            if uids.len() < VANISHED_UID_LIMIT {
                uids.push(uid);
            } else {
                overflow = true;
            }
        }
    }
    Some((uids, overflow))
}

fn literal_len(line: &str) -> Option<usize> {
    let start = line.rfind('{')?;
    let rest = &line[start + 1..];
    let end = rest.find('}')?;
    rest[..end].trim_end_matches('+').parse().ok()
}

fn uid_from(line: &str) -> Option<u32> {
    let start = line.find("UID ")? + "UID ".len();
    let rest = &line[start..];
    let end = rest
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

fn flags_from(line: &str) -> Option<Vec<String>> {
    let start = line.find("FLAGS (")? + "FLAGS (".len();
    let end = line[start..].find(')')? + start;
    Some(
        line[start..end]
            .split_whitespace()
            .map(ToOwned::to_owned)
            .collect(),
    )
}

fn size_from(line: &str) -> Option<usize> {
    let start = line.find("RFC822.SIZE ")? + "RFC822.SIZE ".len();
    let rest = &line[start..];
    let end = rest
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end].parse().ok()
}

/// Classify an untagged IDLE line. `None` means it is a keepalive or an unrecognized
/// continuation, so the caller keeps waiting.
fn classify_idle_line(line: &str) -> Option<IdleEvent> {
    let rest = line.strip_prefix("* ")?;
    if let Some(count) = rest.strip_suffix(" EXISTS") {
        return Some(IdleEvent::Exists(count.parse().unwrap_or(0)));
    }
    if let Some(count) = rest.strip_suffix(" EXPUNGE") {
        return Some(IdleEvent::Expunge(count.parse().unwrap_or(0)));
    }
    if rest.contains(" FETCH ") || rest.starts_with("FETCH ") {
        return Some(IdleEvent::Fetch);
    }
    if rest.starts_with("OK") {
        // "* OK Still here" keepalive: keep waiting.
        return None;
    }
    Some(IdleEvent::Other(rest.to_owned()))
}

fn is_timeout(error: &std::io::Error) -> bool {
    matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::thread;

    fn fixture(name: &str) -> Vec<u8> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/lab/fixtures")
            .join(name);
        fs::read(&path).expect("fixture")
    }

    fn start_server() -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("timeout");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut writer = stream;
            writer
                .write_all(b"* OK fake IMAP ready\r\n")
                .expect("greeting");

            loop {
                let mut line = String::new();
                let read = reader.read_line(&mut line).expect("read");
                if read == 0 {
                    break;
                }
                let line = line.trim_end_matches(['\r', '\n']).to_owned();
                let Some((tag, command)) = line.split_once(' ') else {
                    continue;
                };
                let upper = command.to_ascii_uppercase();
                let response = if upper.starts_with("CAPABILITY") {
                    format!("* CAPABILITY IMAP4rev1 IDLE\r\n{tag} OK done\r\n")
                } else if upper.starts_with("AUTHENTICATE PLAIN") {
                    writer.write_all(b"+ \r\n").expect("continuation");
                    let mut token = String::new();
                    reader.read_line(&mut token).expect("token");
                    format!("{tag} OK authenticated\r\n")
                } else if upper.starts_with("AUTHENTICATE XOAUTH2") {
                    writer.write_all(b"+ \r\n").expect("continuation");
                    let mut token = String::new();
                    reader.read_line(&mut token).expect("token");
                    let decoded = base64::engine::general_purpose::STANDARD
                        .decode(token.trim_end_matches(['\r', '\n']))
                        .expect("base64 token");
                    assert_eq!(
                        String::from_utf8(decoded).expect("utf8"),
                        "user=alice@example.test\u{1}auth=Bearer token-123\u{1}\u{1}"
                    );
                    format!("{tag} OK authenticated\r\n")
                } else if upper.starts_with("LOGIN") {
                    format!("{tag} OK logged in\r\n")
                } else if upper.starts_with("LIST") {
                    format!(
                        "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n* LIST (\\HasNoChildren) \"/\" \"Sent\"\r\n{tag} OK done\r\n"
                    )
                } else if upper.starts_with("SELECT") {
                    format!(
                        "* 3 EXISTS\r\n* OK [UIDVALIDITY 42] UIDs valid\r\n* OK [UIDNEXT 4] next\r\n{tag} OK [READ-WRITE] selected\r\n"
                    )
                } else if upper.starts_with("UID SEARCH") {
                    format!("* SEARCH 1 2\r\n{tag} OK done\r\n")
                } else if upper.starts_with("UID FETCH")
                    && upper.contains("FLAGS")
                    && !upper.contains("BODY")
                {
                    format!(
                        "* 1 FETCH (UID 1 FLAGS (\\Seen))\r\n* 2 FETCH (UID 2 FLAGS (\\Flagged))\r\n{tag} OK done\r\n"
                    )
                } else if upper.starts_with("UID FETCH") {
                    let body = b"From: fake@example.test\r\nSubject: fake\r\n\r\nfake body\r\n";
                    let head = format!(
                        "* 1 FETCH (UID 1 FLAGS (\\Seen) RFC822.SIZE {} BODY[] {{{}}}\r\n",
                        body.len(),
                        body.len()
                    );
                    writer.write_all(head.as_bytes()).expect("fetch head");
                    writer.write_all(body).expect("fetch body");
                    writer.write_all(b")\r\n").expect("fetch tail");
                    format!("{tag} OK FETCH completed\r\n")
                } else if upper.starts_with("LOGOUT") {
                    format!("* BYE bye\r\n{tag} OK done\r\n")
                } else {
                    format!("{tag} BAD unknown\r\n")
                };
                writer.write_all(response.as_bytes()).expect("write");
                if upper.starts_with("LOGOUT") {
                    break;
                }
            }
        });
        (port, handle)
    }

    fn start_idle_server() -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("timeout");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut writer = stream;
            writer
                .write_all(b"* OK fake IMAP ready\r\n")
                .expect("greeting");

            let mut idle = String::new();
            reader.read_line(&mut idle).expect("idle");
            let (tag, command) = idle
                .trim_end_matches(['\r', '\n'])
                .split_once(' ')
                .expect("idle command");
            assert!(command.starts_with("IDLE"));
            writer.write_all(b"+ idling\r\n").expect("continuation");
            writer.write_all(b"* OK Still here\r\n").expect("keepalive");
            writer.write_all(b"* 3 EXISTS\r\n").expect("exists");

            let mut done = String::new();
            reader.read_line(&mut done).expect("done");
            assert_eq!(done.trim_end_matches(['\r', '\n']), "DONE");
            writer
                .write_all(format!("{tag} OK done\r\n").as_bytes())
                .expect("idle ok");

            loop {
                let mut line = String::new();
                let read = reader.read_line(&mut line).expect("read");
                if read == 0 {
                    break;
                }
                let line = line.trim_end_matches(['\r', '\n']).to_owned();
                let Some((tag, command)) = line.split_once(' ') else {
                    continue;
                };
                if command.to_ascii_uppercase().starts_with("LOGOUT") {
                    writer
                        .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                        .expect("logout");
                    break;
                }
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        });
        (port, handle)
    }

    fn start_fetch_server(body: Vec<u8>) -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("timeout");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut writer = stream;
            writer
                .write_all(b"* OK fake IMAP ready\r\n")
                .expect("greeting");

            loop {
                let mut line = String::new();
                let read = reader.read_line(&mut line).expect("read");
                if read == 0 {
                    break;
                }
                let line = line.trim_end_matches(['\r', '\n']).to_owned();
                let Some((tag, command)) = line.split_once(' ') else {
                    continue;
                };
                let upper = command.to_ascii_uppercase();
                if upper.starts_with("UID SEARCH") {
                    writer
                        .write_all(format!("* SEARCH 7\r\n{tag} OK done\r\n").as_bytes())
                        .expect("search");
                } else if upper.starts_with("UID FETCH")
                    && upper.contains("FLAGS")
                    && !upper.contains("BODY")
                {
                    writer
                        .write_all(
                            format!("* 1 FETCH (UID 7 FLAGS (\\Seen))\r\n{tag} OK done\r\n")
                                .as_bytes(),
                        )
                        .expect("flags");
                } else if upper.starts_with("UID FETCH") {
                    let head = format!(
                        "* 1 FETCH (UID 7 FLAGS (\\Seen) RFC822.SIZE {} BODY[] {{{}}}\r\n",
                        body.len(),
                        body.len()
                    );
                    writer.write_all(head.as_bytes()).expect("fetch head");
                    writer.write_all(&body).expect("fetch body");
                    writer.write_all(b")\r\n").expect("fetch tail");
                    writer
                        .write_all(format!("{tag} OK FETCH completed\r\n").as_bytes())
                        .expect("fetch ok");
                } else if upper.starts_with("LOGOUT") {
                    writer
                        .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                        .expect("logout");
                    break;
                } else {
                    writer
                        .write_all(format!("{tag} OK done\r\n").as_bytes())
                        .expect("ok");
                }
            }
        });
        (port, handle)
    }

    #[test]
    fn reads_capabilities_logs_in_lists_and_selects() {
        let (port, handle) = start_server();
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");

        let capabilities = client.capability().expect("capability");
        assert!(capabilities.contains(&"IMAP4rev1".to_owned()));

        client.login("alice", "secret").expect("login");

        let folders = client.list_folders().expect("list");
        assert_eq!(folders, vec!["INBOX".to_owned(), "Sent".to_owned()]);

        let info = client.select("INBOX").expect("select");
        assert_eq!(info.exists, 3);
        assert_eq!(info.uidvalidity, Some(42));
        assert_eq!(info.uidnext, Some(4));

        client.logout().expect("logout");
        handle.join().expect("server");
    }

    #[test]
    fn authenticates_plain() {
        let (port, handle) = start_server();
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client
            .authenticate_plain("alice", "secret")
            .expect("authenticate plain");
        client.logout().expect("logout");
        handle.join().expect("server");
    }

    #[test]
    fn searches_and_fetches_a_message() {
        let body = fixture("plain.eml");
        let (port, handle) = start_fetch_server(body.clone());
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");

        let uids = client.search_all_uids().expect("search");
        assert_eq!(uids, vec![7]);
        let since = client.search_uids_since(3).expect("search since");
        assert_eq!(since, vec![7]);

        let fetched = client.fetch_message(7).expect("fetch");
        assert_eq!(fetched.uid, 7);
        assert_eq!(fetched.raw, body);
        assert_eq!(fetched.flags, vec!["\\Seen".to_owned()]);
        assert_eq!(fetched.size, body.len());

        let parsed = crate::parse(&fetched.raw).expect("parse fetched");
        assert_eq!(parsed.subject, "Plain hello");

        client.logout().expect("logout");
        handle.join().expect("server");
    }

    #[test]
    fn fetches_flags() {
        let (port, handle) = start_server();
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        let flags = client.fetch_flags_since(1).expect("flags");
        assert_eq!(
            flags,
            vec![
                (1, vec!["\\Seen".to_owned()]),
                (2, vec!["\\Flagged".to_owned()]),
            ]
        );
        client.logout().expect("logout");
        handle.join().expect("server");
    }

    fn start_qresync_server() -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("timeout");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut writer = stream;
            writer
                .write_all(b"* OK fake IMAP ready\r\n")
                .expect("greeting");

            loop {
                let mut line = String::new();
                let read = reader.read_line(&mut line).expect("read");
                if read == 0 {
                    break;
                }
                let line = line.trim_end_matches(['\r', '\n']).to_owned();
                let Some((tag, command)) = line.split_once(' ') else {
                    continue;
                };
                let upper = command.to_ascii_uppercase();
                let response = if upper.starts_with("ENABLE QRESYNC") {
                    format!("* ENABLED QRESYNC\r\n{tag} OK done\r\n")
                } else if upper.starts_with("SELECT") && upper.contains("QRESYNC") {
                    assert_eq!(command, "SELECT \"INBOX\" (QRESYNC (7 42))");
                    format!(
                        "* 10 EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n* OK [UIDNEXT 11] next\r\n* OK [HIGHESTMODSEQ 55] highest\r\n* VANISHED (EARLIER) 2:3,9\r\n* 1 FETCH (UID 1 FLAGS (\\Seen) MODSEQ (50))\r\n{tag} OK [READ-WRITE] selected\r\n"
                    )
                } else if upper.starts_with("SELECT") {
                    assert_eq!(command, "SELECT \"INBOX\" (CONDSTORE)");
                    format!(
                        "* 10 EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n* OK [UIDNEXT 11] next\r\n* OK [HIGHESTMODSEQ 55] highest\r\n{tag} OK [READ-WRITE] selected\r\n"
                    )
                } else if upper.starts_with("UID FETCH") && upper.contains("CHANGEDSINCE") {
                    assert_eq!(command, "UID FETCH 1:* (UID FLAGS) (CHANGEDSINCE 42)");
                    format!(
                        "* 1 FETCH (UID 1 FLAGS (\\Seen) MODSEQ (50))\r\n* 2 FETCH (UID 2 FLAGS (\\Flagged) MODSEQ (51))\r\n{tag} OK done\r\n"
                    )
                } else if upper.starts_with("LOGOUT") {
                    format!("* BYE bye\r\n{tag} OK done\r\n")
                } else {
                    format!("{tag} BAD unknown\r\n")
                };
                writer.write_all(response.as_bytes()).expect("write");
                if upper.starts_with("LOGOUT") {
                    break;
                }
            }
        });
        (port, handle)
    }

    #[test]
    fn qresync_select_reports_vanished_messages_and_flag_changes() {
        let (port, handle) = start_qresync_server();
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client.enable("QRESYNC").expect("enable");
        let info = client
            .select_qresync("INBOX", 7, 42)
            .expect("qresync select");
        assert_eq!(info.select.exists, 10);
        assert_eq!(info.select.uidvalidity, Some(7));
        assert_eq!(info.select.uidnext, Some(11));
        assert_eq!(info.select.highest_modseq, Some(55));
        assert_eq!(info.vanished, vec![2, 3, 9]);
        assert!(!info.vanished_overflow);
        assert_eq!(info.flag_updates, vec![(1, vec!["\\Seen".to_owned()])]);
        client.logout().expect("logout");
        handle.join().expect("server");
    }

    #[test]
    fn condstore_select_and_changed_since_flags() {
        let (port, handle) = start_qresync_server();
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        let info = client.select_condstore("INBOX").expect("condstore select");
        assert_eq!(info.highest_modseq, Some(55));
        let flags = client.fetch_flags_changed_since(42).expect("changed since");
        assert_eq!(
            flags,
            vec![
                (1, vec!["\\Seen".to_owned()]),
                (2, vec!["\\Flagged".to_owned()]),
            ]
        );
        client.logout().expect("logout");
        handle.join().expect("server");
    }

    #[test]
    fn caps_vanished_ranges_instead_of_expanding_without_bound() {
        let (uids, overflow) = parse_vanished("* VANISHED (EARLIER) 1:20000").expect("vanished");
        assert!(overflow);
        assert_eq!(uids.len(), VANISHED_UID_LIMIT);
        assert_eq!(uids.first(), Some(&1));
    }

    #[test]
    fn idle_reports_exists_after_keepalive() {
        let (port, handle) = start_idle_server();
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        let event = client.idle().expect("idle");
        assert_eq!(event, IdleEvent::Exists(3));
        client.logout().expect("logout");
        handle.join().expect("server");
    }

    fn start_xoauth2_failure_server() -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("timeout");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut writer = stream;
            writer
                .write_all(b"* OK fake IMAP ready\r\n")
                .expect("greeting");

            let mut line = String::new();
            reader.read_line(&mut line).expect("auth command");
            let (tag, command) = line
                .trim_end_matches(['\r', '\n'])
                .split_once(' ')
                .expect("command");
            assert!(command.starts_with("AUTHENTICATE XOAUTH2"));
            writer.write_all(b"+ \r\n").expect("continuation");
            let mut token = String::new();
            reader.read_line(&mut token).expect("token");
            assert!(!token.trim().is_empty());
            writer
                .write_all(b"+ eyJzdGF0dXMiOiI0MDEifQ==\r\n")
                .expect("error challenge");
            let mut empty = String::new();
            reader.read_line(&mut empty).expect("empty response");
            assert_eq!(empty.trim_end_matches(['\r', '\n']), "");
            writer
                .write_all(format!("{tag} NO [AUTHENTICATIONFAILED] invalid\r\n").as_bytes())
                .expect("no");
        });
        (port, handle)
    }

    #[test]
    fn authenticates_xoauth2() {
        let (port, handle) = start_server();
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client
            .authenticate_xoauth2("alice@example.test", "token-123")
            .expect("xoauth2");
        client.logout().expect("logout");
        handle.join().expect("server");
    }

    #[test]
    fn xoauth2_failure_aborts_the_error_challenge() {
        let (port, handle) = start_xoauth2_failure_server();
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        let result = client.authenticate_xoauth2("alice@example.test", "expired");
        assert!(matches!(result, Err(ImapError::Refused(_))));
        drop(client);
        handle.join().expect("server");
    }

    fn start_store_server() -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("timeout");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut writer = stream;
            writer
                .write_all(b"* OK fake IMAP ready\r\n")
                .expect("greeting");

            let mut login = String::new();
            reader.read_line(&mut login).expect("login");
            let (login_tag, _) = login.trim_end().split_once(' ').expect("login tag");
            writer
                .write_all(format!("{login_tag} OK logged in\r\n").as_bytes())
                .expect("login ok");

            let mut add = String::new();
            reader.read_line(&mut add).expect("store add");
            let (tag, command) = add.trim_end().split_once(' ').expect("store command");
            assert_eq!(command, "UID STORE 7 +FLAGS.SILENT (\\Seen)");
            writer
                .write_all(format!("{tag} OK stored\r\n").as_bytes())
                .expect("stored");

            let mut remove = String::new();
            reader.read_line(&mut remove).expect("store remove");
            let (tag, command) = remove.trim_end().split_once(' ').expect("store command");
            assert_eq!(command, "UID STORE 7 -FLAGS.SILENT (\\Flagged \\Draft)");
            writer
                .write_all(format!("{tag} OK stored\r\n").as_bytes())
                .expect("stored");
        });
        (port, handle)
    }

    #[test]
    fn stores_flags_with_separate_add_and_remove_commands() {
        let (port, handle) = start_store_server();
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client.login("alice", "secret").expect("login");
        client
            .store_flags(
                7,
                &["\\Seen".to_owned()],
                &["\\Flagged".to_owned(), "\\Draft".to_owned()],
            )
            .expect("store flags");
        drop(client);
        handle.join().expect("server");
    }

    #[test]
    fn rejects_flag_injection() {
        assert!(matches!(
            validate_flag("\\Seen)\r\nLOGOUT"),
            Err(ImapError::InvalidInput(_))
        ));
        assert!(matches!(
            validate_flag("has space"),
            Err(ImapError::InvalidInput(_))
        ));
        assert!(validate_flag("\\Seen").is_ok());
        assert!(validate_flag("$Important").is_err()); // '$' is not in our flag subset
    }

    #[test]
    fn parses_list_attributes_and_quoted_names() {
        let listing =
            parse_list_line(r#"* LIST (\HasNoChildren \Sent) "/" "Sent Items""#).expect("listing");
        assert_eq!(listing.name, "Sent Items");
        assert!(listing.attributes.contains(&"\\Sent".to_owned()));

        let listing = parse_list_line(r#"* LIST (\Noselect) NIL "Public""#).expect("listing");
        assert_eq!(listing.name, "Public");
        assert_eq!(listing.attributes, vec!["\\Noselect".to_owned()]);

        let listing = parse_list_line(r#"* LIST () "/" "Quote\"d\\Name""#).expect("listing");
        assert_eq!(listing.name, "Quote\"d\\Name");

        assert!(parse_list_line("* 3 EXISTS").is_none());
    }

    fn start_move_server(has_move: bool) -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("timeout");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut writer = stream;
            writer
                .write_all(b"* OK fake IMAP ready\r\n")
                .expect("greeting");

            loop {
                let mut line = String::new();
                let read = reader.read_line(&mut line).expect("read");
                if read == 0 {
                    break;
                }
                let line = line.trim_end_matches(['\r', '\n']).to_owned();
                let Some((tag, command)) = line.split_once(' ') else {
                    continue;
                };
                let upper = command.to_ascii_uppercase();
                if upper.starts_with("LOGIN") || upper.starts_with("SELECT") {
                    writer
                        .write_all(format!("{tag} OK done\r\n").as_bytes())
                        .expect("ok");
                } else if upper.starts_with("CAPABILITY") {
                    let capabilities = if has_move {
                        "IMAP4rev1 MOVE"
                    } else {
                        "IMAP4rev1 UIDPLUS"
                    };
                    writer
                        .write_all(
                            format!("* CAPABILITY {capabilities}\r\n{tag} OK done\r\n").as_bytes(),
                        )
                        .expect("capabilities");
                } else if upper.starts_with("UID MOVE") {
                    assert!(has_move);
                    assert_eq!(command, "UID MOVE 42 \"Archive\"");
                    writer
                        .write_all(format!("{tag} OK moved\r\n").as_bytes())
                        .expect("move");
                } else if upper.starts_with("UID COPY") {
                    assert!(!has_move);
                    assert_eq!(command, "UID COPY 42 \"Archive\"");
                    writer
                        .write_all(format!("{tag} OK copied\r\n").as_bytes())
                        .expect("copy");
                } else if upper.starts_with("UID STORE") {
                    assert!(!has_move);
                    assert_eq!(command, "UID STORE 42 +FLAGS.SILENT (\\Deleted)");
                    writer
                        .write_all(format!("{tag} OK stored\r\n").as_bytes())
                        .expect("store");
                } else if upper.starts_with("UID EXPUNGE") {
                    assert!(!has_move);
                    assert_eq!(command, "UID EXPUNGE 42");
                    writer
                        .write_all(format!("{tag} OK expunged\r\n").as_bytes())
                        .expect("expunge");
                } else if upper.starts_with("LOGOUT") {
                    writer
                        .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                        .expect("logout");
                    break;
                } else {
                    writer
                        .write_all(format!("{tag} OK done\r\n").as_bytes())
                        .expect("ok");
                }
            }
        });
        (port, handle)
    }

    #[test]
    fn moves_with_the_move_extension() {
        let (port, handle) = start_move_server(true);
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client.login("alice", "secret").expect("login");
        client.move_message(42, "Archive").expect("move");
        drop(client);
        handle.join().expect("server");
    }

    #[test]
    fn moves_with_copy_store_and_uid_expunge() {
        let (port, handle) = start_move_server(false);
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client.login("alice", "secret").expect("login");
        client.move_message(42, "Archive").expect("move");
        drop(client);
        handle.join().expect("server");
    }

    fn start_batch_fetch_server() -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("timeout");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut writer = stream;
            writer
                .write_all(b"* OK fake IMAP ready\r\n")
                .expect("greeting");

            let mut login = String::new();
            reader.read_line(&mut login).expect("login");
            let (login_tag, _) = login.trim_end().split_once(' ').expect("login tag");
            writer
                .write_all(format!("{login_tag} OK logged in\r\n").as_bytes())
                .expect("login ok");

            let mut fetch = String::new();
            reader.read_line(&mut fetch).expect("fetch");
            let (tag, command) = fetch.trim_end().split_once(' ').expect("fetch command");
            assert!(command.starts_with("UID FETCH 1,2 "), "{command}");
            for (uid, flags, body) in [
                (1u32, "\\Seen", b"one\r\n".as_slice()),
                (2u32, "\\Flagged", b"two\r\n".as_slice()),
            ] {
                let head = format!(
                    "* 1 FETCH (UID {uid} FLAGS ({flags}) RFC822.SIZE {} BODY[] {{{}}}\r\n",
                    body.len(),
                    body.len()
                );
                writer.write_all(head.as_bytes()).expect("head");
                writer.write_all(body).expect("body");
                writer.write_all(b")\r\n").expect("tail");
            }
            writer
                .write_all(format!("{tag} OK FETCH completed\r\n").as_bytes())
                .expect("ok");
        });
        (port, handle)
    }

    #[test]
    fn fetches_several_messages_in_one_command() {
        let (port, handle) = start_batch_fetch_server();
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client.login("alice", "secret").expect("login");
        let messages = client.fetch_messages(&[1, 2]).expect("fetch");
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].uid, 1);
        assert_eq!(messages[0].flags, vec!["\\Seen".to_owned()]);
        assert_eq!(messages[0].raw, b"one\r\n");
        assert_eq!(messages[1].uid, 2);
        assert_eq!(messages[1].flags, vec!["\\Flagged".to_owned()]);
        assert_eq!(messages[1].raw, b"two\r\n");
        assert!(client.fetch_messages(&[]).expect("empty").is_empty());
        drop(client);
        handle.join().expect("server");
    }

    #[test]
    fn refuses_plaintext_to_a_remote_host() {
        let result = ImapClient::connect("example.com", 143, Duration::from_secs(1));
        assert!(matches!(result, Err(ImapError::Insecure)));
    }

    #[test]
    fn rejects_command_injection() {
        let (port, handle) = start_server();
        let mut client =
            ImapClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");

        let result = client.login("alice\r\nLOGOUT", "secret");
        assert!(matches!(result, Err(ImapError::InvalidInput(_))));

        drop(client);
        handle.join().expect("server");
    }
}
