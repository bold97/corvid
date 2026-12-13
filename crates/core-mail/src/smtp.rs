//! SMTP submission client.
//!
//! Supports implicit TLS, STARTTLS, AUTH PLAIN/LOGIN/XOAUTH2, and message submission. Certificate
//! verification is always on. Plain TCP is allowed only for loopback tests; AUTH over a remote
//! plaintext connection is refused.

use std::io::{BufRead, BufReader, Write};
use std::time::Duration;

use base64::Engine as _;

use crate::tls::{Security, Transport, connect_tcp, is_loopback, tls_stream};

#[derive(Debug, thiserror::Error)]
pub enum SmtpError {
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
    #[error("plaintext SMTP is only allowed for loopback tests")]
    Insecure,
    #[error("AUTH requires TLS (or a loopback test connection)")]
    InsecureAuth,
}

struct Response {
    code: u16,
    lines: Vec<String>,
}

pub struct SmtpClient {
    reader: Option<BufReader<Transport>>,
    secure: bool,
    loopback: bool,
}

impl SmtpClient {
    /// Loopback plaintext, for tests and the local lab.
    pub fn connect(host: &str, port: u16, timeout: Duration) -> Result<Self, SmtpError> {
        Self::connect_with(host, port, Security::Plaintext, timeout)
    }

    pub fn connect_with(
        host: &str,
        port: u16,
        security: Security,
        timeout: Duration,
    ) -> Result<Self, SmtpError> {
        let loopback = is_loopback(host);
        if security == Security::Plaintext && !loopback {
            return Err(SmtpError::Insecure);
        }

        let tcp = connect_tcp(host, port, timeout)?;
        tcp.set_read_timeout(Some(timeout))?;
        tcp.set_write_timeout(Some(timeout))?;

        let (transport, secure) = match security {
            Security::Plaintext => (Transport::Plain(tcp), false),
            Security::ImplicitTls => (
                Transport::Tls(Box::new(tls_stream(host, tcp).map_err(SmtpError::Tls)?)),
                true,
            ),
            Security::StartTls => (Transport::Plain(tcp), false),
        };

        let mut client = Self {
            reader: Some(BufReader::new(transport)),
            secure,
            loopback,
        };

        let greeting = client.read_response()?;
        if greeting.code != 220 {
            return Err(SmtpError::Refused(greeting.lines.join(" | ")));
        }

        if security == Security::StartTls {
            let capabilities = client.ehlo("corvid.client")?;
            if !capabilities
                .iter()
                .any(|line| line.to_ascii_uppercase().contains("STARTTLS"))
            {
                return Err(SmtpError::Protocol(
                    "the server does not advertise STARTTLS".to_owned(),
                ));
            }
            client.starttls(host)?;
            client.ehlo("corvid.client")?;
        }

        Ok(client)
    }

    pub fn is_secure(&self) -> bool {
        self.secure
    }

    pub fn ehlo(&mut self, domain: &str) -> Result<Vec<String>, SmtpError> {
        validate_line("EHLO domain", domain)?;
        let response = self.command(&format!("EHLO {domain}"))?;
        expect(&response, &[250])?;
        Ok(response.lines)
    }

    pub fn auth_plain(&mut self, user: &str, password: &str) -> Result<(), SmtpError> {
        self.require_auth_transport()?;
        validate_line("AUTH user", user)?;
        validate_line("AUTH password", password)?;

        let token =
            base64::engine::general_purpose::STANDARD.encode(format!("\0{user}\0{password}"));
        let response = self.command(&format!("AUTH PLAIN {token}"))?;
        match response.code {
            235 => Ok(()),
            334 => {
                let response = self.command(&token)?;
                expect(&response, &[235])
            }
            _ => Err(SmtpError::Refused(response.lines.join(" | "))),
        }
    }

