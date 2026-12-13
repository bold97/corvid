//! Password storage for Corvid.
//!
//! `KeyringSecretStore` uses the platform store: Windows Credential Manager, macOS Keychain, or
//! on Linux a keyutils session cache backed by the Secret Service (GNOME Keyring, KWallet).
//! Desktop Linux therefore persists credentials across reboots; a headless session without a
//! Secret Service provider cannot save them. A password is never written to SQLite, logs, or the
//! repository. `MemorySecretStore` is the test/fallback implementation.

use std::collections::HashMap;
use std::sync::Mutex;

#[derive(Debug, thiserror::Error)]
pub enum SecretError {
    #[error("keychain error: {0}")]
    Keychain(String),
}

pub trait SecretStore: Send + Sync {
    fn set(&self, account_id: i64, password: &str) -> Result<(), SecretError>;
    fn get(&self, account_id: i64) -> Result<Option<String>, SecretError>;
    fn delete(&self, account_id: i64) -> Result<(), SecretError>;

    /// OAuth2 refresh token, stored under the same service as the password.
    fn set_refresh_token(&self, account_id: i64, token: &str) -> Result<(), SecretError>;
    fn get_refresh_token(&self, account_id: i64) -> Result<Option<String>, SecretError>;
    fn delete_refresh_token(&self, account_id: i64) -> Result<(), SecretError>;
    /// OAuth2 client secret, for providers that still require one.
    fn set_client_secret(&self, account_id: i64, secret: &str) -> Result<(), SecretError>;
    fn get_client_secret(&self, account_id: i64) -> Result<Option<String>, SecretError>;
    fn delete_client_secret(&self, account_id: i64) -> Result<(), SecretError>;
}

/// In-memory store for tests; nothing leaves the process.
#[derive(Debug, Default)]
pub struct MemorySecretStore {
    values: Mutex<HashMap<i64, String>>,
    refresh_tokens: Mutex<HashMap<i64, String>>,
    client_secrets: Mutex<HashMap<i64, String>>,
}

impl SecretStore for MemorySecretStore {
    fn set(&self, account_id: i64, password: &str) -> Result<(), SecretError> {
        self.values
            .lock()
            .expect("secret store lock")
            .insert(account_id, password.to_owned());
        Ok(())
    }

    fn get(&self, account_id: i64) -> Result<Option<String>, SecretError> {
        Ok(self
            .values
            .lock()
            .expect("secret store lock")
            .get(&account_id)
            .cloned())
    }

    fn delete(&self, account_id: i64) -> Result<(), SecretError> {
        self.values
            .lock()
            .expect("secret store lock")
            .remove(&account_id);
        Ok(())
    }

    fn set_refresh_token(&self, account_id: i64, token: &str) -> Result<(), SecretError> {
        self.refresh_tokens
            .lock()
            .expect("secret store lock")
            .insert(account_id, token.to_owned());
        Ok(())
    }

    fn get_refresh_token(&self, account_id: i64) -> Result<Option<String>, SecretError> {
        Ok(self
            .refresh_tokens
            .lock()
            .expect("secret store lock")
            .get(&account_id)
            .cloned())
    }

    fn set_client_secret(&self, account_id: i64, secret: &str) -> Result<(), SecretError> {
        self.client_secrets
            .lock()
            .expect("secret store lock")
            .insert(account_id, secret.to_owned());
        Ok(())
    }

    fn get_client_secret(&self, account_id: i64) -> Result<Option<String>, SecretError> {
        Ok(self
            .client_secrets
            .lock()
            .expect("secret store lock")
            .get(&account_id)
            .cloned())
    }

    fn delete_refresh_token(&self, account_id: i64) -> Result<(), SecretError> {
        self.refresh_tokens
            .lock()
            .expect("secret store lock")
            .remove(&account_id);
        Ok(())
    }

    fn delete_client_secret(&self, account_id: i64) -> Result<(), SecretError> {
        self.client_secrets
            .lock()
            .expect("secret store lock")
            .remove(&account_id);
        Ok(())
    }
}

/// OS keychain store. The entry name is `account-<id>` under the `corvid` service.
#[derive(Debug, Clone)]
pub struct KeyringSecretStore {
    service: String,
}

