//! OAuth2 token refresh for mail accounts.
//!
//! Only the refresh-token grant is implemented: authorization-code/device-code UI comes later,
//! while the XOAUTH2 SASL primitives already live in the IMAP and SMTP clients.
//!
//! The HTTP client is deliberately small: one `POST`, `Connection: close`, no redirects, fixed
//! headers, and a bounded response body. HTTPS is required; plain HTTP is accepted only for
//! loopback tests. Redirects are never followed, so a `Location` cannot send the client secret
//! or refresh token to another host. Tokens never appear in an error message.

use std::io::{BufRead, BufReader, Read, Write};
use std::time::Duration;

use base64::Engine as _;
use ring::rand::SecureRandom;
use serde::Deserialize;

use crate::tls::{connect_tcp, is_loopback, tls_stream};

/// Anything larger than a token response is refused instead of buffered.
const MAX_RESPONSE: usize = 64 * 1024;
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum OAuth2Error {
    #[error("invalid token endpoint: {0}")]
    InvalidEndpoint(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("TLS error: {0}")]
    Tls(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("the provider refused the token request: {0}")]
    Refused(String),
    #[error("invalid request: {0}")]
    InvalidInput(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenSet {
    pub access_token: String,
    /// Present when the provider rotates the refresh token; the caller must store the new value.
    pub refresh_token: Option<String>,
    pub token_type: Option<String>,
    pub expires_in: Option<u64>,
    pub scope: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RefreshRequest<'a> {
    pub token_endpoint: &'a str,
    pub client_id: &'a str,
    pub client_secret: Option<&'a str>,
    pub refresh_token: &'a str,
    /// Optional narrow-down; some providers ignore it.
    pub scope: Option<&'a str>,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: Option<String>,
    refresh_token: Option<String>,
    token_type: Option<String>,
    expires_in: Option<u64>,
    scope: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

/// Exchange a refresh token for an access token.
pub fn refresh_access_token(request: &RefreshRequest<'_>) -> Result<TokenSet, OAuth2Error> {
    if request.client_id.trim().is_empty() {
        return Err(OAuth2Error::InvalidInput(
            "the client id is empty".to_owned(),
        ));
    }
    if request.refresh_token.trim().is_empty() {
        return Err(OAuth2Error::InvalidInput(
            "the refresh token is empty".to_owned(),
        ));
    }
    let mut form = format!(
        "grant_type=refresh_token&refresh_token={}&client_id={}",
        form_encode(request.refresh_token),
        form_encode(request.client_id)
    );
    if let Some(secret) = request.client_secret.filter(|secret| !secret.is_empty()) {
        form.push_str("&client_secret=");
        form.push_str(&form_encode(secret));
    }
    if let Some(scope) = request.scope.filter(|scope| !scope.is_empty()) {
        form.push_str("&scope=");
        form.push_str(&form_encode(scope));
    }
    request_tokens(request.token_endpoint, &form)
}

/// PKCE verifier/challenge pair (RFC 7636, S256).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pkce {
    pub verifier: String,
    pub challenge: String,
}

impl Pkce {
    /// 32 random bytes, base64url without padding (43 characters).
    pub fn generate() -> Result<Self, OAuth2Error> {
        let mut bytes = [0u8; 32];
        ring::rand::SystemRandom::new()
            .fill(&mut bytes)
            .map_err(|_| OAuth2Error::Protocol("the random generator failed".to_owned()))?;
        let verifier = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        Ok(Self::from_verifier(&verifier))
    }

    /// Deterministic constructor, for tests and for a caller-supplied verifier.
    pub fn from_verifier(verifier: &str) -> Self {
        let digest = ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes());
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(digest.as_ref());
        Self {
            verifier: verifier.to_owned(),
            challenge,
        }
    }
}

/// A 32-byte URL-safe random value for the OAuth2 `state` (43 characters).
pub fn random_state() -> Result<String, OAuth2Error> {
    let mut bytes = [0u8; 32];
    ring::rand::SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| OAuth2Error::Protocol("the random generator failed".to_owned()))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes))
}