    pub fn auth_login(&mut self, user: &str, password: &str) -> Result<(), SmtpError> {
        self.require_auth_transport()?;
        validate_line("AUTH user", user)?;
        validate_line("AUTH password", password)?;

        let user_token = base64::engine::general_purpose::STANDARD.encode(user);
        let password_token = base64::engine::general_purpose::STANDARD.encode(password);
        let response = self.command("AUTH LOGIN")?;
        expect(&response, &[334])?;
        let response = self.command(&user_token)?;
        expect(&response, &[334])?;
        let response = self.command(&password_token)?;
        expect(&response, &[235])
    }

    /// SASL XOAUTH2: `AUTH XOAUTH2 <base64(user=...\x01auth=Bearer ...\x01\x01)>`.
    ///
    /// A 334 response is the OAuth2 error challenge; an empty line aborts the exchange before the
    /// final failure. The access token is never included in an error message.
    pub fn auth_xoauth2(&mut self, user: &str, access_token: &str) -> Result<(), SmtpError> {
        self.require_auth_transport()?;
        validate_line("AUTH user", user)?;
        validate_line("AUTH token", access_token)?;

        let token = base64::engine::general_purpose::STANDARD
            .encode(format!("user={user}\x01auth=Bearer {access_token}\x01\x01"));
        let response = self.command(&format!("AUTH XOAUTH2 {token}"))?;
        match response.code {
            235 => Ok(()),
            334 => {
                let response = self.command("")?;
                Err(SmtpError::Refused(response.lines.join(" | ")))
            }
            _ => Err(SmtpError::Refused(response.lines.join(" | "))),
        }
    }

    /// Send a raw message. The caller builds it with `compose::build`.
    pub fn send(
        &mut self,
        from: &str,
        recipients: &[String],
        message: &[u8],
    ) -> Result<(), SmtpError> {
        validate_line("MAIL FROM", from)?;
        if recipients.is_empty() {
            return Err(SmtpError::InvalidInput("no recipients".to_owned()));
        }
        for recipient in recipients {
            validate_line("RCPT TO", recipient)?;
        }

        let response = self.command(&format!("MAIL FROM:<{from}>"))?;
        expect(&response, &[250])?;

        for recipient in recipients {
            let response = self.command(&format!("RCPT TO:<{recipient}>"))?;
            expect(&response, &[250, 251])?;
        }

        let response = self.command("DATA")?;
        expect(&response, &[354])?;
        self.write_message_data(message)?;

        let response = self.read_response()?;
        expect(&response, &[250])
    }

    pub fn quit(&mut self) -> Result<(), SmtpError> {
        let response = self.command("QUIT")?;
        expect(&response, &[221])
    }

    fn starttls(&mut self, host: &str) -> Result<(), SmtpError> {
        let response = self.command("STARTTLS")?;
        expect(&response, &[220])?;

        let reader = self
            .reader
            .take()
            .ok_or_else(|| SmtpError::Protocol("the SMTP reader is missing".to_owned()))?;
        if !reader.buffer().is_empty() {
            return Err(SmtpError::Protocol(
                "plaintext bytes were buffered after STARTTLS".to_owned(),
            ));
        }
        let transport = reader.into_inner();
        let tcp = transport
            .into_plain()
            .ok_or_else(|| SmtpError::Protocol("the connection is already TLS".to_owned()))?;
        let tls = tls_stream(host, tcp).map_err(SmtpError::Tls)?;
        self.reader = Some(BufReader::new(Transport::Tls(Box::new(tls))));
        self.secure = true;
        Ok(())
    }

    fn require_auth_transport(&self) -> Result<(), SmtpError> {
        if self.secure || self.loopback {
            Ok(())
        } else {
            Err(SmtpError::InsecureAuth)
        }
    }

    fn command(&mut self, command: &str) -> Result<Response, SmtpError> {
        let writer = self
            .reader
            .as_mut()
            .ok_or_else(|| SmtpError::Protocol("the SMTP reader is missing".to_owned()))?
            .get_mut();
        writer.write_all(command.as_bytes())?;
        writer.write_all(b"\r\n")?;
        writer.flush()?;
        self.read_response()
    }