impl Default for KeyringSecretStore {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyringSecretStore {
    pub fn new() -> Self {
        Self {
            service: "corvid".to_owned(),
        }
    }

    fn entry(&self, account_id: i64, suffix: &str) -> Result<keyring::Entry, SecretError> {
        keyring::Entry::new(&self.service, &format!("account-{account_id}{suffix}"))
            .map_err(|error| SecretError::Keychain(error.to_string()))
    }
}

impl SecretStore for KeyringSecretStore {
    fn set(&self, account_id: i64, password: &str) -> Result<(), SecretError> {
        self.entry(account_id, "")?
            .set_password(password)
            .map_err(|error| SecretError::Keychain(error.to_string()))
    }

    fn get(&self, account_id: i64) -> Result<Option<String>, SecretError> {
        match self.entry(account_id, "")?.get_password() {
            Ok(password) => Ok(Some(password)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(SecretError::Keychain(error.to_string())),
        }
    }

    fn delete(&self, account_id: i64) -> Result<(), SecretError> {
        match self.entry(account_id, "")?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(SecretError::Keychain(error.to_string())),
        }
    }

    fn set_refresh_token(&self, account_id: i64, token: &str) -> Result<(), SecretError> {
        self.entry(account_id, "-refresh")?
            .set_password(token)
            .map_err(|error| SecretError::Keychain(error.to_string()))
    }

    fn get_refresh_token(&self, account_id: i64) -> Result<Option<String>, SecretError> {
        match self.entry(account_id, "-refresh")?.get_password() {
            Ok(token) => Ok(Some(token)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(SecretError::Keychain(error.to_string())),
        }
    }

    fn delete_refresh_token(&self, account_id: i64) -> Result<(), SecretError> {
        match self.entry(account_id, "-refresh")?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(SecretError::Keychain(error.to_string())),
        }
    }

    fn set_client_secret(&self, account_id: i64, secret: &str) -> Result<(), SecretError> {
        self.entry(account_id, "-client-secret")?
            .set_password(secret)
            .map_err(|error| SecretError::Keychain(error.to_string()))
    }

    fn get_client_secret(&self, account_id: i64) -> Result<Option<String>, SecretError> {
        match self.entry(account_id, "-client-secret")?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(error) => Err(SecretError::Keychain(error.to_string())),
        }
    }

    fn delete_client_secret(&self, account_id: i64) -> Result<(), SecretError> {
        match self
            .entry(account_id, "-client-secret")?
            .delete_credential()
        {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(error) => Err(SecretError::Keychain(error.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_round_trip() {
        let store = MemorySecretStore::default();
        assert_eq!(store.get(7).expect("get"), None);
        store.set(7, "secret").expect("set");
        assert_eq!(store.get(7).expect("get"), Some("secret".to_owned()));
        store.delete(7).expect("delete");
        assert_eq!(store.get(7).expect("get"), None);
    }

    #[test]
    fn memory_store_keeps_oauth_secrets_separate() {
        let store = MemorySecretStore::default();
        store.set(7, "password").expect("password");
        store.set_refresh_token(7, "refresh").expect("refresh");
        store.set_client_secret(7, "client").expect("client");

        assert_eq!(store.get(7).expect("get"), Some("password".to_owned()));
        assert_eq!(
            store.get_refresh_token(7).expect("refresh"),
            Some("refresh".to_owned())
        );
        assert_eq!(
            store.get_client_secret(7).expect("client"),
            Some("client".to_owned())
        );

        store.delete_refresh_token(7).expect("delete refresh");
        store.delete_client_secret(7).expect("delete client");
        assert_eq!(store.get_refresh_token(7).expect("refresh"), None);
        assert_eq!(store.get_client_secret(7).expect("client"), None);
        assert_eq!(store.get(7).expect("password"), Some("password".to_owned()));
    }

    #[test]
    #[ignore = "writes to the real OS keychain (Linux needs an unlocked Secret Service)"]
    fn keyring_round_trip() {
        let store = KeyringSecretStore::new();
        let account_id = 9_999_999;
        store.set(account_id, "corvid-test").expect("set");
        assert_eq!(
            store.get(account_id).expect("get"),
            Some("corvid-test".to_owned())
        );
        store.delete(account_id).expect("delete");
        assert_eq!(store.get(account_id).expect("get"), None);
    }
}