/// Parse a loopback callback URL (or just its path/query) and validate `state`. Returns the
/// authorization code; a provider error becomes `Refused`, a stale/forged state stays a
/// `Protocol` error so the listener can ignore unrelated requests.
pub fn parse_authorization_response(
    url: &str,
    expected_state: &str,
) -> Result<String, OAuth2Error> {
    let query = url.split_once('?').map(|(_, query)| query).unwrap_or("");
    let query = query.split('#').next().unwrap_or(query);
    let mut code = None;
    let mut state = None;
    let mut error = None;
    let mut description = None;
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = form_decode(value);
        match name {
            "code" => code = Some(value),
            "state" => state = Some(value),
            "error" => error = Some(value),
            "error_description" => description = Some(value),
            _ => {}
        }
    }
    if let Some(error) = error {
        return Err(OAuth2Error::Refused(format!(
            "{}: {}",
            truncate(&error, 80),
            truncate(&description.unwrap_or_default(), 200)
        )));
    }
    if state.as_deref() != Some(expected_state) {
        return Err(OAuth2Error::Protocol(
            "the authorization state does not match".to_owned(),
        ));
    }
    code.filter(|code| !code.is_empty())
        .ok_or_else(|| OAuth2Error::Protocol("the callback has no code".to_owned()))
}

fn form_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                output.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                match (hex_value(bytes[index + 1]), hex_value(bytes[index + 2])) {
                    (Some(high), Some(low)) => {
                        output.push((high << 4) | low);
                        index += 3;
                    }
                    _ => {
                        output.push(b'%');
                        index += 1;
                    }
                }
            }
            byte => {
                output.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[derive(Debug, Clone)]
pub struct AuthorizeRequest<'a> {
    pub authorization_endpoint: &'a str,
    pub client_id: &'a str,
    /// Must be a loopback `http` URL for this desktop client.
    pub redirect_uri: &'a str,
    pub scope: &'a str,
    pub state: &'a str,
    pub code_challenge: &'a str,
}

/// Build the browser authorization URL for the code flow with PKCE.
pub fn authorization_url(request: &AuthorizeRequest<'_>) -> Result<String, OAuth2Error> {
    if request.client_id.trim().is_empty() {
        return Err(OAuth2Error::InvalidInput(
            "the client id is empty".to_owned(),
        ));
    }
    if request.state.trim().is_empty() {
        return Err(OAuth2Error::InvalidInput("the state is empty".to_owned()));
    }
    if request.code_challenge.trim().is_empty() {
        return Err(OAuth2Error::InvalidInput(
            "the PKCE challenge is empty".to_owned(),
        ));
    }
    let _ = parse_endpoint(request.authorization_endpoint)?;
    validate_loopback_redirect(request.redirect_uri)?;

    let separator = if request.authorization_endpoint.contains('?') {
        '&'
    } else {
        '?'
    };
    let mut url = format!(
        "{}{separator}response_type=code&client_id={}&redirect_uri={}&state={}&code_challenge={}&code_challenge_method=S256",
        request.authorization_endpoint,
        form_encode(request.client_id),
        form_encode(request.redirect_uri),
        form_encode(request.state),
        form_encode(request.code_challenge),
    );
    if !request.scope.trim().is_empty() {
        url.push_str("&scope=");
        url.push_str(&form_encode(request.scope));
    }
    Ok(url)
}

