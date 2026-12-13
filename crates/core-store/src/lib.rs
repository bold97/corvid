//! Local storage for Corvid: SQLite metadata plus EML files, with atomic writes.
//!
//! Rules:
//! - A message body is written to a temporary file in the same folder, flushed, then renamed
//!   into place. A crash leaves the old state or the new state, never a partial "finished" file.
//! - File names are derived from a content hash or sanitized; no message-supplied path is used.
//! - The index and the EML on disk agree; the index is rebuildable from the EML files.
//! - Import/export uses standard formats; no proprietary client store is parsed.
//!
//! M1 implements the schema, atomic EML writes, and EML import. Search, flags, and protocol sync
//! come next.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use corvid_core_mail::{Address, ParsedMessage, parse};
use corvid_core_rules::{Rule, RuleField};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

pub mod send;
pub mod sync;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("message could not be parsed: {0}")]
    Mime(#[from] corvid_core_mail::MimeError),
    #[error("configuration: {0}")]
    Config(String),
}

/// A row from the `messages` table, with the JSON columns decoded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredMessage {
    pub id: i64,
    pub account_id: i64,
    pub folder_id: i64,
    pub uid: Option<i64>,
    pub message_id: Option<String>,
    pub subject: String,
    pub from: Vec<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub date: Option<String>,
    pub size: i64,
    pub flags: Vec<String>,
    pub eml_path: String,
    pub search_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: i64,
    pub address: String,
    pub display_name: String,
}

