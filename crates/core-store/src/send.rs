//! Send a message through SMTP and keep a local copy in the account's Sent folder.
//!
//! The protocol work lives in `core-mail`; this module is the application step that adds the
//! store copy, so the UI only has to collect settings and a password. A failed send never writes
//! the Sent copy: the local store is updated only after the server accepted the message.

use std::time::Duration;

use corvid_core_mail::{Security, SmtpClient, SmtpError};

use crate::{Credential, SmtpSettings, Store, StoreError};

#[derive(Debug, thiserror::Error)]
pub enum SendError {
    #[error("smtp: {0}")]
    Smtp(#[from] SmtpError),
    #[error("store: {0}")]
    Store(#[from] StoreError),
    #[error("configuration: {0}")]
    Config(String),
}

/// Connect, optionally authenticate, send `raw`, then import the same bytes into Sent.
///
/// `settings.username` empty means no SMTP AUTH (a local relay or the Mailpit lab); a real
/// provider needs a username and password. STARTTLS already re-EHLOs during the upgrade, so the
/// extra EHLO is only sent for implicit TLS and plaintext connections.
#[allow(clippy::too_many_arguments)]
pub fn send_and_save(
    store: &Store,
    account_id: i64,
    settings: &SmtpSettings,
    security: Security,
    password: &str,
    from: &str,
    recipients: &[String],
    raw: &[u8],
) -> Result<(), SendError> {
    send_and_save_with(
        store,
        account_id,
        settings,
        security,
        &Credential::Password(password.to_owned()),
        from,
        recipients,
        raw,
    )
}

/// Like [`send_and_save`], with either a password or an OAuth2 access token.
#[allow(clippy::too_many_arguments)]
pub fn send_and_save_with(
    store: &Store,
    account_id: i64,
    settings: &SmtpSettings,
    security: Security,
    credential: &Credential,
    from: &str,
    recipients: &[String],
    raw: &[u8],
) -> Result<(), SendError> {
    if settings.host.is_empty() {
        return Err(SendError::Config("the SMTP host is empty".to_owned()));
    }
    if settings.port == 0 {
        return Err(SendError::Config("the SMTP port is zero".to_owned()));
    }

    let mut client = SmtpClient::connect_with(
        &settings.host,
        settings.port,
        security,
        Duration::from_secs(30),
    )?;
    if security != Security::StartTls {
        client.ehlo("corvid.client")?;
    }
    if !settings.username.is_empty() {
        match credential {
            Credential::Password(password) => client.auth_plain(&settings.username, password)?,
            Credential::OAuthBearer(token) => {
                client.auth_xoauth2(&settings.username, token)?;
            }
        }
    }
    client.send(from, recipients, raw)?;
    let _ = client.quit();

    let sent = store.ensure_folder(account_id, "Sent", "sent")?;
    store.import_eml(account_id, sent, raw)?;
    Ok(())
}