fn validate_loopback_redirect(redirect_uri: &str) -> Result<(), OAuth2Error> {
    let (scheme, rest) = redirect_uri
        .split_once("://")
        .ok_or_else(|| OAuth2Error::InvalidEndpoint("invalid redirect URI".to_owned()))?;
    if !scheme.eq_ignore_ascii_case("http") {
        return Err(OAuth2Error::InvalidEndpoint(
            "the redirect URI must be loopback http".to_owned(),
        ));
    }
    let authority = rest.split('/').next().unwrap_or(rest);
    let host = authority.split(':').next().unwrap_or(authority);
    if !is_loopback(host) {
        return Err(OAuth2Error::InvalidEndpoint(
            "the redirect URI must point at loopback".to_owned(),
        ));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct CodeExchangeRequest<'a> {
    pub token_endpoint: &'a str,
    pub client_id: &'a str,
    pub client_secret: Option<&'a str>,
    pub code: &'a str,
    pub redirect_uri: &'a str,
    pub code_verifier: &'a str,
}

/// Exchange a browser authorization code for tokens (the PKCE verifier included).
pub fn exchange_code(request: &CodeExchangeRequest<'_>) -> Result<TokenSet, OAuth2Error> {
    if request.client_id.trim().is_empty() {
        return Err(OAuth2Error::InvalidInput(
            "the client id is empty".to_owned(),
        ));
    }
    if request.code.trim().is_empty() {
        return Err(OAuth2Error::InvalidInput("the code is empty".to_owned()));
    }
    if request.code_verifier.trim().is_empty() {
        return Err(OAuth2Error::InvalidInput(
            "the PKCE verifier is empty".to_owned(),
        ));
    }

    let mut form = format!(
        "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
        form_encode(request.code),
        form_encode(request.redirect_uri),
        form_encode(request.client_id),
        form_encode(request.code_verifier)
    );
    if let Some(secret) = request.client_secret.filter(|secret| !secret.is_empty()) {
        form.push_str("&client_secret=");
        form.push_str(&form_encode(secret));
    }
    request_tokens(request.token_endpoint, &form)
}

#[derive(Debug, Clone)]
pub struct RevokeRequest<'a> {
    pub revocation_endpoint: &'a str,
    pub client_id: &'a str,
    pub client_secret: Option<&'a str>,
    pub token: &'a str,
    /// `refresh_token` or `access_token`; providers may ignore it.
    pub token_type_hint: Option<&'a str>,
}

/// Revoke a refresh token at the provider (RFC 7009). A 2xx response counts as success, including
/// the provider's "unknown token" answer.
pub fn revoke_token(request: &RevokeRequest<'_>) -> Result<(), OAuth2Error> {
    if request.client_id.trim().is_empty() {
        return Err(OAuth2Error::InvalidInput(
            "the client id is empty".to_owned(),
        ));
    }
    if request.token.trim().is_empty() {
        return Err(OAuth2Error::InvalidInput("the token is empty".to_owned()));
    }
    let mut form = format!(
        "token={}&client_id={}",
        form_encode(request.token),
        form_encode(request.client_id)
    );
    if let Some(secret) = request.client_secret.filter(|secret| !secret.is_empty()) {
        form.push_str("&client_secret=");
        form.push_str(&form_encode(secret));
    }
    if let Some(hint) = request.token_type_hint.filter(|hint| !hint.is_empty()) {
        form.push_str("&token_type_hint=");
        form.push_str(&form_encode(hint));
    }

    let endpoint = parse_endpoint(request.revocation_endpoint)?;
    let (status, body) = post_form(&endpoint, &form, DEFAULT_TIMEOUT)?;
    if (200..300).contains(&status) {
        Ok(())
    } else {
        Err(OAuth2Error::Refused(provider_error(&body, status)))
    }
}

fn request_tokens(token_endpoint: &str, form: &str) -> Result<TokenSet, OAuth2Error> {
    let endpoint = parse_endpoint(token_endpoint)?;
    let (status, body) = post_form(&endpoint, form, DEFAULT_TIMEOUT)?;
    if !(200..300).contains(&status) {
        return Err(OAuth2Error::Refused(provider_error(&body, status)));
    }

    let response: TokenResponse = serde_json::from_str(&body)
        .map_err(|_| OAuth2Error::Protocol("the token response is not JSON".to_owned()))?;
    if let Some(error) = response.error {
        let description = response.error_description.unwrap_or_default();
        return Err(OAuth2Error::Refused(format!(
            "{}: {}",
            truncate(&error, 80),
            truncate(&description, 200)
        )));
    }
    let access_token = response
        .access_token
        .filter(|token| !token.is_empty())
        .ok_or_else(|| OAuth2Error::Protocol("the response has no access_token".to_owned()))?;

    Ok(TokenSet {
        access_token,
        refresh_token: response.refresh_token,
        token_type: response.token_type,
        expires_in: response.expires_in,
        scope: response.scope,
    })
}