/// What an account removal deleted. EML files shared with another account are kept.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AccountRemoval {
    pub messages: usize,
    pub files_removed: usize,
    pub files_failed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folder {
    pub id: i64,
    pub account_id: i64,
    pub name: String,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportReport {
    pub imported: usize,
    pub skipped: usize,
    pub failed: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImapSettings {
    pub account_id: i64,
    pub host: String,
    pub port: u16,
    pub security: String,
    pub username: String,
}

/// How Corvid authenticates to IMAP and SMTP. An OAuth2 access token is used with SASL
/// XOAUTH2; it is short-lived and never stored in SQLite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Credential {
    Password(String),
    OAuthBearer(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmtpSettings {
    pub account_id: i64,
    pub host: String,
    pub port: u16,
    pub security: String,
    pub username: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthSettings {
    pub account_id: i64,
    pub auth_endpoint: String,
    pub token_endpoint: String,
    pub revocation_endpoint: String,
    pub client_id: String,
    pub scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FolderSync {
    pub uidvalidity: Option<u32>,
    pub uidnext: Option<u32>,
    pub last_uid: u32,
    pub last_sync_at: Option<String>,
    /// CONDSTORE/QRESYNC mod-sequence of the last successful sync.
    pub highest_modseq: Option<u64>,
}

pub struct Store {
    conn: Connection,
    eml_dir: PathBuf,
}

impl Store {
    /// Open (or create) a store and its EML folder.
    pub fn open(db_path: impl AsRef<Path>, eml_dir: impl AsRef<Path>) -> Result<Self, StoreError> {
        let eml_dir = eml_dir.as_ref().to_path_buf();
        fs::create_dir_all(&eml_dir)?;
        let conn = Connection::open(db_path)?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let store = Self { conn, eml_dir };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&self) -> Result<(), StoreError> {
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS accounts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                address TEXT NOT NULL,
                display_name TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS folders (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                role TEXT NOT NULL DEFAULT 'custom',
                UNIQUE(account_id, name)
            );
            CREATE TABLE IF NOT EXISTS account_settings (
                account_id INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
                imap_host TEXT NOT NULL,
                imap_port INTEGER NOT NULL,
                imap_security TEXT NOT NULL,
                imap_username TEXT NOT NULL,
                smtp_host TEXT NOT NULL DEFAULT '',
                smtp_port INTEGER NOT NULL DEFAULT 0,
                smtp_security TEXT NOT NULL DEFAULT '',
                smtp_username TEXT NOT NULL DEFAULT '',
                signature TEXT NOT NULL DEFAULT '',
                auth_kind TEXT NOT NULL DEFAULT 'password',
                oauth_auth_endpoint TEXT NOT NULL DEFAULT '',
                oauth_token_endpoint TEXT NOT NULL DEFAULT '',
                oauth_revocation_endpoint TEXT NOT NULL DEFAULT '',
                oauth_client_id TEXT NOT NULL DEFAULT '',
                oauth_scope TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE IF NOT EXISTS folder_sync (
                folder_id INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
                uidvalidity INTEGER,
                uidnext INTEGER,
                last_uid INTEGER NOT NULL DEFAULT 0,
                last_sync_at TEXT,
                highest_modseq INTEGER
            );
            CREATE TABLE IF NOT EXISTS messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
                folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
                uid INTEGER,
                message_id TEXT,
                subject TEXT NOT NULL DEFAULT '',
                from_json TEXT NOT NULL DEFAULT '[]',
                to_json TEXT NOT NULL DEFAULT '[]',
                cc_json TEXT NOT NULL DEFAULT '[]',
                date TEXT,
                size INTEGER NOT NULL DEFAULT 0,
                flags_json TEXT NOT NULL DEFAULT '[]',
                eml_path TEXT NOT NULL,
                search_text TEXT NOT NULL DEFAULT '',
                deleted_at TEXT
            );
            CREATE INDEX IF NOT EXISTS messages_folder_idx ON messages(folder_id, date);
            CREATE INDEX IF NOT EXISTS messages_message_id_idx ON messages(account_id, message_id);
            CREATE INDEX IF NOT EXISTS messages_eml_idx ON messages(eml_path);
            CREATE TABLE IF NOT EXISTS rules (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                account_id INTEGER REFERENCES accounts(id) ON DELETE CASCADE,
                position INTEGER NOT NULL DEFAULT 0,
                enabled INTEGER NOT NULL DEFAULT 1,
                field TEXT NOT NULL,
                value TEXT NOT NULL,
                move_to TEXT,
                mark_seen INTEGER NOT NULL DEFAULT 0,
                mark_flagged INTEGER NOT NULL DEFAULT 0
            );
            "#,
        )?;

        // Full-text index over subject and body. The trigram tokenizer handles CJK substrings
        // without a dictionary; queries shorter than three characters fall back to LIKE.
        let fts_existed = self
            .conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'messages_fts'",
                [],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        self.conn.execute_batch(
            r#"
            CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
                subject,
                search_text,
                content='messages',
                content_rowid='id',
                tokenize='trigram'
            );
            CREATE TRIGGER IF NOT EXISTS messages_fts_ai AFTER INSERT ON messages BEGIN
                INSERT INTO messages_fts(rowid, subject, search_text)
                VALUES (new.id, new.subject, new.search_text);
            END;
            CREATE TRIGGER IF NOT EXISTS messages_fts_ad AFTER DELETE ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, subject, search_text)
                VALUES ('delete', old.id, old.subject, old.search_text);
            END;
            CREATE TRIGGER IF NOT EXISTS messages_fts_au
            AFTER UPDATE OF subject, search_text ON messages BEGIN
                INSERT INTO messages_fts(messages_fts, rowid, subject, search_text)
                VALUES ('delete', old.id, old.subject, old.search_text);
                INSERT INTO messages_fts(rowid, subject, search_text)
                VALUES (new.id, new.subject, new.search_text);
            END;
            "#,
        )?;
        if !fts_existed {
            // A store created before the index existed: index its messages once.
            self.conn.execute(
                "INSERT INTO messages_fts(messages_fts) VALUES('rebuild')",
                [],
            )?;
        }

        // Stores created before SMTP settings existed get the columns without losing accounts.
        self.ensure_column("account_settings", "smtp_host", "TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column(
            "account_settings",
            "smtp_port",
            "INTEGER NOT NULL DEFAULT 0",
        )?;
        self.ensure_column(
            "account_settings",
            "smtp_security",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "account_settings",
            "smtp_username",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column("account_settings", "signature", "TEXT NOT NULL DEFAULT ''")?;
        self.ensure_column("messages", "deleted_at", "TEXT")?;
        self.ensure_column("folder_sync", "highest_modseq", "INTEGER")?;
        self.ensure_column(
            "account_settings",
            "auth_kind",
            "TEXT NOT NULL DEFAULT 'password'",
        )?;
        self.ensure_column(
            "account_settings",
            "oauth_auth_endpoint",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "account_settings",
            "oauth_token_endpoint",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "account_settings",
            "oauth_revocation_endpoint",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "account_settings",
            "oauth_client_id",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        self.ensure_column(
            "account_settings",
            "oauth_scope",
            "TEXT NOT NULL DEFAULT ''",
        )?;
        Ok(())
    }

    fn ensure_column(&self, table: &str, column: &str, definition: &str) -> Result<(), StoreError> {
        let mut statement = self.conn.prepare(&format!("PRAGMA table_info({table})"))?;
        let names: Vec<String> = statement
            .query_map([], |row| row.get::<_, String>(1))?
            .collect::<Result<_, _>>()?;
        drop(statement);
        if !names.iter().any(|name| name == column) {
            self.conn.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN {column} {definition}"
            ))?;
        }
        Ok(())
    }

    pub fn add_account(&self, address: &str, display_name: &str) -> Result<i64, StoreError> {
        self.conn.execute(
            "INSERT INTO accounts (address, display_name, created_at) VALUES (?1, ?2, datetime('now'))",
            params![address, display_name],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn add_folder(&self, account_id: i64, name: &str, role: &str) -> Result<i64, StoreError> {
        self.conn.execute(
            "INSERT INTO folders (account_id, name, role) VALUES (?1, ?2, ?3)",
            params![account_id, name, role],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Change the address and display name of an existing account.
    ///
    /// The address is unique; a duplicate returns the database constraint error. Messages and
    /// settings keep pointing at the same account id.
    pub fn update_account(
        &self,
        account_id: i64,
        address: &str,
        display_name: &str,
    ) -> Result<bool, StoreError> {
        let changed = self.conn.execute(
            "UPDATE accounts SET address = ?1, display_name = ?2 WHERE id = ?3",
            params![address, display_name, account_id],
        )?;
        Ok(changed > 0)
    }

    /// Delete an account, its folders/messages/settings/rules (by foreign-key cascade), and the
    /// EML files no other account still references.
    ///
    /// Keychain entries are removed by the caller, which owns the secret store. File cleanup is
    /// best effort after the database commit: `files_failed` counts files that could not be
    /// removed. Paths outside the store's EML directory are never deleted.
    pub fn remove_account(&self, account_id: i64) -> Result<AccountRemoval, StoreError> {
        let paths: Vec<String> = {
            let mut statement = self
                .conn
                .prepare("SELECT DISTINCT eml_path FROM messages WHERE account_id = ?1")?;
            let rows = statement.query_map(params![account_id], |row| row.get(0))?;
            rows.collect::<Result<Vec<String>, _>>()?
        };
        if paths.is_empty()
            && self
                .conn
                .query_row(
                    "SELECT 1 FROM accounts WHERE id = ?1",
                    params![account_id],
                    |_| Ok(()),
                )
                .optional()?
                .is_none()
        {
            return Ok(AccountRemoval::default());
        }

        let transaction = self.conn.unchecked_transaction()?;
        let messages: i64 = transaction.query_row(
            "SELECT COUNT(*) FROM messages WHERE account_id = ?1",
            params![account_id],
            |row| row.get(0),
        )?;
        transaction.execute("DELETE FROM accounts WHERE id = ?1", params![account_id])?;
        transaction.commit()?;

        let mut removal = AccountRemoval {
            messages: usize::try_from(messages).unwrap_or(0),
            ..AccountRemoval::default()
        };
        for path in paths {
            let still_used: i64 = self.conn.query_row(
                "SELECT COUNT(*) FROM messages WHERE eml_path = ?1",
                params![&path],
                |row| row.get(0),
            )?;
            if still_used > 0 {
                continue;
            }
            let file = Path::new(&path);
            if !file.starts_with(&self.eml_dir) || file == self.eml_dir {
                removal.files_failed += 1;
                continue;
            }
            match fs::remove_file(file) {
                Ok(()) => removal.files_removed += 1,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => removal.files_failed += 1,
            }
        }
        Ok(removal)
    }

    /// Parse and store a raw message. A duplicate Message-ID (or identical bytes) returns the
    /// existing row instead of inserting a second copy.
    pub fn import_eml(
        &self,
        account_id: i64,
        folder_id: i64,
        raw: &[u8],
    ) -> Result<i64, StoreError> {
        self.import_eml_with_uid(account_id, folder_id, None, raw)
    }

    /// Import a message and, when the server gave one, its IMAP UID.
    pub fn import_eml_with_uid(
        &self,
        account_id: i64,
        folder_id: i64,
        uid: Option<u32>,
        raw: &[u8],
    ) -> Result<i64, StoreError> {
        let parsed = parse(raw)?;

        if let Some(existing) =
            self.find_by_message_id(account_id, folder_id, parsed.message_id.as_deref())?
        {
            if let Some(uid) = uid {
                self.set_uid(existing, uid)?;
            }
            return Ok(existing);
        }

        let file_name = format!("{}.eml", hex_sha256(raw));
        let eml_path = self.eml_dir.join(&file_name);
        if eml_path.exists() {
            if let Some(existing) =
                self.find_by_eml_path(account_id, folder_id, &eml_path.to_string_lossy())?
            {
                if let Some(uid) = uid {
                    self.set_uid(existing, uid)?;
                }
                return Ok(existing);
            }
        } else {
            self.put_eml_atomic(&file_name, raw)?;
        }

        let message_id = parsed.message_id.clone();
        let subject = parsed.subject.clone();
        let from_json = serde_json::to_string(&parsed.from)?;
        let to_json = serde_json::to_string(&parsed.to)?;
        let cc_json = serde_json::to_string(&parsed.cc)?;
        let date = parsed.date.clone();
        let eml_path = eml_path.to_string_lossy().into_owned();
        let search_text = build_search_text(&parsed);

        self.conn.execute(
            "INSERT INTO messages (
                account_id, folder_id, uid, message_id, subject, from_json, to_json, cc_json,
                date, size, flags_json, eml_path, search_text
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                account_id,
                folder_id,
                uid.map(i64::from),
                message_id,
                subject,
                from_json,
                to_json,
                cc_json,
                date,
                raw.len() as i64,
                "[]",
                eml_path,
                search_text,
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Deduplicate within one folder: the same Message-ID in two folders (for example INBOX and
    /// Archive) is two stored messages, each with its own UID and flags.
    pub fn find_by_message_id(
        &self,
        account_id: i64,
        folder_id: i64,
        message_id: Option<&str>,
    ) -> Result<Option<i64>, StoreError> {
        let Some(message_id) = message_id else {
            return Ok(None);
        };
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM messages
                 WHERE account_id = ?1 AND folder_id = ?2 AND message_id = ?3 LIMIT 1",
                params![account_id, folder_id, message_id],
                |row| row.get(0),
            )
            .optional()?)
    }

    /// The same content-addressed EML can back rows in several folders.
    pub fn find_by_eml_path(
        &self,
        account_id: i64,
        folder_id: i64,
        eml_path: &str,
    ) -> Result<Option<i64>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM messages
                 WHERE account_id = ?1 AND folder_id = ?2 AND eml_path = ?3 LIMIT 1",
                params![account_id, folder_id, eml_path],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn list_messages(
        &self,
        folder_id: i64,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        let mut statement = self.conn.prepare(
            "SELECT id, account_id, folder_id, uid, message_id, subject, from_json, to_json,
                    cc_json, date, size, flags_json, eml_path, search_text
             FROM messages WHERE folder_id = ?1 AND deleted_at IS NULL
             ORDER BY date DESC, id DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![folder_id, limit as i64], row_to_message)?;
        let mut messages = Vec::new();
        for row in rows {
            messages.push(row?);
        }
        Ok(messages)
    }

    pub fn get_message(&self, id: i64) -> Result<Option<StoredMessage>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, account_id, folder_id, uid, message_id, subject, from_json, to_json,
                        cc_json, date, size, flags_json, eml_path, search_text
                 FROM messages WHERE id = ?1",
                params![id],
                row_to_message,
            )
            .optional()?)
    }

    /// Full-text search over subject and body. The query is a literal phrase, never FTS
    /// syntax. Three or more characters with at least one alphanumeric/CJK character use the
    /// trigram FTS index, ranked by BM25; shorter or punctuation-only queries use a LIKE scan.
    pub fn search_messages(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<StoredMessage>, StoreError> {
        let query = query.trim();
        if query.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }

        let mut messages = Vec::new();
        let use_fts = query.chars().count() >= 3 && query.chars().any(char::is_alphanumeric);
        if use_fts {
            let match_query = format!("\"{}\"", query.replace('"', "\"\""));
            let mut statement = self.conn.prepare(
                "SELECT m.id, m.account_id, m.folder_id, m.uid, m.message_id, m.subject,
                        m.from_json, m.to_json, m.cc_json, m.date, m.size, m.flags_json,
                        m.eml_path, m.search_text
                 FROM messages m
                 JOIN messages_fts ON messages_fts.rowid = m.id
                 WHERE messages_fts MATCH ?1 AND m.deleted_at IS NULL
                 ORDER BY bm25(messages_fts), m.date DESC
                 LIMIT ?2",
            )?;
            let rows = statement.query_map(params![match_query, limit as i64], row_to_message)?;
            for row in rows {
                messages.push(row?);
            }
        } else {
            let pattern = format!("%{}%", escape_like(query));
            let mut statement = self.conn.prepare(
                "SELECT id, account_id, folder_id, uid, message_id, subject, from_json, to_json,
                        cc_json, date, size, flags_json, eml_path, search_text
                 FROM messages
                 WHERE deleted_at IS NULL
                   AND (subject LIKE ?1 ESCAPE '\\' OR search_text LIKE ?1 ESCAPE '\\')
                 ORDER BY date DESC, id DESC
                 LIMIT ?2",
            )?;
            let rows = statement.query_map(params![pattern, limit as i64], row_to_message)?;
            for row in rows {
                messages.push(row?);
            }
        }
        Ok(messages)
    }

    pub fn list_accounts(&self) -> Result<Vec<Account>, StoreError> {
        let mut statement = self
            .conn
            .prepare("SELECT id, address, display_name FROM accounts ORDER BY id")?;
        let rows = statement.query_map([], |row| {
            Ok(Account {
                id: row.get(0)?,
                address: row.get(1)?,
                display_name: row.get(2)?,
            })
        })?;
        let mut accounts = Vec::new();
        for row in rows {
            accounts.push(row?);
        }
        Ok(accounts)
    }

    /// Append a rule. `account_id: None` applies it to every account; `move_to` is a folder name.
    pub fn add_rule(
        &self,
        account_id: Option<i64>,
        field: RuleField,
        value: &str,
        move_to: Option<&str>,
        mark_seen: bool,
        mark_flagged: bool,
    ) -> Result<i64, StoreError> {
        let position: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(position), 0) + 1 FROM rules",
            [],
            |row| row.get(0),
        )?;
        self.conn.execute(
            "INSERT INTO rules
                (account_id, position, enabled, field, value, move_to, mark_seen, mark_flagged)
             VALUES (?1, ?2, 1, ?3, ?4, ?5, ?6, ?7)",
            params![
                account_id,
                position,
                field.as_str(),
                value,
                move_to,
                mark_seen,
                mark_flagged
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Every rule, in evaluation order.
    pub fn list_rules(&self) -> Result<Vec<Rule>, StoreError> {
        let mut statement = self.conn.prepare(
            "SELECT id, account_id, position, enabled, field, value, move_to, mark_seen,
                    mark_flagged
             FROM rules ORDER BY position, id",
        )?;
        let rows = statement.query_map([], |row| {
            let field: String = row.get(4)?;
            Ok(Rule {
                id: row.get(0)?,
                account_id: row.get(1)?,
                position: row.get(2)?,
                enabled: row.get(3)?,
                field: RuleField::parse(&field).unwrap_or(RuleField::Subject),
                value: row.get(5)?,
                move_to: row.get(6)?,
                mark_seen: row.get(7)?,
                mark_flagged: row.get(8)?,
            })
        })?;
        let mut rules = Vec::new();
        for row in rows {
            rules.push(row?);
        }
        Ok(rules)
    }

    /// True when a row changed.
    pub fn set_rule_enabled(&self, id: i64, enabled: bool) -> Result<bool, StoreError> {
        let changed = self.conn.execute(
            "UPDATE rules SET enabled = ?2 WHERE id = ?1",
            params![id, enabled],
        )?;
        Ok(changed > 0)
    }

    /// True when a row was removed.
    pub fn delete_rule(&self, id: i64) -> Result<bool, StoreError> {
        let changed = self
            .conn
            .execute("DELETE FROM rules WHERE id = ?1", params![id])?;
        Ok(changed > 0)
    }

    pub fn find_account_by_address(&self, address: &str) -> Result<Option<Account>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, address, display_name FROM accounts WHERE address = ?1 LIMIT 1",
                params![address],
                |row| {
                    Ok(Account {
                        id: row.get(0)?,
                        address: row.get(1)?,
                        display_name: row.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    /// Save the IMAP connection settings for an account (one row per account).
    pub fn set_imap_settings(
        &self,
        account_id: i64,
        host: &str,
        port: u16,
        security: &str,
        username: &str,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO account_settings (account_id, imap_host, imap_port, imap_security, imap_username)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(account_id) DO UPDATE SET
                imap_host = excluded.imap_host,
                imap_port = excluded.imap_port,
                imap_security = excluded.imap_security,
                imap_username = excluded.imap_username",
            params![account_id, host, port as i64, security, username],
        )?;
        Ok(())
    }

    pub fn get_imap_settings(&self, account_id: i64) -> Result<Option<ImapSettings>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT account_id, imap_host, imap_port, imap_security, imap_username
                 FROM account_settings WHERE account_id = ?1",
                params![account_id],
                |row| {
                    let port: i64 = row.get(2)?;
                    Ok(ImapSettings {
                        account_id: row.get(0)?,
                        host: row.get(1)?,
                        port: u16::try_from(port).unwrap_or(0),
                        security: row.get(3)?,
                        username: row.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    /// Save SMTP settings for sending. The account's IMAP settings must exist first (the account
    /// dialog saves both together).
    pub fn set_smtp_settings(
        &self,
        account_id: i64,
        host: &str,
        port: u16,
        security: &str,
        username: &str,
    ) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE account_settings
             SET smtp_host = ?2, smtp_port = ?3, smtp_security = ?4, smtp_username = ?5
             WHERE account_id = ?1",
            params![account_id, host, port as i64, security, username],
        )?;
        if changed == 0 {
            return Err(StoreError::Config(
                "save the IMAP settings before the SMTP settings".to_owned(),
            ));
        }
        Ok(())
    }

    /// `None` when SMTP was never configured for this account.
    pub fn get_smtp_settings(&self, account_id: i64) -> Result<Option<SmtpSettings>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT account_id, smtp_host, smtp_port, smtp_security, smtp_username
                 FROM account_settings WHERE account_id = ?1",
                params![account_id],
                |row| {
                    let port: i64 = row.get(2)?;
                    Ok(SmtpSettings {
                        account_id: row.get(0)?,
                        host: row.get(1)?,
                        port: u16::try_from(port).unwrap_or(0),
                        security: row.get(3)?,
                        username: row.get(4)?,
                    })
                },
            )
            .optional()?
            .filter(|settings: &SmtpSettings| !settings.host.is_empty()))
    }

    /// Store the plain-text signature. Like the SMTP settings, this needs an existing
    /// `account_settings` row (the dialog saves IMAP settings first).
    pub fn set_signature(&self, account_id: i64, signature: &str) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE account_settings SET signature = ?2 WHERE account_id = ?1",
            params![account_id, signature],
        )?;
        if changed == 0 {
            return Err(StoreError::Config(
                "save the IMAP settings before the signature".to_owned(),
            ));
        }
        Ok(())
    }

    /// The account's signature, or an empty string when it has none.
    pub fn get_signature(&self, account_id: i64) -> Result<String, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT signature FROM account_settings WHERE account_id = ?1",
                params![account_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_default())
    }

    /// `password` or `oauth2`. The IMAP settings row must already exist.
    pub fn set_auth_kind(&self, account_id: i64, kind: &str) -> Result<(), StoreError> {
        if !matches!(kind, "password" | "oauth2") {
            return Err(StoreError::Config(format!("unknown auth kind: {kind}")));
        }
        let changed = self.conn.execute(
            "UPDATE account_settings SET auth_kind = ?2 WHERE account_id = ?1",
            params![account_id, kind],
        )?;
        if changed == 0 {
            return Err(StoreError::Config(
                "save the IMAP settings before the auth kind".to_owned(),
            ));
        }
        Ok(())
    }

    /// Defaults to `password` when the account has no settings row.
    pub fn get_auth_kind(&self, account_id: i64) -> Result<String, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT auth_kind FROM account_settings WHERE account_id = ?1",
                params![account_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_else(|| "password".to_owned()))
    }

    /// Save the OAuth2 endpoint/client id/scope. The client secret and refresh token live in the
    /// OS keychain, never here.
    pub fn set_oauth_settings(
        &self,
        account_id: i64,
        auth_endpoint: &str,
        token_endpoint: &str,
        revocation_endpoint: &str,
        client_id: &str,
        scope: &str,
    ) -> Result<(), StoreError> {
        let changed = self.conn.execute(
            "UPDATE account_settings
             SET oauth_auth_endpoint = ?2, oauth_token_endpoint = ?3,
                 oauth_revocation_endpoint = ?4, oauth_client_id = ?5, oauth_scope = ?6
             WHERE account_id = ?1",
            params![
                account_id,
                auth_endpoint,
                token_endpoint,
                revocation_endpoint,
                client_id,
                scope
            ],
        )?;
        if changed == 0 {
            return Err(StoreError::Config(
                "save the IMAP settings before the OAuth2 settings".to_owned(),
            ));
        }
        Ok(())
    }

    /// `None` when no token endpoint is configured.
    pub fn get_oauth_settings(&self, account_id: i64) -> Result<Option<OAuthSettings>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT account_id, oauth_auth_endpoint, oauth_token_endpoint,
                        oauth_revocation_endpoint, oauth_client_id, oauth_scope
                 FROM account_settings WHERE account_id = ?1",
                params![account_id],
                |row| {
                    Ok(OAuthSettings {
                        account_id: row.get(0)?,
                        auth_endpoint: row.get(1)?,
                        token_endpoint: row.get(2)?,
                        revocation_endpoint: row.get(3)?,
                        client_id: row.get(4)?,
                        scope: row.get(5)?,
                    })
                },
            )
            .optional()?
            .filter(|settings: &OAuthSettings| !settings.token_endpoint.is_empty()))
    }

    pub fn set_uid(&self, message_id: i64, uid: u32) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE messages SET uid = ?1 WHERE id = ?2",
            params![i64::from(uid), message_id],
        )?;
        Ok(())
    }

    /// Hide a message without deleting its row, so an Undo can restore it.
    pub fn soft_delete_message(&self, id: i64) -> Result<bool, StoreError> {
        Ok(self.conn.execute(
            "UPDATE messages SET deleted_at = datetime('now')
             WHERE id = ?1 AND deleted_at IS NULL",
            params![id],
        )? > 0)
    }

    /// Undo a soft delete.
    pub fn restore_message(&self, id: i64) -> Result<bool, StoreError> {
        Ok(self.conn.execute(
            "UPDATE messages SET deleted_at = NULL
             WHERE id = ?1 AND deleted_at IS NOT NULL",
            params![id],
        )? > 0)
    }

    /// Permanently remove soft-deleted rows (optionally for one account). The EML files stay;
    /// they are content-addressed and may back rows elsewhere.
    pub fn purge_deleted_messages(&self, account_id: Option<i64>) -> Result<usize, StoreError> {
        let deleted = match account_id {
            Some(account_id) => self.conn.execute(
                "DELETE FROM messages WHERE deleted_at IS NOT NULL AND account_id = ?1",
                params![account_id],
            )?,
            None => self
                .conn
                .execute("DELETE FROM messages WHERE deleted_at IS NOT NULL", [])?,
        };
        Ok(deleted)
    }

    /// Delete one message row. The content-addressed EML file may still back rows in other
    /// folders, so it is left on disk.
    pub fn delete_message(&self, id: i64) -> Result<bool, StoreError> {
        Ok(self
            .conn
            .execute("DELETE FROM messages WHERE id = ?1", params![id])?
            > 0)
    }

    pub fn set_flags(&self, message_id: i64, flags: &[String]) -> Result<(), StoreError> {
        self.conn.execute(
            "UPDATE messages SET flags_json = ?1 WHERE id = ?2",
            params![serde_json::to_string(flags)?, message_id],
        )?;
        Ok(())
    }

    /// Update flags for a message known by account/folder/UID; true when a row changed.
    pub fn set_flags_for_uid(
        &self,
        account_id: i64,
        folder_id: i64,
        uid: u32,
        flags: &[String],
    ) -> Result<bool, StoreError> {
        let changed = self.conn.execute(
            "UPDATE messages SET flags_json = ?1
             WHERE account_id = ?2 AND folder_id = ?3 AND uid = ?4",
            params![
                serde_json::to_string(flags)?,
                account_id,
                folder_id,
                i64::from(uid)
            ],
        )?;
        Ok(changed > 0)
    }

    /// Delete messages whose IMAP UID is no longer present on the server (EXPUNGE handling).
    ///
    /// Messages without a UID — local drafts and imported EML — are never touched. The delete
    /// runs in a transaction, so a crash leaves either all stale rows or none of them.
    pub fn retain_server_uids(
        &self,
        account_id: i64,
        folder_id: i64,
        present: &[u32],
    ) -> Result<usize, StoreError> {
        let present: std::collections::HashSet<i64> =
            present.iter().map(|uid| i64::from(*uid)).collect();
        let transaction = self.conn.unchecked_transaction()?;
        let stale = {
            let mut statement = transaction.prepare(
                "SELECT id, uid FROM messages
                 WHERE account_id = ?1 AND folder_id = ?2 AND uid IS NOT NULL",
            )?;
            let rows = statement.query_map(params![account_id, folder_id], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?))
            })?;
            let mut stale = Vec::new();
            for row in rows {
                let (id, uid) = row?;
                if !present.contains(&uid) {
                    stale.push(id);
                }
            }
            stale
        };
        let mut deleted = 0;
        for id in stale {
            deleted += transaction.execute("DELETE FROM messages WHERE id = ?1", params![id])?;
        }
        transaction.commit()?;
        Ok(deleted)
    }

    /// Delete specific server UIDs (QRESYNC `VANISHED`). Messages without a UID — local drafts
    /// and imported EML — are never touched. Runs in one transaction.
    pub fn delete_messages_by_uid(
        &self,
        account_id: i64,
        folder_id: i64,
        uids: &[u32],
    ) -> Result<usize, StoreError> {
        if uids.is_empty() {
            return Ok(0);
        }
        let transaction = self.conn.unchecked_transaction()?;
        let mut deleted = 0;
        for uid in uids {
            deleted += transaction.execute(
                "DELETE FROM messages
                 WHERE account_id = ?1 AND folder_id = ?2 AND uid = ?3",
                params![account_id, folder_id, i64::from(*uid)],
            )?;
        }
        transaction.commit()?;
        Ok(deleted)
    }

    pub fn get_folder_sync(&self, folder_id: i64) -> Result<FolderSync, StoreError> {
        let sync = self
            .conn
            .query_row(
                "SELECT uidvalidity, uidnext, last_uid, last_sync_at, highest_modseq
                 FROM folder_sync WHERE folder_id = ?1",
                params![folder_id],
                |row| {
                    let uidvalidity: Option<i64> = row.get(0)?;
                    let uidnext: Option<i64> = row.get(1)?;
                    let last_uid: i64 = row.get(2)?;
                    let highest_modseq: Option<i64> = row.get(4)?;
                    Ok(FolderSync {
                        uidvalidity: uidvalidity.and_then(|value| u32::try_from(value).ok()),
                        uidnext: uidnext.and_then(|value| u32::try_from(value).ok()),
                        last_uid: u32::try_from(last_uid).unwrap_or(0),
                        last_sync_at: row.get(3)?,
                        highest_modseq: highest_modseq.and_then(|value| u64::try_from(value).ok()),
                    })
                },
            )
            .optional()?;
        Ok(sync.unwrap_or_default())
    }

    pub fn set_folder_sync(
        &self,
        folder_id: i64,
        uidvalidity: Option<u32>,
        uidnext: Option<u32>,
        last_uid: u32,
        highest_modseq: Option<u64>,
    ) -> Result<(), StoreError> {
        self.conn.execute(
            "INSERT INTO folder_sync (
                folder_id, uidvalidity, uidnext, last_uid, last_sync_at, highest_modseq
             ) VALUES (?1, ?2, ?3, ?4, datetime('now'), ?5)
             ON CONFLICT(folder_id) DO UPDATE SET
                uidvalidity = excluded.uidvalidity,
                uidnext = excluded.uidnext,
                last_uid = excluded.last_uid,
                last_sync_at = excluded.last_sync_at,
                highest_modseq = excluded.highest_modseq",
            params![
                folder_id,
                uidvalidity.map(i64::from),
                uidnext.map(i64::from),
                i64::from(last_uid),
                highest_modseq.and_then(|value| i64::try_from(value).ok())
            ],
        )?;
        Ok(())
    }

    pub fn list_folders(&self, account_id: i64) -> Result<Vec<Folder>, StoreError> {
        let mut statement = self.conn.prepare(
            "SELECT id, account_id, name, role FROM folders WHERE account_id = ?1 ORDER BY id",
        )?;
        let rows = statement.query_map(params![account_id], |row| {
            Ok(Folder {
                id: row.get(0)?,
                account_id: row.get(1)?,
                name: row.get(2)?,
                role: row.get(3)?,
            })
        })?;
        let mut folders = Vec::new();
        for row in rows {
            folders.push(row?);
        }
        Ok(folders)
    }

    pub fn list_all_folders(&self) -> Result<Vec<Folder>, StoreError> {
        let mut statement = self
            .conn
            .prepare("SELECT id, account_id, name, role FROM folders ORDER BY account_id, id")?;
        let rows = statement.query_map([], |row| {
            Ok(Folder {
                id: row.get(0)?,
                account_id: row.get(1)?,
                name: row.get(2)?,
                role: row.get(3)?,
            })
        })?;
        let mut folders = Vec::new();
        for row in rows {
            folders.push(row?);
        }
        Ok(folders)
    }

    pub fn find_folder(&self, account_id: i64, name: &str) -> Result<Option<i64>, StoreError> {
        Ok(self
            .conn
            .query_row(
                "SELECT id FROM folders WHERE account_id = ?1 AND name = ?2 LIMIT 1",
                params![account_id, name],
                |row| row.get(0),
            )
            .optional()?)
    }

    pub fn ensure_folder(
        &self,
        account_id: i64,
        name: &str,
        role: &str,
    ) -> Result<i64, StoreError> {
        if let Some(id) = self.find_folder(account_id, name)? {
            self.conn.execute(
                "UPDATE folders SET role = ?2 WHERE id = ?1 AND role != ?2",
                params![id, role],
            )?;
            return Ok(id);
        }
        self.add_folder(account_id, name, role)
    }

    /// Read the raw EML for a stored message.
    pub fn load_eml(&self, message: &StoredMessage) -> Result<Vec<u8>, StoreError> {
        Ok(fs::read(&message.eml_path)?)
    }

    /// Import every `.eml` file in a folder; a bad file is reported, not fatal.
    pub fn import_folder(
        &self,
        account_id: i64,
        folder_id: i64,
        dir: impl AsRef<Path>,
    ) -> Result<ImportReport, StoreError> {
        let mut report = ImportReport::default();
        let mut entries: Vec<_> = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(|entry| entry.path());

        for entry in entries {
            let path = entry.path();
            if !path.is_file() {
                report.skipped += 1;
                continue;
            }
            let is_eml = path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("eml"));
            if !is_eml {
                report.skipped += 1;
                continue;
            }

            let result = fs::read(&path)
                .map_err(StoreError::from)
                .and_then(|raw| self.import_eml(account_id, folder_id, &raw));
            match result {
                Ok(_) => report.imported += 1,
                Err(error) => report.failed.push((
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("?")
                        .to_owned(),
                    error.to_string(),
                )),
            }
        }

        Ok(report)
    }

    /// Write an EML file atomically: temp file in the same folder, flush, rename into place.
    pub fn put_eml_atomic(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, StoreError> {
        let path = self.eml_dir.join(sanitize_eml_name(name));
        let mut temporary = NamedTempFile::new_in(&self.eml_dir)?;
        temporary.write_all(bytes)?;
        temporary.as_file().sync_all()?;

        match temporary.persist(&path) {
            Ok(_) => Ok(path),
            Err(error) => {
                let io_error = error.error;
                let file = error.file;
                if path.exists() {
                    // Windows cannot rename over an existing file; replace it explicitly. The
                    // content-addressed names make this path rare, and the caller still never
                    // sees a partial file.
                    fs::remove_file(&path)?;
                    file.persist(&path)
                        .map_err(|error| StoreError::Io(error.error))?;
                    Ok(path)
                } else {
                    Err(StoreError::Io(io_error))
                }
            }
        }
    }

    pub fn eml_dir(&self) -> &Path {
        &self.eml_dir
    }
}

