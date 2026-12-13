//! Browser authorization-code flow with PKCE.
//!
//! Opens the provider's authorization page in the system browser, listens on a loopback port
//! for one callback, validates the `state`, exchanges the code, and stores the refresh token in
//! the OS keychain. The listener is non-blocking with a 200 ms poll so it can time out; only a
//! state-mismatched request is ignored (it may be a favicon or a stale tab), while a provider
//! error ends the flow.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::time::{Duration, Instant};

use corvid_core_mail::{
    AuthorizeRequest, CodeExchangeRequest, OAuth2Error, Pkce, authorization_url, exchange_code,
    parse_authorization_response, random_state,
};
use corvid_core_secrets::{KeyringSecretStore, SecretStore};

const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);

pub struct AuthorizationRequest<'a> {
    pub authorization_endpoint: &'a str,
    pub token_endpoint: &'a str,
    pub client_id: &'a str,
    pub client_secret: Option<&'a str>,
    pub scope: &'a str,
    pub account_id: i64,
}

pub fn run(request: &AuthorizationRequest<'_>) -> Result<String, String> {
    let pkce = Pkce::generate().map_err(|error| error.to_string())?;
    let state = random_state().map_err(|error| error.to_string())?;
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| format!("could not open the callback listener: {error}"))?;
    let port = listener
        .local_addr()
        .map_err(|error| error.to_string())?
        .port();
    let redirect_uri = format!("http://127.0.0.1:{port}/callback");

    let url = authorization_url(&AuthorizeRequest {
        authorization_endpoint: request.authorization_endpoint,
        client_id: request.client_id,
        redirect_uri: &redirect_uri,
        scope: request.scope,
        state: &state,
        code_challenge: &pkce.challenge,
    })
    .map_err(|error| error.to_string())?;
    open_browser(&url)?;

    let code = wait_for_code(&listener, &state, CALLBACK_TIMEOUT)?;
    let tokens = exchange_code(&CodeExchangeRequest {
        token_endpoint: request.token_endpoint,
        client_id: request.client_id,
        client_secret: request.client_secret,
        code: &code,
        redirect_uri: &redirect_uri,
        code_verifier: &pkce.verifier,
    })
    .map_err(|error| error.to_string())?;

    let refresh_token = tokens.refresh_token.ok_or(
        "the provider returned no refresh token; make sure the authorization requests offline access",
    )?;
    KeyringSecretStore::new()
        .set_refresh_token(request.account_id, &refresh_token)
        .map_err(|error| format!("could not save the refresh token: {error}"))?;
    Ok("Authorization complete; the refresh token is saved in the OS keychain.".to_owned())
}

fn wait_for_code(
    listener: &TcpListener,
    expected_state: &str,
    timeout: Duration,
) -> Result<String, String> {
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("could not configure the callback listener: {error}"))?;
    let deadline = Instant::now() + timeout;

    while Instant::now() < deadline {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let request = read_request(&mut stream);
                let result = parse_authorization_response(request_path(&request), expected_state);
                let (status, body) = match &result {
                    Ok(_) => ("200 OK", success_page()),
                    Err(error) => ("400 Bad Request", error_page(&error.to_string())),
                };
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(response.as_bytes());
                match result {
                    Ok(code) => return Ok(code),
                    Err(OAuth2Error::Protocol(message)) if message.contains("state") => continue,
                    Err(error) => return Err(error.to_string()),
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(error) => return Err(format!("the callback listener failed: {error}")),
        }
    }
    Err("timed out waiting for the browser callback".to_owned())
}

fn read_request(stream: &mut TcpStream) -> String {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buffer = [0u8; 8192];
    let read = stream.read(&mut buffer).unwrap_or(0);
    String::from_utf8_lossy(&buffer[..read]).into_owned()
}

fn request_path(request: &str) -> &str {
    request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or("/")
}

fn success_page() -> String {
    "<!doctype html><meta charset=\"utf-8\"><title>Corvid</title><h1>Authorization complete</h1><p>You can close this window and return to Corvid.</p>".to_owned()
}

fn error_page(message: &str) -> String {
    format!(
        "<!doctype html><meta charset=\"utf-8\"><title>Corvid</title><h1>Authorization failed</h1><p>{}</p>",
        html_escape(message)
    )
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(target_os = "linux")]
fn open_browser(url: &str) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("could not open the browser: {error}"))
}

#[cfg(target_os = "macos")]
fn open_browser(url: &str) -> Result<(), String> {
    Command::new("open")
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("could not open the browser: {error}"))
}

#[cfg(target_os = "windows")]
fn open_browser(url: &str) -> Result<(), String> {
    Command::new("cmd")
        .args(["/C", "start", "", url])
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("could not open the browser: {error}"))
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
fn open_browser(url: &str) -> Result<(), String> {
    let _ = url;
    Err("opening a browser is not supported on this platform".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpStream;
    use std::thread;

    #[test]
    fn receives_and_acknowledges_the_callback() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("listener");
        let port = listener.local_addr().expect("addr").port();
        let browser = thread::spawn(move || {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect");
            stream
                .write_all(b"GET /callback?code=abc&state=s1 HTTP/1.1\r\nHost: x\r\n\r\n")
                .expect("request");
            let mut response = String::new();
            stream.read_to_string(&mut response).expect("response");
            assert!(response.starts_with("HTTP/1.1 200 OK"));
            assert!(response.contains("Authorization complete"));
        });

        let code = wait_for_code(&listener, "s1", Duration::from_secs(5)).expect("code");
        assert_eq!(code, "abc");
        browser.join().expect("browser");
    }
}
