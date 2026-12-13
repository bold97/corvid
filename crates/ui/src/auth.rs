//! Turn the account dialog's auth choice into a `Credential`.
//!
//! Password accounts use the stored password. OAuth2 accounts refresh the access token inside
//! the worker thread (never on the UI thread) and persist a rotated refresh token back to the OS
//! keychain. An access token lives only in the worker's memory.

use corvid_core_mail::{RefreshRequest, refresh_access_token};
use corvid_core_secrets::{KeyringSecretStore, SecretStore};
use corvid_core_store::Credential;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthRequest {
    Password(String),
    OAuth2 {
        token_endpoint: String,
        client_id: String,
        client_secret: Option<String>,
        refresh_token: String,
        scope: Option<String>,
    },
}

/// Resolve the request into the credential used by IMAP/SMTP. Network I/O happens here; call it
/// from a background worker.
pub fn resolve(request: &AuthRequest, account_id: i64) -> Result<Credential, String> {
    match request {
        AuthRequest::Password(password) => Ok(Credential::Password(password.clone())),
        AuthRequest::OAuth2 {
            token_endpoint,
            client_id,
            client_secret,
            refresh_token,
            scope,
        } => {
            let tokens = refresh_access_token(&RefreshRequest {
                token_endpoint,
                client_id,
                client_secret: client_secret.as_deref(),
                refresh_token,
                scope: scope.as_deref(),
            })
            .map_err(|error| error.to_string())?;

            if let Some(rotated) = &tokens.refresh_token {
                KeyringSecretStore::new()
                    .set_refresh_token(account_id, rotated)
                    .map_err(|error| {
                        format!(
                            "the provider rotated the refresh token, but saving it failed: {error}"
                        )
                    })?;
            }
            Ok(Credential::OAuthBearer(tokens.access_token))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_requests_need_no_network() {
        let credential = resolve(&AuthRequest::Password("secret".to_owned()), 1).expect("resolve");
        assert_eq!(credential, Credential::Password("secret".to_owned()));
    }
}