fn provider_error(body: &str, status: u16) -> String {
    match serde_json::from_str::<TokenResponse>(body) {
        Ok(response) => {
            let error = response.error.unwrap_or_else(|| format!("HTTP {status}"));
            let description = response.error_description.unwrap_or_default();
            format!("{}: {}", truncate(&error, 80), truncate(&description, 200))
        }
        Err(_) => format!("HTTP {status}"),
    }
}

fn truncate(value: &str, limit: usize) -> String {
    value.chars().take(limit).collect()
}

#[derive(Debug)]
struct Endpoint {
    secure: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse_endpoint(url: &str) -> Result<Endpoint, OAuth2Error> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| OAuth2Error::InvalidEndpoint("missing scheme".to_owned()))?;
    let secure = match scheme.to_ascii_lowercase().as_str() {
        "https" => true,
        "http" => false,
        _ => {
            return Err(OAuth2Error::InvalidEndpoint(
                "the token endpoint must use HTTPS".to_owned(),
            ));
        }
    };
    let rest = match rest.split_once('#') {
        Some((_, fragment)) if !fragment.is_empty() => {
            return Err(OAuth2Error::InvalidEndpoint(
                "a URL fragment is not allowed".to_owned(),
            ));
        }
        Some((rest, _)) => rest,
        None => rest,
    };
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.is_empty() || authority.contains('@') || authority.contains(['\r', '\n']) {
        return Err(OAuth2Error::InvalidEndpoint(
            "invalid host or userinfo".to_owned(),
        ));
    }
    let (host, port) = if let Some((host, port)) = authority.rsplit_once(':') {
        if host.contains(':') {
            return Err(OAuth2Error::InvalidEndpoint(
                "IPv6 literals are not supported yet".to_owned(),
            ));
        }
        let port = port
            .parse::<u16>()
            .map_err(|_| OAuth2Error::InvalidEndpoint("invalid port".to_owned()))?;
        (host, port)
    } else {
        (authority, if secure { 443 } else { 80 })
    };
    if host.is_empty() || host.contains(['\r', '\n', ' ']) {
        return Err(OAuth2Error::InvalidEndpoint("invalid host".to_owned()));
    }
    if !secure && !is_loopback(host) {
        return Err(OAuth2Error::InvalidEndpoint(
            "plaintext token endpoints are only allowed for loopback tests".to_owned(),
        ));
    }
    if path.contains(['\r', '\n']) {
        return Err(OAuth2Error::InvalidEndpoint("invalid path".to_owned()));
    }
    Ok(Endpoint {
        secure,
        host: host.to_owned(),
        port,
        path: path.to_owned(),
    })
}

trait ReadWrite: Read + Write {}
impl<T: Read + Write> ReadWrite for T {}

fn post_form(
    endpoint: &Endpoint,
    form: &str,
    timeout: Duration,
) -> Result<(u16, String), OAuth2Error> {
    let tcp = connect_tcp(&endpoint.host, endpoint.port, timeout)?;
    tcp.set_read_timeout(Some(timeout))?;
    tcp.set_write_timeout(Some(timeout))?;
    let mut stream: Box<dyn ReadWrite> = if endpoint.secure {
        Box::new(tls_stream(&endpoint.host, tcp).map_err(OAuth2Error::Tls)?)
    } else {
        Box::new(tcp)
    };

    let default_port = if endpoint.secure { 443 } else { 80 };
    let host_header = if endpoint.port == default_port {
        endpoint.host.clone()
    } else {
        format!("{}:{}", endpoint.host, endpoint.port)
    };
    let request = format!(
        "POST {} HTTP/1.1\r\nHost: {host_header}\r\nUser-Agent: corvid/0.0\r\nAccept: application/json\r\nContent-Type: application/x-www-form-urlencoded\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{form}",
        endpoint.path,
        form.len()
    );
    stream.write_all(request.as_bytes())?;
    stream.flush()?;

    let mut reader = BufReader::new(stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line)?;
    let mut parts = status_line.split_whitespace();
    let protocol = parts.next().unwrap_or_default();
    if !protocol.starts_with("HTTP/") {
        return Err(OAuth2Error::Protocol("the response is not HTTP".to_owned()));
    }
    let status: u16 = parts
        .next()
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| OAuth2Error::Protocol("the status line is invalid".to_owned()))?;

    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        if read == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if line.len() > 8 * 1024 {
            return Err(OAuth2Error::Protocol("a header is too long".to_owned()));
        }
        if let Some((name, value)) = line.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "content-length" => content_length = value.trim().parse().ok(),
                "transfer-encoding" if value.to_ascii_lowercase().contains("chunked") => {
                    chunked = true;
                }
                _ => {}
            }
        }
    }

    let body = if chunked {
        read_chunked(&mut reader)?
    } else if let Some(length) = content_length {
        if length > MAX_RESPONSE {
            return Err(OAuth2Error::Protocol(
                "the token response is too large".to_owned(),
            ));
        }
        let mut body = vec![0u8; length];
        reader.read_exact(&mut body)?;
        body
    } else {
        let mut body = Vec::new();
        (&mut reader)
            .take(MAX_RESPONSE as u64 + 1)
            .read_to_end(&mut body)?;
        if body.len() > MAX_RESPONSE {
            return Err(OAuth2Error::Protocol(
                "the token response is too large".to_owned(),
            ));
        }
        body
    };

    Ok((status, String::from_utf8_lossy(&body).into_owned()))
}