/// Escape LIKE metacharacters so a search treats `%`, `_`, and `\` literally.
fn escape_like(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len() + 4);
    for character in value.chars() {
        if matches!(character, '\\' | '%' | '_') {
            escaped.push('\\');
        }
        escaped.push(character);
    }
    escaped
}

fn row_to_message(row: &rusqlite::Row<'_>) -> rusqlite::Result<StoredMessage> {
    let from_json: String = row.get(6)?;
    let to_json: String = row.get(7)?;
    let cc_json: String = row.get(8)?;
    let flags_json: String = row.get(11)?;

    Ok(StoredMessage {
        id: row.get(0)?,
        account_id: row.get(1)?,
        folder_id: row.get(2)?,
        uid: row.get(3)?,
        message_id: row.get(4)?,
        subject: row.get(5)?,
        from: serde_json::from_str(&from_json).unwrap_or_default(),
        to: serde_json::from_str(&to_json).unwrap_or_default(),
        cc: serde_json::from_str(&cc_json).unwrap_or_default(),
        date: row.get(9)?,
        size: row.get(10)?,
        flags: serde_json::from_str(&flags_json).unwrap_or_default(),
        eml_path: row.get(12)?,
        search_text: row.get(13)?,
    })
}

fn build_search_text(parsed: &ParsedMessage) -> String {
    let mut text = String::new();
    text.push_str(&parsed.subject);
    text.push('\n');
    for address in parsed.from.iter().chain(&parsed.to).chain(&parsed.cc) {
        if let Some(name) = &address.name {
            text.push_str(name);
            text.push(' ');
        }
        text.push_str(&address.email);
        text.push('\n');
    }
    if let Some(body) = &parsed.body_text {
        text.push_str(body);
    }
    text
}

/// Keep one plain file name. Content-hash names never need this, but user-facing imports do.
fn sanitize_eml_name(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("message.eml");
    let cleaned: String = base
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() || cleaned == "." || cleaned == ".." {
        "message.eml".to_owned()
    } else {
        cleaned
    }
}

fn hex_sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}