    fn read_response(&mut self) -> Result<Response, SmtpError> {
        let mut lines = Vec::new();
        loop {
            let mut line = String::new();
            let read = self
                .reader
                .as_mut()
                .ok_or_else(|| SmtpError::Protocol("the SMTP reader is missing".to_owned()))?
                .read_line(&mut line)?;
            if read == 0 {
                return Err(SmtpError::Protocol(
                    "the server closed the connection".to_owned(),
                ));
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let code = line
                .get(0..3)
                .and_then(|code| code.parse::<u16>().ok())
                .ok_or_else(|| SmtpError::Protocol(format!("bad response: {line}")))?;
            let more = line.as_bytes().get(3) == Some(&b'-');
            lines.push(line);
            if !more {
                return Ok(Response { code, lines });
            }
        }
    }

    fn write_message_data(&mut self, message: &[u8]) -> Result<(), SmtpError> {
        let writer = self
            .reader
            .as_mut()
            .ok_or_else(|| SmtpError::Protocol("the SMTP reader is missing".to_owned()))?
            .get_mut();
        let text = String::from_utf8_lossy(message);
        for line in text.split('\n') {
            let line = line.strip_suffix('\r').unwrap_or(line);
            if line.starts_with('.') {
                writer.write_all(b".")?;
            }
            writer.write_all(line.as_bytes())?;
            writer.write_all(b"\r\n")?;
        }
        writer.write_all(b".\r\n")?;
        writer.flush()?;
        Ok(())
    }
}

fn expect(response: &Response, codes: &[u16]) -> Result<(), SmtpError> {
    if codes.contains(&response.code) {
        Ok(())
    } else {
        Err(SmtpError::Refused(response.lines.join(" | ")))
    }
}

fn validate_line(field: &str, value: &str) -> Result<(), SmtpError> {
    if value.contains('\r') || value.contains('\n') {
        return Err(SmtpError::InvalidInput(format!("{field} contains CR/LF")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    fn start_server() -> (u16, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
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
                let upper = line.to_ascii_uppercase();
                if upper.starts_with("EHLO") {
                    writer
                        .write_all(b"250-fake\r\n250 PIPELINING\r\n")
                        .expect("ehlo");
                } else if upper.starts_with("AUTH PLAIN") {
                    if line.split_whitespace().count() >= 3 {
                        writer.write_all(b"235 authenticated\r\n").expect("auth");
                    } else {
                        writer.write_all(b"334 \r\n").expect("auth challenge");
                        let mut token = String::new();
                        reader.read_line(&mut token).expect("token");
                        writer.write_all(b"235 authenticated\r\n").expect("auth");
                    }
                } else if upper.starts_with("AUTH XOAUTH2") {
                    let encoded = line.split_whitespace().nth(2).expect("xoauth2 token");
                    let decoded = base64::engine::general_purpose::STANDARD
                        .decode(encoded)
                        .expect("base64 token");
                    assert_eq!(
                        String::from_utf8(decoded).expect("utf8"),
                        "user=alice@example.test\u{1}auth=Bearer token-123\u{1}\u{1}"
                    );
                    writer.write_all(b"235 authenticated\r\n").expect("auth");
                } else if upper == "AUTH LOGIN" {
                    writer
                        .write_all(b"334 VXNlcm5hbWU6\r\n")
                        .expect("login user");
                    let mut user = String::new();
                    reader.read_line(&mut user).expect("user");
                    writer
                        .write_all(b"334 UGFzc3dvcmQ6\r\n")
                        .expect("login pass");
                    let mut password = String::new();
                    reader.read_line(&mut password).expect("password");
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
    fn sends_a_message_and_dot_stuffs_it() {
        let (port, captured, handle) = start_server();
        let mut client =
            SmtpClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client.ehlo("corvid.test").expect("ehlo");

        let message = b"From: alice@example.test\r\nTo: bob@example.test\r\nSubject: Hello\r\n\r\n.hidden\r\nbody\r\n";
        client
            .send(
                "alice@example.test",
                &["bob@example.test".to_owned()],
                message,
            )
            .expect("send");
        client.quit().expect("quit");
        handle.join().expect("server");

        let lines = captured.lock().expect("lock");
        assert!(lines.iter().any(|line| line == "Subject: Hello"));
        assert!(lines.iter().any(|line| line == "..hidden"));
        assert!(lines.iter().any(|line| line == "body"));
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
            writer.write_all(b"220 fake ESMTP\r\n").expect("greeting");
            loop {
                let mut line = String::new();
                let read = reader.read_line(&mut line).expect("read");
                if read == 0 {
                    break;
                }
                let line = line.trim_end_matches(['\r', '\n']).to_owned();
                let upper = line.to_ascii_uppercase();
                if upper.starts_with("EHLO") {
                    writer
                        .write_all(b"250-fake\r\n250 SIZE 1024\r\n")
                        .expect("ehlo");
                } else if upper.starts_with("AUTH XOAUTH2") {
                    writer
                        .write_all(b"334 eyJzdGF0dXMiOiI0MDEifQ==\r\n")
                        .expect("error challenge");
                } else if upper.starts_with("QUIT") {
                    writer.write_all(b"221 bye\r\n").expect("bye");
                    break;
                } else if line.is_empty() {
                    writer.write_all(b"535 auth failed\r\n").expect("failed");
                } else {
                    writer.write_all(b"250 ok\r\n").expect("ok");
                }
            }
        });
        (port, handle)
    }

    #[test]
    fn authenticates_xoauth2() {
        let (port, _, handle) = start_server();
        let mut client =
            SmtpClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client.ehlo("corvid.test").expect("ehlo");
        client
            .auth_xoauth2("alice@example.test", "token-123")
            .expect("xoauth2");
        client.quit().expect("quit");
        handle.join().expect("server");
    }

    #[test]
    fn xoauth2_failure_sends_an_empty_response() {
        let (port, handle) = start_xoauth2_failure_server();
        let mut client =
            SmtpClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client.ehlo("corvid.test").expect("ehlo");
        let result = client.auth_xoauth2("alice@example.test", "expired");
        assert!(matches!(result, Err(SmtpError::Refused(_))));
        drop(client);
        handle.join().expect("server");
    }

    #[test]
    fn authenticates_plain() {
        let (port, _, handle) = start_server();
        let mut client =
            SmtpClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client.ehlo("corvid.test").expect("ehlo");
        client.auth_plain("alice", "secret").expect("auth plain");
        client.quit().expect("quit");
        handle.join().expect("server");
    }

    #[test]
    fn authenticates_login() {
        let (port, _, handle) = start_server();
        let mut client =
            SmtpClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client.ehlo("corvid.test").expect("ehlo");
        client.auth_login("alice", "secret").expect("auth login");
        client.quit().expect("quit");
        handle.join().expect("server");
    }

    #[test]
    fn refuses_plaintext_to_a_remote_host() {
        let result = SmtpClient::connect("example.com", 25, Duration::from_secs(1));
        assert!(matches!(result, Err(SmtpError::Insecure)));
    }

    #[test]
    fn rejects_envelope_injection() {
        let (port, _, handle) = start_server();
        let mut client =
            SmtpClient::connect("127.0.0.1", port, Duration::from_secs(5)).expect("connect");
        client.ehlo("corvid.test").expect("ehlo");

        let result = client.send(
            "alice@example.test",
            &["bob@example.test\r\nDATA".to_owned()],
            b"x",
        );
        assert!(matches!(result, Err(SmtpError::InvalidInput(_))));

        drop(client);
        handle.join().expect("server");
    }
}