fn read_chunked(reader: &mut impl BufRead) -> Result<Vec<u8>, OAuth2Error> {
    let mut body = Vec::new();
    loop {
        let mut size_line = String::new();
        reader.read_line(&mut size_line)?;
        let size =
            usize::from_str_radix(size_line.trim().split(';').next().unwrap_or_default(), 16)
                .map_err(|_| OAuth2Error::Protocol("invalid chunk size".to_owned()))?;
        if size == 0 {
            loop {
                let mut trailer = String::new();
                let read = reader.read_line(&mut trailer)?;
                if read == 0 || trailer == "\r\n" || trailer == "\n" {
                    break;
                }
            }
            return Ok(body);
        }
        if body.len() + size > MAX_RESPONSE {
            return Err(OAuth2Error::Protocol(
                "the token response is too large".to_owned(),
            ));
        }
        let mut chunk = vec![0u8; size];
        reader.read_exact(&mut chunk)?;
        body.extend_from_slice(&chunk);
        let mut terminator = [0u8; 2];
        reader.read_exact(&mut terminator)?;
    }
}

fn form_encode(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                output.push(char::from(*byte));
            }
            _ => output.push_str(&format!("%{byte:02X}")),
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    fn start_server(
        status: &'static str,
        response: Vec<u8>,
        chunked: bool,
    ) -> (u16, Arc<Mutex<String>>, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let captured = Arc::new(Mutex::new(String::new()));
        let captured_for_server = Arc::clone(&captured);
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accept");
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .expect("timeout");
            let mut reader = BufReader::new(stream.try_clone().expect("clone"));
            let mut writer = stream;

            let mut request = String::new();
            loop {
                let mut line = String::new();
                let read = reader.read_line(&mut line).expect("read request");
                if read == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
                request.push_str(&line);
            }
            let length = request
                .lines()
                .find_map(|line| line.strip_prefix("Content-Length: "))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let mut body = vec![0u8; length];
            reader.read_exact(&mut body).expect("read body");
            captured_for_server
                .lock()
                .expect("lock")
                .push_str(&String::from_utf8_lossy(&body));

            if chunked {
                writer
                    .write_all(
                        format!("{status}\r\nContent-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n")
                            .as_bytes(),
                    )
                    .expect("headers");
                for chunk in response.chunks(7) {
                    writer
                        .write_all(format!("{:x}\r\n", chunk.len()).as_bytes())
                        .expect("chunk size");
                    writer.write_all(chunk).expect("chunk");
                    writer.write_all(b"\r\n").expect("chunk end");
                }
                writer.write_all(b"0\r\n\r\n").expect("last chunk");
            } else {
                writer
                    .write_all(
                        format!(
                            "{status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            response.len()
                        )
                        .as_bytes(),
                    )
                    .expect("headers");
                writer.write_all(&response).expect("body");
            }
        });
        (port, captured, handle)
    }

    fn request(port: u16, refresh_token: &str) -> RefreshRequest<'static> {
        // Leak the strings so the returned request can borrow them in tests.
        let endpoint = Box::leak(format!("http://127.0.0.1:{port}/token").into_boxed_str());
        let client_id = Box::leak("client-1".to_owned().into_boxed_str());
        let secret = Box::leak("secret-1".to_owned().into_boxed_str());
        let refresh_token = Box::leak(refresh_token.to_owned().into_boxed_str());
        RefreshRequest {
            token_endpoint: endpoint,
            client_id,
            client_secret: Some(secret),
            refresh_token,
            scope: None,
        }
    }

    #[test]
    fn refreshes_a_token_and_form_encodes_the_fields() {
        let body = br#"{"access_token":"at-1","refresh_token":"rt-2","expires_in":3600,"token_type":"Bearer","scope":"mail"}"#;
        let (port, captured, handle) = start_server("HTTP/1.1 200 OK", body.to_vec(), false);
        let tokens = refresh_access_token(&request(port, "refresh token&x=1")).expect("refresh");
        handle.join().expect("server");

        assert_eq!(tokens.access_token, "at-1");
        assert_eq!(tokens.refresh_token.as_deref(), Some("rt-2"));
        assert_eq!(tokens.expires_in, Some(3600));
        let body = captured.lock().expect("lock").clone();
        assert_eq!(
            body,
            "grant_type=refresh_token&refresh_token=refresh%20token%26x%3D1&client_id=client-1&client_secret=secret-1"
        );
    }

    #[test]
    fn reads_a_chunked_response() {
        let body = br#"{"access_token":"chunked-token"}"#;
        let (port, _, handle) = start_server("HTTP/1.1 200 OK", body.to_vec(), true);
        let tokens = refresh_access_token(&request(port, "rt")).expect("refresh");
        assert_eq!(tokens.access_token, "chunked-token");
        handle.join().expect("server");
    }

    #[test]
    fn reports_a_provider_error_without_leaking_the_secret() {
        let body = br#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#;
        let (port, _, handle) = start_server("HTTP/1.1 400 Bad Request", body.to_vec(), false);
        let error =
            refresh_access_token(&request(port, "refresh-secret-value")).expect_err("must fail");
        let message = error.to_string();
        assert!(message.contains("invalid_grant"));
        assert!(!message.contains("refresh-secret-value"));
        assert!(!message.contains("secret-1"));
        handle.join().expect("server");
    }

    #[test]
    fn refuses_a_redirect() {
        let (port, _, handle) = start_server("HTTP/1.1 302 Found", b"moved".to_vec(), false);
        let error = refresh_access_token(&request(port, "rt")).expect_err("must fail");
        assert!(matches!(error, OAuth2Error::Refused(_)));
        handle.join().expect("server");
    }

    #[test]
    fn pkce_matches_the_rfc7636_vector() {
        let pkce = Pkce::from_verifier("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(
            pkce.challenge,
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let generated = Pkce::generate().expect("generate");
        assert_eq!(generated.verifier.len(), 43);
        assert!(!generated.challenge.is_empty());
        assert_ne!(generated.challenge, generated.verifier);
    }

    #[test]
    fn builds_an_authorization_url_with_pkce() {
        let url = authorization_url(&AuthorizeRequest {
            authorization_endpoint: "https://auth.example.test/authorize?tenant=1",
            client_id: "client 1",
            redirect_uri: "http://127.0.0.1:12345/callback",
            scope: "mail read",
            state: "state-1",
            code_challenge: "challenge-1",
        })
        .expect("url");
        assert!(url.starts_with("https://auth.example.test/authorize?tenant=1&"));
        assert!(url.contains("response_type=code"));
        assert!(url.contains("client_id=client%201"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A12345%2Fcallback"));
        assert!(url.contains("scope=mail%20read"));
        assert!(url.contains("state=state-1"));
        assert!(url.contains("code_challenge=challenge-1"));
        assert!(url.contains("code_challenge_method=S256"));

        let error = authorization_url(&AuthorizeRequest {
            authorization_endpoint: "https://auth.example.test/authorize",
            client_id: "client",
            redirect_uri: "https://example.test/callback",
            scope: "",
            state: "state",
            code_challenge: "challenge",
        })
        .expect_err("non-loopback redirect must fail");
        assert!(matches!(error, OAuth2Error::InvalidEndpoint(_)));
    }

    #[test]
    fn exchanges_an_authorization_code_with_pkce() {
        let body = br#"{"access_token":"code-token","refresh_token":"refresh-1"}"#;
        let (port, captured, handle) = start_server("HTTP/1.1 200 OK", body.to_vec(), false);
        let endpoint = format!("http://127.0.0.1:{port}/token");
        let tokens = exchange_code(&CodeExchangeRequest {
            token_endpoint: &endpoint,
            client_id: "client-1",
            client_secret: None,
            code: "code-1",
            redirect_uri: "http://127.0.0.1:9/callback",
            code_verifier: "verifier-1",
        })
        .expect("exchange");
        handle.join().expect("server");

        assert_eq!(tokens.access_token, "code-token");
        assert_eq!(tokens.refresh_token.as_deref(), Some("refresh-1"));
        let form = captured.lock().expect("lock").clone();
        assert_eq!(
            form,
            "grant_type=authorization_code&code=code-1&redirect_uri=http%3A%2F%2F127.0.0.1%3A9%2Fcallback&client_id=client-1&code_verifier=verifier-1"
        );
    }

    #[test]
    fn parses_and_validates_the_authorization_callback() {
        let code = parse_authorization_response(
            "http://127.0.0.1:9/callback?code=abc%2F123&state=s1",
            "s1",
        )
        .expect("code");
        assert_eq!(code, "abc/123");

        let error =
            parse_authorization_response("http://127.0.0.1:9/callback?code=abc&state=wrong", "s1")
                .expect_err("state must match");
        assert!(matches!(error, OAuth2Error::Protocol(_)));

        let error = parse_authorization_response(
            "http://127.0.0.1:9/callback?error=access_denied&error_description=User+denied",
            "s1",
        )
        .expect_err("provider error");
        assert!(matches!(error, OAuth2Error::Refused(_)));

        assert_eq!(random_state().expect("state").len(), 43);
    }

    #[test]
    fn revokes_a_refresh_token() {
        let (port, captured, handle) = start_server("HTTP/1.1 200 OK", Vec::new(), false);
        let endpoint = format!("http://127.0.0.1:{port}/revoke");
        revoke_token(&RevokeRequest {
            revocation_endpoint: &endpoint,
            client_id: "client-1",
            client_secret: Some("secret-1"),
            token: "refresh token",
            token_type_hint: Some("refresh_token"),
        })
        .expect("revoke");
        handle.join().expect("server");

        let form = captured.lock().expect("lock").clone();
        assert_eq!(
            form,
            "token=refresh%20token&client_id=client-1&client_secret=secret-1&token_type_hint=refresh_token"
        );
    }

    #[test]
    fn reports_a_revocation_error() {
        let body = br#"{"error":"unsupported_token_type","error_description":"cannot revoke"}"#;
        let (port, _, handle) = start_server("HTTP/1.1 400 Bad Request", body.to_vec(), false);
        let endpoint = format!("http://127.0.0.1:{port}/revoke");
        let error = revoke_token(&RevokeRequest {
            revocation_endpoint: &endpoint,
            client_id: "client-1",
            client_secret: None,
            token: "refresh",
            token_type_hint: None,
        })
        .expect_err("must fail");
        assert!(error.to_string().contains("unsupported_token_type"));
        handle.join().expect("server");
    }

    #[test]
    fn refuses_plaintext_to_a_remote_endpoint() {
        let error = parse_endpoint("http://example.test/token").expect_err("must fail");
        assert!(matches!(error, OAuth2Error::InvalidEndpoint(_)));
        assert!(parse_endpoint("https://example.test/token").is_ok());
        assert!(parse_endpoint("ftp://example.test/token").is_err());
        assert!(parse_endpoint("https://user:pass@example.test/token").is_err());
    }
}
