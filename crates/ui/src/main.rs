//! Corvid's egui shell.
//!
//! The three-pane window reads accounts, folders, messages, and EML bodies from
//! `corvid-core-store`, and the reading pane parses the EML with `corvid-core-mail`. A demo mode
//! (`--demo`, or `CORVID_DEMO_FIXTURES`) seeds a throwaway store from the repository fixtures.
//! IMAP sync, a stoppable long-lived INBOX watch, and SMTP send run on background threads;
//! search and HTML rendering are later milestones.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use corvid_core_mail::{
    OutgoingAttachment, OutgoingMessage, RevokeRequest, Security, build as build_message,
    content_type_for, parse, revoke_token,
};
use corvid_core_rules::{Rule, RuleField};
use corvid_core_secrets::{KeyringSecretStore, SecretStore};
use corvid_core_security::{SanitizedHtml, sanitize_html, save_attachment as save_attachment_file};
use corvid_core_store::send::send_and_save_with;
use corvid_core_store::sync::{
    SyncReport, WatchReport, move_message, refresh_folders, sync_account_with, sync_all_folders,
    update_flags_with, watch_account_until_with,
};
use corvid_core_store::{Account, Folder, ImapSettings, SmtpSettings, Store, StoredMessage};
use eframe::egui;

mod auth;
mod oauth_flow;
mod reply;
use auth::AuthRequest;
use reply::{ReplyMode, compose_reply, with_signature};

fn main() -> eframe::Result<()> {
    let demo = std::env::args().any(|argument| argument == "--demo");
    // Screenshot/dev hook: open the composer on the first frame.
    let demo_compose = std::env::var("CORVID_DEMO_COMPOSE")
        .is_ok_and(|value| value == "1" || value.eq_ignore_ascii_case("true"));
    // Screenshot hook: force a theme; the View menu can change it at runtime.
    let theme = match std::env::var("CORVID_THEME").as_deref() {
        Ok("light") => Some(egui::ThemePreference::Light),
        Ok("dark") => Some(egui::ThemePreference::Dark),
        _ => None,
    };
    let no_persist = std::env::var_os("CORVID_NO_PERSIST").is_some();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1280.0, 800.0]),
        persist_window: !no_persist,
        ..Default::default()
    };
    eframe::run_native(
        "Corvid",
        options,
        Box::new(move |cc| {
            if let Some(theme) = theme {
                cc.egui_ctx.set_theme(theme);
            }
            apply_theme(&cc.egui_ctx);
            let mut app = CorvidApp::new(demo);
            if demo_compose {
                app.new_compose();
            }
            Ok(Box::new(app))
        }),
    )
}

struct FolderRow {
    folder: Folder,
}

struct SyncRequest {
    account_id: i64,
    folder_id: i64,
    host: String,
    auth: AuthRequest,
}

struct SendRequest {
    account_id: i64,
    envelope_from: String,
    recipients: Vec<String>,
    raw: Vec<u8>,
    smtp: SmtpSettings,
    security: Security,
    auth: AuthRequest,
    db_path: PathBuf,
    eml_dir: PathBuf,
}

struct BrowserAuthRequest {
    account_id: i64,
    auth_endpoint: String,
    token_endpoint: String,
    client_id: String,
    client_secret: Option<String>,
    scope: String,
}

struct RevokePrep {
    account_id: i64,
    endpoint: String,
    client_id: String,
    client_secret: Option<String>,
    token: Option<String>,
}

struct DeletedMessage {
    message_id: i64,
    account_id: i64,
    uid: Option<u32>,
    mailbox: String,
    settings: Option<ImapSettings>,
    auth: Option<AuthRequest>,
}

#[derive(Debug, Clone, Copy)]
enum SyncMode {
    Once,
    Watch,
}

#[derive(Debug, Clone, Copy)]
enum FlagAction {
    Seen(bool),
    Flagged(bool),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AuthKind {
    Password,
    OAuth2,
}

fn auth_kind_label(kind: AuthKind) -> &'static str {
    match kind {
        AuthKind::Password => "password",
        AuthKind::OAuth2 => "oauth2",
    }
}

fn auth_kind_from_label(label: &str) -> AuthKind {
    if label == "oauth2" {
        AuthKind::OAuth2
    } else {
        AuthKind::Password
    }
}

enum SyncOutcome {
    Sync(SyncReport),
    Watch(WatchReport),
}

/// A running worker sends progress after every IDLE event, then exactly one final outcome.
enum SyncUpdate {
    Progress {
        events: usize,
        timeouts: usize,
        imported: usize,
        flags_synced: usize,
        expunged: usize,
        filed: usize,
    },
    Finished(Result<SyncOutcome, String>),
}

struct CorvidApp {
    store: Option<Store>,
    store_error: Option<String>,
    data_dir: PathBuf,
    accounts: Vec<Account>,
    selected_account: Option<i64>,
    folders: Vec<FolderRow>,
    messages: Vec<StoredMessage>,
    selected_folder: Option<i64>,
    selected_message: Option<i64>,
    search_query: String,
    search_active: bool,
    attachment_dir: String,
    flag_receiver: Option<mpsc::Receiver<Result<String, String>>>,
    /// The message and its previous flags, kept so a failed server update can be reverted.
    flag_pending: Option<(i64, Vec<String>)>,
    rules_open: bool,
    shortcuts_open: bool,
    rules: Vec<Rule>,
    new_rule_field: RuleField,
    new_rule_value: String,
    new_rule_folder: String,
    new_rule_seen: bool,
    new_rule_flagged: bool,
    reader: Option<corvid_core_mail::ParsedMessage>,
    reader_html: Option<SanitizedHtml>,
    reader_error: Option<String>,
    status: String,
    compose_open: bool,
    draft_to: String,
    draft_cc: String,
    draft_subject: String,
    draft_body: String,
    draft_attachments: String,
    /// Attachments copied from a forwarded message; bytes, not paths.
    draft_forwarded_attachments: Vec<OutgoingAttachment>,
    import_open: bool,
    import_path: String,
    sync_receiver: Option<mpsc::Receiver<SyncUpdate>>,
    /// Set while a long-lived INBOX watch runs; the toolbar's Stop button flips it.
    watch_stop: Option<Arc<AtomicBool>>,
    account_open: bool,
    new_address: String,
    new_name: String,
    new_imap_host: String,
    new_imap_port: String,
    new_imap_security: Security,
    new_imap_user: String,
    new_imap_password: String,
    new_smtp_host: String,
    new_smtp_port: String,
    new_smtp_security: Security,
    new_smtp_user: String,
    new_signature: String,
    new_auth_kind: AuthKind,
    new_oauth_auth_endpoint: String,
    new_oauth_endpoint: String,
    new_oauth_revocation_endpoint: String,
    new_oauth_client_id: String,
    new_oauth_scope: String,
    new_oauth_refresh_token: String,
    new_oauth_client_secret: String,
    auth_flow_receiver: Option<mpsc::Receiver<Result<String, String>>>,
    revoke_receiver: Option<mpsc::Receiver<Result<String, String>>>,
    folder_receiver: Option<mpsc::Receiver<Result<String, String>>>,
    delete_receiver: Option<mpsc::Receiver<Result<String, String>>>,
    pending_delete: Option<i64>,
    purge_confirm: bool,
    pending_account_remove: Option<i64>,
    last_deleted: Option<DeletedMessage>,
    move_receiver: Option<mpsc::Receiver<Result<String, String>>>,
    move_dialog_open: bool,
    pending_move: Option<i64>,
    move_target: Option<i64>,
    remember_password: bool,
    secrets: KeyringSecretStore,
    send_receiver: Option<mpsc::Receiver<Result<String, String>>>,
}

impl CorvidApp {
    fn new(demo: bool) -> Self {
        let data_dir = std::env::var_os("CORVID_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("target/corvid-data"));
        let attachment_dir = data_dir.join("attachments").to_string_lossy().into_owned();
        let mut app = Self {
            store: None,
            store_error: None,
            data_dir,
            accounts: Vec::new(),
            selected_account: None,
            folders: Vec::new(),
            messages: Vec::new(),
            selected_folder: None,
            selected_message: None,
            search_query: String::new(),
            search_active: false,
            attachment_dir,
            flag_receiver: None,
            flag_pending: None,
            rules_open: false,
            shortcuts_open: false,
            rules: Vec::new(),
            new_rule_field: RuleField::Subject,
            new_rule_value: String::new(),
            new_rule_folder: String::new(),
            new_rule_seen: false,
            new_rule_flagged: false,
            reader: None,
            reader_html: None,
            reader_error: None,
            status: String::new(),
            compose_open: false,
            draft_to: String::new(),
            draft_cc: String::new(),
            draft_subject: String::new(),
            draft_body: String::new(),
            draft_attachments: String::new(),
            draft_forwarded_attachments: Vec::new(),
            import_open: false,
            import_path: "tools/lab/fixtures".to_owned(),
            sync_receiver: None,
            watch_stop: None,
            account_open: false,
            new_address: String::new(),
            new_name: String::new(),
            new_imap_host: String::new(),
            new_imap_port: "993".to_owned(),
            new_imap_security: Security::ImplicitTls,
            new_imap_user: String::new(),
            new_imap_password: String::new(),
            new_smtp_host: String::new(),
            new_smtp_port: "587".to_owned(),
            new_smtp_security: Security::StartTls,
            new_smtp_user: String::new(),
            new_signature: String::new(),
            new_auth_kind: AuthKind::Password,
            new_oauth_auth_endpoint: String::new(),
            new_oauth_endpoint: String::new(),
            new_oauth_revocation_endpoint: String::new(),
            new_oauth_client_id: String::new(),
            new_oauth_scope: String::new(),
            new_oauth_refresh_token: String::new(),
            new_oauth_client_secret: String::new(),
            auth_flow_receiver: None,
            revoke_receiver: None,
            folder_receiver: None,
            delete_receiver: None,
            pending_delete: None,
            purge_confirm: false,
            pending_account_remove: None,
            last_deleted: None,
            move_receiver: None,
            move_dialog_open: false,
            pending_move: None,
            move_target: None,
            remember_password: false,
            secrets: KeyringSecretStore::new(),
            send_receiver: None,
        };

        match Store::open(app.data_dir.join("mail.db"), app.data_dir.join("eml")) {
            Ok(store) => {
                app.store = Some(store);
                if demo {
                    app.seed_demo();
                }
                app.refresh();
            }
            Err(error) => {
                app.store_error = Some(error.to_string());
            }
        }
        app
    }

    fn seed_demo(&mut self) {
        let mut message = String::new();
        if let Some(store) = &self.store {
            match store.list_accounts() {
                Ok(accounts) if !accounts.is_empty() => {
                    message = "Store already has accounts; demo seeding skipped.".to_owned();
                }
                Ok(_) => match store.add_account("demo@example.test", "Demo") {
                    Ok(account) => {
                        let inbox = match store.ensure_folder(account, "Inbox", "inbox") {
                            Ok(id) => id,
                            Err(error) => {
                                message = format!("Demo inbox failed: {error}");
                                self.status = message;
                                return;
                            }
                        };
                        let _ = store.ensure_folder(account, "Drafts", "drafts");
                        let _ = store.ensure_folder(account, "Sent", "sent");
                        let _ = store.ensure_folder(account, "Trash", "trash");
                        let fixtures = demo_fixtures_dir();
                        match store.import_folder(account, inbox, &fixtures) {
                            Ok(report) => {
                                message = format!(
                                    "Demo: imported {} message(s) from {}",
                                    report.imported,
                                    fixtures.display()
                                );
                                if !report.failed.is_empty() {
                                    message.push_str(&format!(", {} failed", report.failed.len()));
                                }
                            }
                            Err(error) => message = format!("Demo import failed: {error}"),
                        }
                    }
                    Err(error) => message = format!("Demo account failed: {error}"),
                },
                Err(error) => message = format!("Could not list accounts: {error}"),
            }
        }
        self.status = message;
    }

    fn refresh(&mut self) {
        let (accounts, folders, error) = if let Some(store) = &self.store {
            let accounts = store.list_accounts().unwrap_or_default();
            let mut folders = Vec::new();
            let mut error = None;
            for account in &accounts {
                match store.list_folders(account.id) {
                    Ok(list) => {
                        for folder in list {
                            folders.push(FolderRow { folder });
                        }
                    }
                    Err(list_error) => error = Some(list_error.to_string()),
                }
            }
            (accounts, folders, error)
        } else {
            (Vec::new(), Vec::new(), None)
        };

        self.accounts = accounts;
        self.folders = folders;
        if let Some(error) = error {
            self.status = format!("Could not list folders: {error}");
        }

        let account_valid = self
            .selected_account
            .is_some_and(|id| self.accounts.iter().any(|account| account.id == id));
        if !account_valid {
            self.selected_account = self.accounts.first().map(|account| account.id);
        }
        let still_valid = self.selected_folder.is_some_and(|id| {
            self.folders.iter().any(|row| {
                row.folder.id == id && Some(row.folder.account_id) == self.selected_account
            })
        });
        if !still_valid {
            self.selected_folder = self
                .folders
                .iter()
                .find(|row| Some(row.folder.account_id) == self.selected_account)
                .map(|row| row.folder.id);
            self.selected_message = None;
        }
        if self.search_active {
            self.rerun_search();
        } else {
            self.load_messages();
        }
    }

    fn run_search(&mut self) {
        let query = self.search_query.trim().to_owned();
        if query.is_empty() {
            self.search_active = false;
            self.load_messages();
            self.status = "Search cleared.".to_owned();
            return;
        }
        let Some(store) = self.store.as_ref() else {
            return;
        };
        match store.search_messages(&query, 200) {
            Ok(messages) => {
                self.messages = messages;
                self.search_active = true;
                self.selected_message = self.messages.first().map(|message| message.id);
                self.load_reader();
                self.status = format!("{} result(s) for \"{query}\".", self.messages.len());
            }
            Err(error) => self.status = format!("Search failed: {error}"),
        }
    }

    /// Refresh search results in place (after sync/watch updates) without changing the status.
    fn rerun_search(&mut self) {
        let query = self.search_query.trim().to_owned();
        if query.is_empty() {
            self.search_active = false;
            self.load_messages();
            return;
        }
        let Some(store) = self.store.as_ref() else {
            return;
        };
        match store.search_messages(&query, 200) {
            Ok(messages) => {
                self.messages = messages;
                let still_valid = self
                    .selected_message
                    .is_some_and(|id| self.messages.iter().any(|message| message.id == id));
                if !still_valid {
                    self.selected_message = self.messages.first().map(|message| message.id);
                }
                self.load_reader();
            }
            Err(error) => self.status = format!("Search failed: {error}"),
        }
    }

    fn load_messages(&mut self) {
        let Some(folder_id) = self.selected_folder else {
            self.messages.clear();
            self.reader = None;
            self.reader_error = None;
            return;
        };
        let Some(store) = &self.store else {
            return;
        };
        match store.list_messages(folder_id, 500) {
            Ok(messages) => {
                self.messages = messages;
                let still_valid = self
                    .selected_message
                    .is_some_and(|id| self.messages.iter().any(|message| message.id == id));
                if !still_valid {
                    self.selected_message = self.messages.first().map(|message| message.id);
                }
                self.load_reader();
            }
            Err(error) => {
                self.status = format!("Could not list messages: {error}");
            }
        }
    }

    fn load_reader(&mut self) {
        let Some(message_id) = self.selected_message else {
            self.reader = None;
            self.reader_html = None;
            self.reader_error = None;
            return;
        };
        let Some(message) = self
            .messages
            .iter()
            .find(|message| message.id == message_id)
            .cloned()
        else {
            self.reader = None;
            self.reader_error = Some("The selected message is not in the list.".to_owned());
            return;
        };
        let Some(store) = &self.store else {
            return;
        };
        match store.load_eml(&message) {
            Ok(raw) => match parse(&raw) {
                Ok(parsed) => {
                    self.reader_html = parsed.body_html.as_deref().map(sanitize_html);
                    self.reader = Some(parsed);
                    self.reader_error = None;
                }
                Err(error) => {
                    self.reader = None;
                    self.reader_html = None;
                    self.reader_error = Some(format!("Could not parse the message: {error}"));
                }
            },
            Err(error) => {
                self.reader = None;
                self.reader_html = None;
                self.reader_error = Some(format!("Could not read the EML file: {error}"));
            }
        }
    }

    fn select_folder(&mut self, folder_id: i64) {
        self.search_active = false;
        self.search_query.clear();
        if let Some(account_id) = self
            .folders
            .iter()
            .find(|row| row.folder.id == folder_id)
            .map(|row| row.folder.account_id)
        {
            self.selected_account = Some(account_id);
        }
        self.selected_folder = Some(folder_id);
        self.selected_message = None;
        self.load_messages();
    }

    fn select_account(&mut self, account_id: i64) {
        self.selected_account = Some(account_id);
        self.search_active = false;
        self.search_query.clear();
        self.selected_folder = self
            .folders
            .iter()
            .find(|row| row.folder.account_id == account_id)
            .map(|row| row.folder.id);
        self.selected_message = None;
        self.load_messages();
    }

    fn current_account(&self) -> Option<&Account> {
        self.selected_account
            .and_then(|id| self.accounts.iter().find(|account| account.id == id))
            .or_else(|| self.accounts.first())
    }

    fn select_message(&mut self, message_id: i64) {
        self.selected_message = Some(message_id);
        self.load_reader();
    }

    /// Move the selection down (`delta == 1`, older) or up (`delta == -1`, newer).
    fn select_relative(&mut self, delta: isize) {
        if self.messages.is_empty() {
            return;
        }
        let current = self
            .selected_message
            .and_then(|id| self.messages.iter().position(|message| message.id == id));
        let next = match current {
            None => 0,
            Some(index) if delta < 0 => index.saturating_sub(1),
            Some(index) => (index + 1).min(self.messages.len() - 1),
        };
        let id = self.messages[next].id;
        self.select_message(id);
    }

    fn save_attachment(&mut self, index: usize) {
        let Some(reader) = self.reader.as_ref() else {
            self.status = "Select a message before saving an attachment.".to_owned();
            return;
        };
        let Some(attachment) = reader.attachments.get(index) else {
            self.status = "That attachment is no longer available.".to_owned();
            return;
        };
        let dir = PathBuf::from(self.attachment_dir.trim());
        if dir.as_os_str().is_empty() {
            self.status = "Enter a folder for saved attachments.".to_owned();
            return;
        }
        match save_attachment_file(&dir, &attachment.name, &attachment.data) {
            Ok(path) => self.status = format!("Saved attachment to {}", path.display()),
            Err(error) => self.status = format!("Could not save the attachment: {error}"),
        }
    }

    fn current_signature(&self) -> String {
        let Some(store) = self.store.as_ref() else {
            return String::new();
        };
        let Some(account) = self.current_account() else {
            return String::new();
        };
        store.get_signature(account.id).unwrap_or_default()
    }

    fn load_rules(&mut self) {
        if let Some(store) = &self.store {
            match store.list_rules() {
                Ok(rules) => self.rules = rules,
                Err(error) => self.status = format!("Could not load rules: {error}"),
            }
        }
    }

    fn open_rules(&mut self) {
        self.load_rules();
        self.rules_open = true;
    }

    fn add_rule_from_form(&mut self) {
        let value = self.new_rule_value.trim().to_owned();
        if value.is_empty() {
            self.status = "Enter text for the rule to match.".to_owned();
            return;
        }
        let account_id = self.current_account().map(|account| account.id);
        let folder = self.new_rule_folder.trim();
        let move_to = (!folder.is_empty()).then_some(folder);
        let Some(store) = self.store.as_ref() else {
            self.status = "The mail store is not open.".to_owned();
            return;
        };
        match store.add_rule(
            account_id,
            self.new_rule_field,
            &value,
            move_to,
            self.new_rule_seen,
            self.new_rule_flagged,
        ) {
            Ok(_) => {
                self.status = "Rule added; it applies to messages fetched from now on.".to_owned();
                self.new_rule_value.clear();
                self.new_rule_folder.clear();
                self.new_rule_seen = false;
                self.new_rule_flagged = false;
                self.load_rules();
            }
            Err(error) => self.status = format!("Could not add the rule: {error}"),
        }
    }

    fn set_rule_enabled(&mut self, id: i64, enabled: bool) {
        let result = self
            .store
            .as_ref()
            .map(|store| store.set_rule_enabled(id, enabled));
        match result {
            Some(Ok(_)) => self.load_rules(),
            Some(Err(error)) => self.status = format!("Could not update the rule: {error}"),
            None => self.status = "The mail store is not open.".to_owned(),
        }
    }

    fn delete_rule(&mut self, id: i64) {
        let result = self.store.as_ref().map(|store| store.delete_rule(id));
        match result {
            Some(Ok(_)) => self.load_rules(),
            Some(Err(error)) => self.status = format!("Could not delete the rule: {error}"),
            None => self.status = "The mail store is not open.".to_owned(),
        }
    }

    fn new_compose(&mut self) {
        self.draft_to.clear();
        self.draft_cc.clear();
        self.draft_subject.clear();
        self.draft_body = with_signature("", &self.current_signature());
        self.draft_attachments.clear();
        self.draft_forwarded_attachments.clear();
        self.compose_open = true;
    }

    /// True when the composer is open with unsent content. The composer holds one draft, so a
    /// second compose action must not overwrite it.
    fn draft_in_progress(&self) -> bool {
        self.compose_open
            && (!self.draft_to.trim().is_empty()
                || !self.draft_cc.trim().is_empty()
                || !self.draft_subject.trim().is_empty()
                || !self.draft_body.trim().is_empty()
                || !self.draft_attachments.trim().is_empty())
    }

    fn request_compose(&mut self) {
        if self.draft_in_progress() {
            self.status = "A draft is already open; close it or send it first.".to_owned();
            return;
        }
        self.new_compose();
    }

    fn open_account_dialog(&mut self) {
        let prefill = self.store.as_ref().and_then(|store| {
            let account = self.current_account()?.clone();
            let imap = store.get_imap_settings(account.id).ok().flatten();
            let smtp = store.get_smtp_settings(account.id).ok().flatten();
            let signature = store.get_signature(account.id).unwrap_or_default();
            let auth_kind = store.get_auth_kind(account.id).unwrap_or_default();
            let oauth = store.get_oauth_settings(account.id).ok().flatten();
            Some((account, imap, smtp, signature, auth_kind, oauth))
        });
        if let Some((account, imap, smtp, signature, auth_kind, oauth)) = prefill {
            self.new_address = account.address;
            self.new_name = account.display_name;
            if let Some(settings) = imap {
                self.new_imap_host = settings.host;
                self.new_imap_port = settings.port.to_string();
                self.new_imap_security =
                    security_from_label(&settings.security).unwrap_or(Security::ImplicitTls);
                self.new_imap_user = settings.username;
            }
            if let Some(settings) = smtp {
                self.new_smtp_host = settings.host;
                self.new_smtp_port = settings.port.to_string();
                self.new_smtp_security =
                    security_from_label(&settings.security).unwrap_or(Security::StartTls);
                self.new_smtp_user = settings.username;
            }
            self.new_signature = signature;
            self.new_auth_kind = auth_kind_from_label(&auth_kind);
            if let Some(oauth) = oauth {
                self.new_oauth_auth_endpoint = oauth.auth_endpoint;
                self.new_oauth_endpoint = oauth.token_endpoint;
                self.new_oauth_revocation_endpoint = oauth.revocation_endpoint;
                self.new_oauth_client_id = oauth.client_id;
                self.new_oauth_scope = oauth.scope;
            }
        }
        self.new_imap_password.clear();
        self.new_oauth_refresh_token.clear();
        self.new_oauth_client_secret.clear();
        self.account_open = true;
    }

    fn begin_reply(&mut self, mode: ReplyMode) {
        if self.draft_in_progress() {
            self.status = "A draft is already open; close it or send it first.".to_owned();
            return;
        }
        let Some(reader) = self.reader.as_ref() else {
            self.status = "Select a message before replying.".to_owned();
            return;
        };
        if let Some(account_id) = self
            .messages
            .iter()
            .find(|message| Some(message.id) == self.selected_message)
            .map(|message| message.account_id)
        {
            self.selected_account = Some(account_id);
        }
        let own_address = self
            .current_account()
            .map(|account| account.address.clone())
            .unwrap_or_default();
        let draft = compose_reply(reader, mode, &own_address);
        self.draft_to = draft.to.join(", ");
        self.draft_cc = draft.cc.join(", ");
        self.draft_subject = draft.subject;
        self.draft_body = with_signature(&draft.body, &self.current_signature());
        self.draft_attachments.clear();
        self.draft_forwarded_attachments = draft.attachments;
        self.compose_open = true;
    }

    fn save_draft(&mut self) {
        let result = (|| -> Result<String, String> {
            let store = self.store.as_ref().ok_or("The mail store is not open.")?;
            let account = self
                .current_account()
                .ok_or("Add an account before saving a draft.")?;
            let drafts = store
                .ensure_folder(account.id, "Drafts", "drafts")
                .map_err(|error| error.to_string())?;

            let mut attachments = read_attachments(&self.draft_attachments)?;
            attachments.extend(self.draft_forwarded_attachments.iter().cloned());
            let outgoing = OutgoingMessage {
                from: sender_header(account),
                to: split_addresses(&self.draft_to),
                cc: split_addresses(&self.draft_cc),
                subject: self.draft_subject.clone(),
                date: None,
                message_id: None,
                body_text: self.draft_body.clone(),
                body_html: None,
                attachments,
            };
            let raw = build_message(&outgoing).map_err(|error| error.to_string())?;
            store
                .import_eml(account.id, drafts, &raw)
                .map_err(|error| error.to_string())?;
            Ok("Draft saved to the Drafts folder.".to_owned())
        })();

        match result {
            Ok(message) => {
                self.status = message;
                self.refresh();
            }
            Err(error) => self.status = error,
        }
    }

    fn send_draft(&mut self) {
        if self.send_receiver.is_some() {
            self.status = "A send is already running.".to_owned();
            return;
        }

        let result = (|| -> Result<SendRequest, String> {
            let store = self.store.as_ref().ok_or("The mail store is not open.")?;
            let account = self
                .current_account()
                .ok_or("Add an account before sending.")?;
            let smtp = store
                .get_smtp_settings(account.id)
                .map_err(|error| error.to_string())?
                .ok_or("SMTP is not configured. Add the SMTP host in File → Add account & sync.")?;
            let security = security_from_label(&smtp.security)
                .ok_or_else(|| format!("Unknown SMTP security mode: {}", smtp.security))?;
            if security == Security::Plaintext && !is_loopback_host(&smtp.host) {
                return Err("Plaintext SMTP is only allowed for localhost.".to_owned());
            }

            let to = split_addresses(&self.draft_to);
            let cc = split_addresses(&self.draft_cc);
            let recipients: Vec<String> = to
                .iter()
                .chain(cc.iter())
                .map(|address| bare_address(address))
                .collect();
            if recipients.is_empty() || recipients.iter().any(String::is_empty) {
                return Err("Enter at least one recipient.".to_owned());
            }

            let auth_kind = store
                .get_auth_kind(account.id)
                .map_err(|error| error.to_string())?;
            let auth = if auth_kind == "oauth2" {
                let oauth = store
                    .get_oauth_settings(account.id)
                    .map_err(|error| error.to_string())?
                    .ok_or(
                        "OAuth2 settings are missing. Configure them in File → Add account & sync.",
                    )?;
                let refresh_token = self
                    .secrets
                    .get_refresh_token(account.id)
                    .map_err(|error| format!("Could not read the saved refresh token: {error}"))?
                    .ok_or("OAuth2 needs a refresh token. Add one in File → Add account & sync.")?;
                let client_secret = self
                    .secrets
                    .get_client_secret(account.id)
                    .map_err(|error| format!("Could not read the saved client secret: {error}"))?;
                AuthRequest::OAuth2 {
                    token_endpoint: oauth.token_endpoint,
                    client_id: oauth.client_id,
                    client_secret,
                    refresh_token,
                    scope: (!oauth.scope.is_empty()).then_some(oauth.scope),
                }
            } else if smtp.username.is_empty() {
                AuthRequest::Password(String::new())
            } else {
                AuthRequest::Password(
                    self.secrets
                        .get(account.id)
                        .map_err(|error| format!("Could not read the saved password: {error}"))?
                        .ok_or(
                            "SMTP needs a password. Tick Remember password when adding the account.",
                        )?,
                )
            };

            let mut attachments = read_attachments(&self.draft_attachments)?;
            attachments.extend(self.draft_forwarded_attachments.iter().cloned());
            let outgoing = OutgoingMessage {
                from: sender_header(account),
                to,
                cc,
                subject: self.draft_subject.clone(),
                date: None,
                message_id: None,
                body_text: self.draft_body.clone(),
                body_html: None,
                attachments,
            };
            let raw = build_message(&outgoing).map_err(|error| error.to_string())?;

            Ok(SendRequest {
                account_id: account.id,
                envelope_from: account.address.clone(),
                recipients,
                raw,
                smtp,
                security,
                auth,
                db_path: self.data_dir.join("mail.db"),
                eml_dir: self.data_dir.join("eml"),
            })
        })();

        let request = match result {
            Ok(request) => request,
            Err(error) => {
                self.status = error;
                return;
            }
        };

        self.status = format!("Sending via {}...", request.smtp.host);
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let SendRequest {
                account_id,
                envelope_from,
                recipients,
                raw,
                smtp,
                security,
                auth,
                db_path,
                eml_dir,
            } = request;
            let result = (|| -> Result<String, String> {
                let store = Store::open(&db_path, &eml_dir).map_err(|error| error.to_string())?;
                let credential = auth::resolve(&auth, account_id)?;
                send_and_save_with(
                    &store,
                    account_id,
                    &smtp,
                    security,
                    &credential,
                    &envelope_from,
                    &recipients,
                    &raw,
                )
                .map_err(|error| error.to_string())?;
                Ok("Message sent; a copy is in Sent.".to_owned())
            })();
            let _ = sender.send(result);
        });
        self.send_receiver = Some(receiver);
    }

    fn poll_send(&mut self, ctx: &egui::Context) {
        let poll = match self.send_receiver.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(200));
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("The send thread ended unexpectedly.".to_owned()))
                }
            },
            None => None,
        };

        if let Some(result) = poll {
            self.send_receiver = None;
            match result {
                Ok(message) => {
                    self.status = message;
                    self.compose_open = false;
                    self.draft_to.clear();
                    self.draft_cc.clear();
                    self.draft_subject.clear();
                    self.draft_body.clear();
                    self.draft_attachments.clear();
                    self.draft_forwarded_attachments.clear();
                    self.refresh();
                }
                Err(error) => self.status = format!("Send failed: {error}"),
            }
        }
    }

    fn poll_flags(&mut self, ctx: &egui::Context) {
        let poll = match self.flag_receiver.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(200));
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("The flag update thread ended unexpectedly.".to_owned()))
                }
            },
            None => None,
        };

        if let Some(result) = poll {
            self.flag_receiver = None;
            match result {
                Ok(message) => {
                    self.flag_pending = None;
                    self.status = message;
                }
                Err(error) => {
                    if let Some((message_id, previous)) = self.flag_pending.take() {
                        if let Some(store) = &self.store {
                            let _ = store.set_flags(message_id, &previous);
                        }
                        if let Some(row) = self.messages.iter_mut().find(|m| m.id == message_id) {
                            row.flags = previous;
                        }
                    }
                    self.status = format!("Server flag update failed; reverted locally: {error}");
                }
            }
        }
    }

    fn start_browser_authorization(&mut self) {
        if self.auth_flow_receiver.is_some() {
            self.status = "Authorization is already in progress.".to_owned();
            return;
        }
        let result = (|| -> Result<BrowserAuthRequest, String> {
            let store = self.store.as_ref().ok_or("The mail store is not open.")?;
            let address = self.new_address.trim().to_owned();
            if address.is_empty() {
                return Err("Enter the email address first.".to_owned());
            }
            let account = match store
                .find_account_by_address(&address)
                .map_err(|error| error.to_string())?
            {
                Some(account) => account,
                None => {
                    let display_name = if self.new_name.trim().is_empty() {
                        address.clone()
                    } else {
                        self.new_name.trim().to_owned()
                    };
                    let id = store
                        .add_account(&address, &display_name)
                        .map_err(|error| error.to_string())?;
                    Account {
                        id,
                        address: address.clone(),
                        display_name,
                    }
                }
            };
            let auth_endpoint = self.new_oauth_auth_endpoint.trim().to_owned();
            let token_endpoint = self.new_oauth_endpoint.trim().to_owned();
            let client_id = self.new_oauth_client_id.trim().to_owned();
            if auth_endpoint.is_empty() || token_endpoint.is_empty() || client_id.is_empty() {
                return Err(
                    "Enter the authorization endpoint, token endpoint, and client id first."
                        .to_owned(),
                );
            }
            let client_secret = if self.new_oauth_client_secret.is_empty() {
                self.secrets
                    .get_client_secret(account.id)
                    .map_err(|error| error.to_string())?
            } else {
                self.secrets
                    .set_client_secret(account.id, &self.new_oauth_client_secret)
                    .map_err(|error| format!("Could not save the client secret: {error}"))?;
                Some(self.new_oauth_client_secret.clone())
            };
            Ok(BrowserAuthRequest {
                account_id: account.id,
                auth_endpoint,
                token_endpoint,
                client_id,
                client_secret,
                scope: self.new_oauth_scope.trim().to_owned(),
            })
        })();

        let request = match result {
            Ok(request) => request,
            Err(error) => {
                self.status = error;
                return;
            }
        };

        self.status = "Waiting for browser authorization...".to_owned();
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = oauth_flow::run(&oauth_flow::AuthorizationRequest {
                authorization_endpoint: &request.auth_endpoint,
                token_endpoint: &request.token_endpoint,
                client_id: &request.client_id,
                client_secret: request.client_secret.as_deref(),
                scope: &request.scope,
                account_id: request.account_id,
            });
            let _ = sender.send(result);
        });
        self.auth_flow_receiver = Some(receiver);
    }

    fn poll_auth_flow(&mut self, ctx: &egui::Context) {
        let poll = match self.auth_flow_receiver.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(200));
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => Some(Err(
                    "The authorization thread ended unexpectedly.".to_owned(),
                )),
            },
            None => None,
        };
        if let Some(result) = poll {
            self.auth_flow_receiver = None;
            match result {
                Ok(message) => {
                    self.status = message;
                    self.new_oauth_refresh_token.clear();
                }
                Err(error) => self.status = format!("Authorization failed: {error}"),
            }
        }
    }

    fn start_revoke_oauth(&mut self) {
        if self.revoke_receiver.is_some() {
            self.status = "A revocation is already running.".to_owned();
            return;
        }
        let prepared = (|| -> Result<RevokePrep, String> {
            let store = self.store.as_ref().ok_or("The mail store is not open.")?;
            let address = self.new_address.trim().to_owned();
            if address.is_empty() {
                return Err("Enter the email address first.".to_owned());
            }
            let account = store
                .find_account_by_address(&address)
                .map_err(|error| error.to_string())?
                .ok_or("Save the account before revoking its tokens.")?;
            let client_id = self.new_oauth_client_id.trim().to_owned();
            let client_secret = if self.new_oauth_client_secret.is_empty() {
                self.secrets
                    .get_client_secret(account.id)
                    .map_err(|error| error.to_string())?
            } else {
                Some(self.new_oauth_client_secret.clone())
            };
            let token = if self.new_oauth_refresh_token.is_empty() {
                self.secrets
                    .get_refresh_token(account.id)
                    .map_err(|error| error.to_string())?
            } else {
                Some(self.new_oauth_refresh_token.clone())
            };
            Ok(RevokePrep {
                account_id: account.id,
                endpoint: self.new_oauth_revocation_endpoint.trim().to_owned(),
                client_id,
                client_secret,
                token,
            })
        })();
        let prepared = match prepared {
            Ok(prepared) => prepared,
            Err(error) => {
                self.status = error;
                return;
            }
        };

        if prepared.endpoint.is_empty() {
            let result = (|| -> Result<String, String> {
                self.secrets
                    .delete_refresh_token(prepared.account_id)
                    .map_err(|error| error.to_string())?;
                self.secrets
                    .delete_client_secret(prepared.account_id)
                    .map_err(|error| error.to_string())?;
                Ok("Saved OAuth2 tokens removed from the OS keychain.".to_owned())
            })();
            match result {
                Ok(message) => {
                    self.status = message;
                    self.new_oauth_refresh_token.clear();
                    self.new_oauth_client_secret.clear();
                }
                Err(error) => self.status = format!("Could not remove the tokens: {error}"),
            }
            return;
        }

        let RevokePrep {
            account_id,
            endpoint,
            client_id,
            client_secret,
            token,
        } = prepared;
        let Some(token) = token else {
            self.status = "No refresh token is saved for this account.".to_owned();
            return;
        };

        self.status = "Revoking the refresh token...".to_owned();
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                revoke_token(&RevokeRequest {
                    revocation_endpoint: &endpoint,
                    client_id: &client_id,
                    client_secret: client_secret.as_deref(),
                    token: &token,
                    token_type_hint: Some("refresh_token"),
                })
                .map_err(|error| error.to_string())?;
                let secrets = KeyringSecretStore::new();
                secrets
                    .delete_refresh_token(account_id)
                    .map_err(|error| format!("revoked, but the token was not removed: {error}"))?;
                secrets.delete_client_secret(account_id).map_err(|error| {
                    format!("revoked, but the client secret was not removed: {error}")
                })?;
                Ok("OAuth2 token revoked and removed from the OS keychain.".to_owned())
            })();
            let _ = sender.send(result);
        });
        self.revoke_receiver = Some(receiver);
    }

    fn poll_revoke(&mut self, ctx: &egui::Context) {
        let poll = match self.revoke_receiver.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(200));
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("The revocation thread ended unexpectedly.".to_owned()))
                }
            },
            None => None,
        };
        if let Some(result) = poll {
            self.revoke_receiver = None;
            match result {
                Ok(message) => {
                    self.new_oauth_refresh_token.clear();
                    self.new_oauth_client_secret.clear();
                    self.status = message;
                }
                Err(error) => self.status = format!("Revocation failed: {error}"),
            }
        }
    }

    fn stored_auth_request(&self, account_id: i64) -> Result<AuthRequest, String> {
        let Some(store) = self.store.as_ref() else {
            return Err("The mail store is not open.".to_owned());
        };
        let kind = store
            .get_auth_kind(account_id)
            .map_err(|error| error.to_string())?;
        if kind == "oauth2" {
            let oauth = store
                .get_oauth_settings(account_id)
                .map_err(|error| error.to_string())?
                .ok_or("OAuth2 settings are missing.")?;
            let refresh_token = self
                .secrets
                .get_refresh_token(account_id)
                .map_err(|error| format!("Could not read the saved refresh token: {error}"))?
                .ok_or("No saved OAuth2 refresh token.")?;
            let client_secret = self.secrets.get_client_secret(account_id).ok().flatten();
            Ok(AuthRequest::OAuth2 {
                token_endpoint: oauth.token_endpoint,
                client_id: oauth.client_id,
                client_secret,
                refresh_token,
                scope: (!oauth.scope.is_empty()).then_some(oauth.scope),
            })
        } else {
            let password = self
                .secrets
                .get(account_id)
                .map_err(|error| format!("Could not read the saved password: {error}"))?
                .ok_or("No saved password; tick Remember password when adding the account.")?;
            Ok(AuthRequest::Password(password))
        }
    }

    fn refresh_server_folders(&mut self) {
        if self.folder_receiver.is_some() {
            self.status = "A folder operation is already running.".to_owned();
            return;
        }
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let account_id = self
            .selected_folder
            .and_then(|id| self.folders.iter().find(|row| row.folder.id == id))
            .map(|row| row.folder.account_id)
            .or(self.selected_account)
            .or_else(|| self.accounts.first().map(|account| account.id));
        let Some(account_id) = account_id else {
            self.status = "Add an account before refreshing folders.".to_owned();
            return;
        };
        let settings = match store.get_imap_settings(account_id) {
            Ok(Some(settings)) => settings,
            _ => {
                self.status = "IMAP settings are missing.".to_owned();
                return;
            }
        };
        let auth = match self.stored_auth_request(account_id) {
            Ok(auth) => auth,
            Err(error) => {
                self.status = error;
                return;
            }
        };

        self.status = "Refreshing folders from the server...".to_owned();
        let db_path = self.data_dir.join("mail.db");
        let eml_dir = self.data_dir.join("eml");
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let store = Store::open(&db_path, &eml_dir).map_err(|error| error.to_string())?;
                let credential = auth::resolve(&auth, account_id)?;
                let count = refresh_folders(&store, account_id, &settings, &credential)
                    .map_err(|error| error.to_string())?;
                Ok(format!("Refreshed {count} folder(s) from the server."))
            })();
            let _ = sender.send(result);
        });
        self.folder_receiver = Some(receiver);
    }

    fn sync_selected_folder(&mut self) {
        if self.folder_receiver.is_some() {
            self.status = "A folder operation is already running.".to_owned();
            return;
        }
        let Some(folder_id) = self.selected_folder else {
            self.status = "Select a folder first.".to_owned();
            return;
        };
        let Some((account_id, folder_name, role)) = self
            .folders
            .iter()
            .find(|row| row.folder.id == folder_id)
            .map(|row| {
                (
                    row.folder.account_id,
                    row.folder.name.clone(),
                    row.folder.role.clone(),
                )
            })
        else {
            self.status = "Select a folder first.".to_owned();
            return;
        };
        let mailbox = if role == "inbox" {
            "INBOX".to_owned()
        } else {
            folder_name
        };
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let settings = match store.get_imap_settings(account_id) {
            Ok(Some(settings)) => settings,
            _ => {
                self.status = "IMAP settings are missing.".to_owned();
                return;
            }
        };
        let auth = match self.stored_auth_request(account_id) {
            Ok(auth) => auth,
            Err(error) => {
                self.status = error;
                return;
            }
        };

        self.status = format!("Syncing {mailbox}...");
        let db_path = self.data_dir.join("mail.db");
        let eml_dir = self.data_dir.join("eml");
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let store = Store::open(&db_path, &eml_dir).map_err(|error| error.to_string())?;
                let credential = auth::resolve(&auth, account_id)?;
                let report = sync_account_with(
                    &store,
                    account_id,
                    folder_id,
                    &settings,
                    &credential,
                    &mailbox,
                    200,
                )
                .map_err(|error| error.to_string())?;
                Ok(format!(
                    "Synced {mailbox}: fetched {}, imported {}, filed {}; last UID {}.",
                    report.fetched, report.imported, report.filed, report.last_uid
                ))
            })();
            let _ = sender.send(result);
        });
        self.folder_receiver = Some(receiver);
    }

    fn sync_all_account_folders(&mut self) {
        if self.folder_receiver.is_some() {
            self.status = "A folder operation is already running.".to_owned();
            return;
        }
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let account_id = self
            .selected_folder
            .and_then(|id| self.folders.iter().find(|row| row.folder.id == id))
            .map(|row| row.folder.account_id)
            .or(self.selected_account)
            .or_else(|| self.accounts.first().map(|account| account.id));
        let Some(account_id) = account_id else {
            self.status = "Add an account first.".to_owned();
            return;
        };
        let settings = match store.get_imap_settings(account_id) {
            Ok(Some(settings)) => settings,
            _ => {
                self.status = "IMAP settings are missing.".to_owned();
                return;
            }
        };
        let auth = match self.stored_auth_request(account_id) {
            Ok(auth) => auth,
            Err(error) => {
                self.status = error;
                return;
            }
        };

        self.status = "Syncing all folders (50 messages each)...".to_owned();
        let db_path = self.data_dir.join("mail.db");
        let eml_dir = self.data_dir.join("eml");
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let store = Store::open(&db_path, &eml_dir).map_err(|error| error.to_string())?;
                let credential = auth::resolve(&auth, account_id)?;
                let summary = sync_all_folders(&store, account_id, &settings, &credential, 50)
                    .map_err(|error| error.to_string())?;
                Ok(format!(
                    "Synced {} folder(s), {} failed; fetched {}, imported {}, filed {}.",
                    summary.folders,
                    summary.failed_folders,
                    summary.fetched,
                    summary.imported,
                    summary.filed
                ))
            })();
            let _ = sender.send(result);
        });
        self.folder_receiver = Some(receiver);
    }

    fn poll_folder(&mut self, ctx: &egui::Context) {
        let poll = match self.folder_receiver.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(200));
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("The folder operation ended unexpectedly.".to_owned()))
                }
            },
            None => None,
        };
        if let Some(result) = poll {
            self.folder_receiver = None;
            match result {
                Ok(message) => {
                    self.status = message;
                    self.refresh();
                }
                Err(error) => self.status = format!("Folder operation failed: {error}"),
            }
        }
    }

    fn delete_message(&mut self, id: i64) {
        if self.delete_receiver.is_some() {
            self.status = "A delete is already running.".to_owned();
            return;
        }
        let Some(message) = self
            .messages
            .iter()
            .find(|message| message.id == id)
            .cloned()
        else {
            self.status = "That message is no longer in the list.".to_owned();
            return;
        };

        let (settings, auth, mailbox) = {
            let Some(store) = self.store.as_ref() else {
                return;
            };
            let settings = store.get_imap_settings(message.account_id).ok().flatten();
            let auth = self.stored_auth_request(message.account_id).ok();
            let mailbox = self
                .folders
                .iter()
                .find(|row| row.folder.id == message.folder_id)
                .map(|row| row.folder.name.clone())
                .unwrap_or_else(|| "INBOX".to_owned());
            match store.soft_delete_message(id) {
                Ok(true) => {}
                Ok(false) => {
                    self.status = "The message was already deleted.".to_owned();
                    return;
                }
                Err(error) => {
                    self.status = format!("Could not delete the message: {error}");
                    return;
                }
            }
            (settings, auth, mailbox)
        };

        self.refresh();
        self.last_deleted = Some(DeletedMessage {
            message_id: id,
            account_id: message.account_id,
            uid: message.uid.and_then(|uid| u32::try_from(uid).ok()),
            mailbox: mailbox.clone(),
            settings: settings.clone(),
            auth: auth.clone(),
        });

        let Some(uid) = message.uid.and_then(|uid| u32::try_from(uid).ok()) else {
            self.status =
                "Deleted locally; the message has no server UID. Undo is available.".to_owned();
            return;
        };
        let (Some(settings), Some(auth)) = (settings, auth) else {
            self.status =
                "Deleted locally; the server was not updated (no saved credential).".to_owned();
            return;
        };

        let account_id = message.account_id;
        let add = vec!["\\Deleted".to_owned()];
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let credential = auth::resolve(&auth, account_id)?;
                update_flags_with(&settings, &credential, &mailbox, uid, &add, &[])
                    .map_err(|error| error.to_string())?;
                Ok(
                    "Message deleted and marked \\Deleted on the server. Undo is available."
                        .to_owned(),
                )
            })();
            let _ = sender.send(result);
        });
        self.delete_receiver = Some(receiver);
        self.status = "Deleted locally; marking the server copy deleted...".to_owned();
    }

    fn undo_delete(&mut self) {
        let Some(deleted) = self.last_deleted.take() else {
            return;
        };
        let Some(store) = self.store.as_ref() else {
            return;
        };
        match store.restore_message(deleted.message_id) {
            Ok(true) => self.status = "Delete undone.".to_owned(),
            Ok(false) => self.status = "The message is no longer deleted.".to_owned(),
            Err(error) => {
                self.status = format!("Could not undo the delete: {error}");
                return;
            }
        }
        self.refresh();

        let (Some(uid), Some(settings), Some(auth)) = (deleted.uid, deleted.settings, deleted.auth)
        else {
            return;
        };
        if self.delete_receiver.is_some() {
            self.status =
                "Delete undone locally; the server operation is still running.".to_owned();
            return;
        }

        let account_id = deleted.account_id;
        let mailbox = deleted.mailbox;
        let remove = vec!["\\Deleted".to_owned()];
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let credential = auth::resolve(&auth, account_id)?;
                update_flags_with(&settings, &credential, &mailbox, uid, &[], &remove)
                    .map_err(|error| error.to_string())?;
                Ok("Delete undone locally and on the server.".to_owned())
            })();
            let _ = sender.send(result);
        });
        self.delete_receiver = Some(receiver);
        self.status = "Undoing the delete on the server...".to_owned();
    }

    fn poll_delete(&mut self, ctx: &egui::Context) {
        let poll = match self.delete_receiver.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(200));
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("The delete thread ended unexpectedly.".to_owned()))
                }
            },
            None => None,
        };
        if let Some(result) = poll {
            self.delete_receiver = None;
            self.status = match result {
                Ok(message) => message,
                Err(error) => format!("Deleted locally, but the server update failed: {error}"),
            };
        }
    }

    fn empty_deleted_messages(&mut self) {
        let Some(account_id) = self.current_account().map(|account| account.id) else {
            self.status = "Add an account before emptying deleted messages.".to_owned();
            return;
        };
        let Some(store) = self.store.as_ref() else {
            return;
        };
        match store.purge_deleted_messages(Some(account_id)) {
            Ok(count) => {
                self.last_deleted = None;
                self.status =
                    format!("Permanently removed {count} deleted message(s) for this account.");
                self.refresh();
            }
            Err(error) => {
                self.status = format!("Could not empty deleted messages: {error}");
            }
        }
    }

    fn remove_account(&mut self, account_id: i64) {
        if self.sync_receiver.is_some()
            || self.watch_stop.is_some()
            || self.send_receiver.is_some()
            || self.delete_receiver.is_some()
            || self.move_receiver.is_some()
            || self.flag_receiver.is_some()
        {
            self.status =
                "Stop the running sync, watch, send, flag, delete, or move first.".to_owned();
            return;
        }
        let Some(account) = self
            .accounts
            .iter()
            .find(|account| account.id == account_id)
            .cloned()
        else {
            self.status = "That account is no longer in the list.".to_owned();
            return;
        };
        let address = account.address.clone();
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let removal = match store.remove_account(account_id) {
            Ok(removal) => removal,
            Err(error) => {
                self.status = format!("Could not remove {address}: {error}");
                return;
            }
        };

        let mut keychain_failures = 0;
        for result in [
            self.secrets.delete(account_id),
            self.secrets.delete_refresh_token(account_id),
            self.secrets.delete_client_secret(account_id),
        ] {
            if result.is_err() {
                keychain_failures += 1;
            }
        }
        if self.selected_account == Some(account_id) {
            self.selected_account = None;
        }
        self.selected_folder = None;
        self.selected_message = None;
        self.reader = None;
        self.reader_html = None;
        self.reader_error = None;
        self.last_deleted = None;
        self.refresh();
        self.status = format!(
            "Removed {address}: {} message(s), {} file(s) deleted.",
            removal.messages, removal.files_removed
        );
        if removal.files_failed > 0 {
            self.status.push_str(&format!(
                " {} file(s) could not be deleted.",
                removal.files_failed
            ));
        }
        if keychain_failures > 0 {
            self.status.push_str(&format!(
                " {keychain_failures} keychain entr(y/ies) could not be removed."
            ));
        }
    }

    fn move_message_to(&mut self, message_id: i64, target_folder_id: i64) {
        if self.move_receiver.is_some() {
            self.status = "A move is already running.".to_owned();
            return;
        }
        let Some(message) = self
            .messages
            .iter()
            .find(|message| message.id == message_id)
            .cloned()
        else {
            self.status = "That message is no longer in the list.".to_owned();
            return;
        };
        if message.folder_id == target_folder_id {
            self.status = "The message is already in that folder.".to_owned();
            return;
        }
        let Some((target_name, target_role)) = self
            .folders
            .iter()
            .find(|row| row.folder.id == target_folder_id)
            .map(|row| (row.folder.name.clone(), row.folder.role.clone()))
        else {
            self.status = "Choose a destination folder.".to_owned();
            return;
        };
        let destination = if target_role == "inbox" {
            "INBOX".to_owned()
        } else {
            target_name
        };
        let source = self
            .folders
            .iter()
            .find(|row| row.folder.id == message.folder_id)
            .map(|row| {
                if row.folder.role == "inbox" {
                    "INBOX".to_owned()
                } else {
                    row.folder.name.clone()
                }
            })
            .unwrap_or_else(|| "INBOX".to_owned());
        let Some(uid) = message.uid.and_then(|uid| u32::try_from(uid).ok()) else {
            self.status = "This message has no server UID, so it cannot be moved.".to_owned();
            return;
        };
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let settings = match store.get_imap_settings(message.account_id) {
            Ok(Some(settings)) => settings,
            _ => {
                self.status = "IMAP settings are missing.".to_owned();
                return;
            }
        };
        let auth = match self.stored_auth_request(message.account_id) {
            Ok(auth) => auth,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let account_id = message.account_id;
        let db_path = self.data_dir.join("mail.db");
        let eml_dir = self.data_dir.join("eml");

        self.status = format!("Moving to {destination}...");
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let credential = auth::resolve(&auth, account_id)?;
                move_message(&settings, &credential, &source, uid, &destination)
                    .map_err(|error| error.to_string())?;
                let store = Store::open(&db_path, &eml_dir).map_err(|error| error.to_string())?;
                store
                    .delete_message(message_id)
                    .map_err(|error| error.to_string())?;
                Ok(format!(
                    "Moved to {destination}; the target folder will fetch it on its next sync."
                ))
            })();
            let _ = sender.send(result);
        });
        self.move_receiver = Some(receiver);
        self.pending_move = None;
        self.move_target = None;
    }

    fn poll_move(&mut self, ctx: &egui::Context) {
        let poll = match self.move_receiver.as_ref() {
            Some(receiver) => match receiver.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(200));
                    None
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err("The move thread ended unexpectedly.".to_owned()))
                }
            },
            None => None,
        };
        if let Some(result) = poll {
            self.move_receiver = None;
            match result {
                Ok(message) => {
                    self.status = message;
                    self.refresh();
                }
                Err(error) => self.status = format!("Move failed: {error}"),
            }
        }
    }

    /// Toggle `flag` locally, then push the change with `UID STORE` in the background.
    /// Local-only changes are kept when there is no UID, IMAP settings, or saved password.
    fn toggle_flag(&mut self, flag: &str, add: bool) {
        if self.flag_receiver.is_some() {
            self.status = "A flag update is already running.".to_owned();
            return;
        }
        let Some(message_id) = self.selected_message else {
            self.status = "Select a message before changing its flags.".to_owned();
            return;
        };
        let Some(message) = self
            .messages
            .iter()
            .find(|message| message.id == message_id)
            .cloned()
        else {
            self.status = "That message is no longer in the list.".to_owned();
            return;
        };

        let mut flags = message.flags.clone();
        if add {
            if !has_flag(&flags, flag) {
                flags.push(flag.to_owned());
            }
        } else {
            flags.retain(|existing| !existing.eq_ignore_ascii_case(flag));
        }

        let Some(store) = self.store.as_ref() else {
            return;
        };
        if let Err(error) = store.set_flags(message_id, &flags) {
            self.status = format!("Could not update flags: {error}");
            return;
        }
        if let Some(row) = self.messages.iter_mut().find(|row| row.id == message_id) {
            row.flags = flags;
        }

        let Some(uid) = message.uid.and_then(|uid| u32::try_from(uid).ok()) else {
            self.status = "Updated locally; this message has no usable server UID.".to_owned();
            return;
        };
        let settings = match store.get_imap_settings(message.account_id) {
            Ok(Some(settings)) => settings,
            _ => {
                self.status = "Updated locally; IMAP settings are missing.".to_owned();
                return;
            }
        };
        let auth = match store.get_auth_kind(message.account_id) {
            Ok(kind) if kind == "oauth2" => match store.get_oauth_settings(message.account_id) {
                Ok(Some(oauth)) => match self.secrets.get_refresh_token(message.account_id) {
                    Ok(Some(refresh_token)) => AuthRequest::OAuth2 {
                        token_endpoint: oauth.token_endpoint,
                        client_id: oauth.client_id,
                        client_secret: self
                            .secrets
                            .get_client_secret(message.account_id)
                            .ok()
                            .flatten(),
                        refresh_token,
                        scope: (!oauth.scope.is_empty()).then_some(oauth.scope),
                    },
                    _ => {
                        self.status = "Updated locally; no saved OAuth2 refresh token.".to_owned();
                        return;
                    }
                },
                _ => {
                    self.status = "Updated locally; OAuth2 settings are missing.".to_owned();
                    return;
                }
            },
            Ok(_) => match self.secrets.get(message.account_id) {
                Ok(Some(password)) => AuthRequest::Password(password),
                _ => {
                    self.status =
                        "Updated locally; no saved password, so the server was not updated."
                            .to_owned();
                    return;
                }
            },
            Err(error) => {
                self.status = format!("Updated locally; could not read the auth kind: {error}");
                return;
            }
        };
        let account_id = message.account_id;
        let mailbox = self
            .folders
            .iter()
            .find(|row| row.folder.id == message.folder_id)
            .map(|row| row.folder.name.clone())
            .unwrap_or_else(|| "INBOX".to_owned());
        let add_flags = if add {
            vec![flag.to_owned()]
        } else {
            Vec::new()
        };
        let remove_flags = if add {
            Vec::new()
        } else {
            vec![flag.to_owned()]
        };

        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let credential = auth::resolve(&auth, account_id)?;
                update_flags_with(
                    &settings,
                    &credential,
                    &mailbox,
                    uid,
                    &add_flags,
                    &remove_flags,
                )
                .map_err(|error| error.to_string())?;
                Ok("Flags updated on the server.".to_owned())
            })();
            let _ = sender.send(result);
        });
        self.flag_receiver = Some(receiver);
        self.flag_pending = Some((message_id, message.flags));
        self.status = "Updating flags on the server...".to_owned();
    }

    fn import_folder(&mut self) {
        let result = (|| -> Result<String, String> {
            let store = self.store.as_ref().ok_or("The mail store is not open.")?;
            let folder_id = self
                .selected_folder
                .ok_or("Select a folder before importing.")?;
            let account_id = self
                .folders
                .iter()
                .find(|row| row.folder.id == folder_id)
                .map(|row| row.folder.account_id)
                .ok_or("Select a folder before importing.")?;
            let path = PathBuf::from(self.import_path.trim());
            if path.as_os_str().is_empty() {
                return Err("Enter a folder path.".to_owned());
            }
            let report = store
                .import_folder(account_id, folder_id, &path)
                .map_err(|error| error.to_string())?;
            let mut message = format!("Imported {} message(s)", report.imported);
            if report.skipped > 0 {
                message.push_str(&format!(", skipped {}", report.skipped));
            }
            if !report.failed.is_empty() {
                message.push_str(&format!(", {} failed", report.failed.len()));
            }
            Ok(message)
        })();

        match result {
            Ok(message) => {
                self.status = message;
                self.refresh();
            }
            Err(error) => self.status = error,
        }
    }

    fn poll_sync(&mut self, ctx: &egui::Context) {
        let mut updates = Vec::new();
        let mut disconnected = false;
        if let Some(receiver) = self.sync_receiver.as_ref() {
            loop {
                match receiver.try_recv() {
                    Ok(update) => updates.push(update),
                    Err(mpsc::TryRecvError::Empty) => {
                        ctx.request_repaint_after(Duration::from_millis(200));
                        break;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }

        for update in updates {
            match update {
                SyncUpdate::Progress {
                    events,
                    timeouts,
                    imported,
                    flags_synced,
                    expunged,
                    filed,
                } => {
                    self.status = format!(
                        "Watching INBOX: {events} event(s), {timeouts} timeout(s), imported {imported}, flags {flags_synced}, removed {expunged}, filed {filed}..."
                    );
                    self.refresh();
                }
                SyncUpdate::Finished(result) => self.finish_sync(result),
            }
        }

        if disconnected && self.sync_receiver.is_some() {
            self.sync_receiver = None;
            self.watch_stop = None;
            self.status = "The sync thread ended unexpectedly.".to_owned();
        }
    }

    fn finish_sync(&mut self, result: Result<SyncOutcome, String>) {
        self.sync_receiver = None;
        self.watch_stop = None;
        match result {
            Ok(SyncOutcome::Sync(report)) => {
                let resynced = if report.resynced {
                    " (UIDVALIDITY changed; resynced)"
                } else {
                    ""
                };
                self.status = format!(
                    "Synced: fetched {}, imported {}, filed {}, flags {}, failed {}; last UID {}{}",
                    report.fetched,
                    report.imported,
                    report.filed,
                    report.flags_synced,
                    report.failed.len(),
                    report.last_uid,
                    resynced
                );
                self.refresh();
            }
            Ok(SyncOutcome::Watch(watch)) => {
                let imported = watch.initial.imported
                    + watch
                        .updates
                        .iter()
                        .map(|update| update.imported)
                        .sum::<usize>();
                let flags = watch.initial.flags_synced
                    + watch
                        .updates
                        .iter()
                        .map(|update| update.flags_synced)
                        .sum::<usize>();
                let expunged = watch.initial.expunged
                    + watch
                        .updates
                        .iter()
                        .map(|update| update.expunged)
                        .sum::<usize>();
                let filed = watch.initial.filed
                    + watch
                        .updates
                        .iter()
                        .map(|update| update.filed)
                        .sum::<usize>();
                self.status = format!(
                    "Watch ended: {} event(s), {} timeout(s); imported {}, flags {}, removed {}, filed {}",
                    watch.events, watch.timeouts, imported, flags, expunged, filed
                );
                self.refresh();
            }
            Err(error) => self.status = format!("Sync failed: {error}"),
        }
    }

    fn start_add_and_sync(&mut self, mode: SyncMode) {
        if self.sync_receiver.is_some() {
            self.status = "A sync is already running.".to_owned();
            return;
        }

        let result = (|| -> Result<SyncRequest, String> {
            let store = self.store.as_ref().ok_or("The mail store is not open.")?;
            let address = self.new_address.trim().to_owned();
            if address.is_empty() {
                return Err("Enter an email address.".to_owned());
            }
            let host = self.new_imap_host.trim().to_owned();
            if host.is_empty() {
                return Err("Enter an IMAP host.".to_owned());
            }
            let port: u16 = self
                .new_imap_port
                .trim()
                .parse()
                .map_err(|_| "Enter a valid IMAP port.".to_owned())?;
            let security = self.new_imap_security;
            if security == Security::Plaintext && !is_loopback_host(&host) {
                return Err("Plaintext is only allowed for localhost. Choose TLS.".to_owned());
            }
            let username = if self.new_imap_user.trim().is_empty() {
                address.clone()
            } else {
                self.new_imap_user.trim().to_owned()
            };

            let account = match store
                .find_account_by_address(&address)
                .map_err(|error| error.to_string())?
            {
                Some(account) => account,
                None => {
                    let display_name = if self.new_name.trim().is_empty() {
                        address.clone()
                    } else {
                        self.new_name.trim().to_owned()
                    };
                    let id = store
                        .add_account(&address, &display_name)
                        .map_err(|error| error.to_string())?;
                    Account {
                        id,
                        address: address.clone(),
                        display_name,
                    }
                }
            };

            let inbox = store
                .ensure_folder(account.id, "Inbox", "inbox")
                .map_err(|error| error.to_string())?;
            store
                .set_imap_settings(account.id, &host, port, security_label(security), &username)
                .map_err(|error| error.to_string())?;

            let smtp_host = self.new_smtp_host.trim().to_owned();
            let smtp_port: u16 = if smtp_host.is_empty() {
                0
            } else {
                self.new_smtp_port
                    .trim()
                    .parse()
                    .map_err(|_| "Enter a valid SMTP port.".to_owned())?
            };
            let smtp_security = self.new_smtp_security;
            if !smtp_host.is_empty()
                && smtp_security == Security::Plaintext
                && !is_loopback_host(&smtp_host)
            {
                return Err("Plaintext SMTP is only allowed for localhost. Choose TLS.".to_owned());
            }
            let smtp_username = self.new_smtp_user.trim().to_owned();
            store
                .set_smtp_settings(
                    account.id,
                    &smtp_host,
                    smtp_port,
                    security_label(smtp_security),
                    &smtp_username,
                )
                .map_err(|error| error.to_string())?;
            store
                .set_signature(account.id, &self.new_signature)
                .map_err(|error| error.to_string())?;

            let auth_kind = self.new_auth_kind;
            store
                .set_auth_kind(account.id, auth_kind_label(auth_kind))
                .map_err(|error| error.to_string())?;
            let oauth_auth_endpoint = self.new_oauth_auth_endpoint.trim().to_owned();
            let oauth_endpoint = self.new_oauth_endpoint.trim().to_owned();
            let oauth_revocation_endpoint = self.new_oauth_revocation_endpoint.trim().to_owned();
            let oauth_client_id = self.new_oauth_client_id.trim().to_owned();
            let oauth_scope = self.new_oauth_scope.trim().to_owned();
            store
                .set_oauth_settings(
                    account.id,
                    &oauth_auth_endpoint,
                    &oauth_endpoint,
                    &oauth_revocation_endpoint,
                    &oauth_client_id,
                    &oauth_scope,
                )
                .map_err(|error| error.to_string())?;

            let auth = match auth_kind {
                AuthKind::Password => {
                    let password = if self.new_imap_password.is_empty() {
                        match self.secrets.get(account.id) {
                            Ok(Some(password)) => password,
                            Ok(None) => {
                                return Err(
                                    "Enter the IMAP password, or tick Remember password and sync once."
                                        .to_owned(),
                                );
                            }
                            Err(error) => {
                                return Err(format!("Could not read the saved password: {error}"));
                            }
                        }
                    } else {
                        self.new_imap_password.clone()
                    };
                    if self.remember_password && !self.new_imap_password.is_empty() {
                        self.secrets.set(account.id, &password).map_err(|error| {
                            format!(
                                "Could not save the password: {error}. Untick Remember password to sync without saving."
                            )
                        })?;
                    }
                    AuthRequest::Password(password)
                }
                AuthKind::OAuth2 => {
                    if oauth_endpoint.is_empty() || oauth_client_id.is_empty() {
                        return Err("Enter the OAuth2 token endpoint and client id.".to_owned());
                    }
                    if !self.new_oauth_refresh_token.is_empty() {
                        self.secrets
                            .set_refresh_token(account.id, &self.new_oauth_refresh_token)
                            .map_err(|error| {
                                format!("Could not save the refresh token: {error}")
                            })?;
                    }
                    if !self.new_oauth_client_secret.is_empty() {
                        self.secrets
                            .set_client_secret(account.id, &self.new_oauth_client_secret)
                            .map_err(|error| {
                                format!("Could not save the client secret: {error}")
                            })?;
                    }
                    let refresh_token = if self.new_oauth_refresh_token.is_empty() {
                        self.secrets
                            .get_refresh_token(account.id)
                            .map_err(|error| {
                                format!("Could not read the saved refresh token: {error}")
                            })?
                            .ok_or("Enter an OAuth2 refresh token.")?
                    } else {
                        self.new_oauth_refresh_token.clone()
                    };
                    let client_secret =
                        self.secrets
                            .get_client_secret(account.id)
                            .map_err(|error| {
                                format!("Could not read the saved client secret: {error}")
                            })?;
                    AuthRequest::OAuth2 {
                        token_endpoint: oauth_endpoint,
                        client_id: oauth_client_id,
                        client_secret,
                        refresh_token,
                        scope: (!oauth_scope.is_empty()).then_some(oauth_scope),
                    }
                }
            };

            Ok(SyncRequest {
                account_id: account.id,
                folder_id: inbox,
                host,
                auth,
            })
        })();

        match result {
            Ok(request) => {
                self.status = match mode {
                    SyncMode::Once => format!("Syncing INBOX from {}...", request.host),
                    SyncMode::Watch => format!(
                        "Watching INBOX from {} until stopped (Stop watching ends it)...",
                        request.host
                    ),
                };
                self.selected_account = Some(request.account_id);
                let db_path = self.data_dir.join("mail.db");
                let eml_dir = self.data_dir.join("eml");
                let (sender, receiver) = mpsc::channel();
                let stop = Arc::new(AtomicBool::new(false));
                let stop_worker = Arc::clone(&stop);
                let watching = matches!(mode, SyncMode::Watch);
                thread::spawn(move || {
                    let SyncRequest {
                        account_id,
                        folder_id,
                        auth,
                        ..
                    } = request;
                    let outcome = (|| -> Result<SyncOutcome, String> {
                        let store =
                            Store::open(&db_path, &eml_dir).map_err(|error| error.to_string())?;
                        let settings = store
                            .get_imap_settings(account_id)
                            .map_err(|error| error.to_string())?
                            .ok_or_else(|| "The IMAP settings are missing.".to_owned())?;
                        let credential = auth::resolve(&auth, account_id)?;
                        match mode {
                            SyncMode::Once => sync_account_with(
                                &store,
                                account_id,
                                folder_id,
                                &settings,
                                &credential,
                                "INBOX",
                                200,
                            )
                            .map(SyncOutcome::Sync)
                            .map_err(|error| error.to_string()),
                            SyncMode::Watch => {
                                let progress = sender.clone();
                                let mut on_update = |report: &WatchReport| {
                                    let imported = report.initial.imported
                                        + report
                                            .updates
                                            .iter()
                                            .map(|update| update.imported)
                                            .sum::<usize>();
                                    let flags_synced = report.initial.flags_synced
                                        + report
                                            .updates
                                            .iter()
                                            .map(|update| update.flags_synced)
                                            .sum::<usize>();
                                    let expunged = report.initial.expunged
                                        + report
                                            .updates
                                            .iter()
                                            .map(|update| update.expunged)
                                            .sum::<usize>();
                                    let filed = report.initial.filed
                                        + report
                                            .updates
                                            .iter()
                                            .map(|update| update.filed)
                                            .sum::<usize>();
                                    let _ = progress.send(SyncUpdate::Progress {
                                        events: report.events,
                                        timeouts: report.timeouts,
                                        imported,
                                        flags_synced,
                                        expunged,
                                        filed,
                                    });
                                };
                                watch_account_until_with(
                                    &store,
                                    account_id,
                                    folder_id,
                                    &settings,
                                    &credential,
                                    "INBOX",
                                    200,
                                    None,
                                    &|| stop_worker.load(Ordering::Relaxed),
                                    &mut on_update,
                                )
                                .map(SyncOutcome::Watch)
                                .map_err(|error| error.to_string())
                            }
                        }
                    })();
                    let _ = sender.send(SyncUpdate::Finished(outcome));
                });

                self.sync_receiver = Some(receiver);
                self.watch_stop = if watching { Some(stop) } else { None };
                self.account_open = false;
                self.new_imap_password.clear();
                self.new_oauth_refresh_token.clear();
                self.new_oauth_client_secret.clear();
            }
            Err(error) => self.status = error,
        }
    }
}

impl eframe::App for CorvidApp {
    fn persist_egui_memory(&self) -> bool {
        // The screenshot harness must not restore a window (for example the composer) from a
        // previous run.
        std::env::var_os("CORVID_NO_PERSIST").is_none()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if let Some(error) = &self.store_error {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.heading("Could not open the mail store");
                ui.label(error);
            });
            return;
        }

        self.poll_sync(ui.ctx());
        self.poll_send(ui.ctx());
        self.poll_flags(ui.ctx());
        self.poll_auth_flow(ui.ctx());
        self.poll_revoke(ui.ctx());
        self.poll_folder(ui.ctx());
        self.poll_delete(ui.ctx());
        self.poll_move(ui.ctx());

        let p = palette(ui.ctx());
        let mut refresh_requested = false;
        let mut select_folder = None;
        let mut select_account_request = None;
        let mut select_message = None;
        let mut save_draft = false;
        let mut send_mail = false;
        let mut import_folder = false;
        let mut reply_action = None;
        let mut search_requested = false;
        let mut save_attachment_index = None;
        let mut flag_action = None;
        let mut row_flag_requested: Option<(i64, bool)> = None;
        let mut folder_refresh_requested = false;
        let mut folder_sync_requested = false;
        let mut sync_all_requested = false;
        let mut delete_requested = None;
        let mut undo_requested = false;
        let mut move_requested = None;
        let mut focus_search = false;

        // A small shortcut subset, active only when no text field owns the keyboard.
        if !ui.ctx().egui_wants_keyboard_input() {
            let pressed = |key| ui.input(|input| input.key_pressed(key));
            if pressed(egui::Key::Slash) {
                focus_search = true;
            }
            if pressed(egui::Key::C) {
                self.request_compose();
            }
            if pressed(egui::Key::J) {
                self.select_relative(1);
            }
            if pressed(egui::Key::K) {
                self.select_relative(-1);
            }
            if pressed(egui::Key::R) {
                self.begin_reply(ReplyMode::Reply);
            }
            if pressed(egui::Key::F) {
                self.begin_reply(ReplyMode::Forward);
            }
            if pressed(egui::Key::Questionmark) {
                self.shortcuts_open = true;
            }
            if (pressed(egui::Key::O) || pressed(egui::Key::Enter))
                && self.selected_message.is_none()
                && let Some(first) = self.messages.first()
            {
                let id = first.id;
                self.select_message(id);
            }
        }

        let active_account = self
            .current_account()
            .map(account_label)
            .unwrap_or_else(|| "No account".to_owned());
        let search_id = egui::Id::unique("mail-search");

        egui::Panel::top("toolbar")
            .frame(
                egui::Frame::new()
                    .fill(p.sidebar)
                    .inner_margin(egui::Margin::symmetric(14, 8))
                    .stroke(egui::Stroke::new(1.0, p.border)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (logo_rect, _) =
                        ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::hover());
                    ui.painter()
                        .circle_filled(logo_rect.center(), 11.0, p.accent);
                    let _ = ui.painter().text(
                        logo_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "C",
                        egui::FontId::proportional(13.0),
                        p.on_accent,
                    );
                    ui.label(egui::RichText::new("Corvid").strong().size(18.0));
                    ui.menu_button("File", |ui| {
                        if ui.button("Compose").clicked() {
                            self.request_compose();
                            ui.close();
                        }
                        if ui.button("Add account & sync...").clicked() {
                            self.open_account_dialog();
                            ui.close();
                        }
                        if ui.button("Rules...").clicked() {
                            self.open_rules();
                            ui.close();
                        }
                        let has_account = self.current_account().is_some();
                        if ui
                            .add_enabled(
                                has_account,
                                egui::Button::new("Remove current account..."),
                            )
                            .clicked()
                        {
                            self.pending_account_remove =
                                self.current_account().map(|account| account.id);
                            ui.close();
                        }
                        if ui.button("Import EML folder...").clicked() {
                            self.import_open = true;
                            ui.close();
                        }
                        if ui.button("Empty deleted messages...").clicked() {
                            self.purge_confirm = true;
                            ui.close();
                        }
                        ui.separator();
                        if ui.button("Quit").clicked() {
                            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                    ui.menu_button("View", |ui| {
                        if ui.button("Refresh").clicked() {
                            refresh_requested = true;
                            ui.close();
                        }
                        ui.menu_button("Theme", |ui| {
                            if ui.button("Follow system").clicked() {
                                ui.ctx().set_theme(egui::ThemePreference::System);
                                ui.close();
                            }
                            if ui.button("Light").clicked() {
                                ui.ctx().set_theme(egui::ThemePreference::Light);
                                ui.close();
                            }
                            if ui.button("Dark").clicked() {
                                ui.ctx().set_theme(egui::ThemePreference::Dark);
                                ui.close();
                            }
                        });
                    });
                    ui.menu_button("Help", |ui| {
                        if ui.button("Keyboard shortcuts...").clicked() {
                            self.shortcuts_open = true;
                            ui.close();
                        }
                        ui.separator();
                        ui.label("Corvid pre-alpha");
                    });
                    ui.add_space(6.0);
                    let pill_fill = if p.dark { p.bg } else { p.surface };
                    egui::Frame::new()
                        .fill(pill_fill)
                        .stroke(egui::Stroke::new(1.0, p.border))
                        .corner_radius(egui::CornerRadius::same(18))
                        .inner_margin(egui::Margin::symmetric(12, 3))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(egui::RichText::new("⌕").size(17.0).color(p.muted));
                                let response = ui.add(
                                    egui::TextEdit::singleline(&mut self.search_query)
                                        .id(search_id)
                                        .frame(egui::Frame::NONE)
                                        .hint_text("Search messages")
                                        .desired_width(290.0),
                                );
                                if focus_search {
                                    response.request_focus();
                                }
                                let enter = response.lost_focus()
                                    && ui.input(|input| input.key_pressed(egui::Key::Enter));
                                if enter {
                                    search_requested = true;
                                }
                            });
                        });
                    if ui.button("Search").clicked() {
                        search_requested = true;
                    }
                    if self.search_active && ui.button("Clear").clicked() {
                        self.search_query.clear();
                        search_requested = true;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::Frame::new()
                            .fill(p.surface)
                            .stroke(egui::Stroke::new(1.0, p.border))
                            .corner_radius(egui::CornerRadius::same(14))
                            .inner_margin(egui::Margin::symmetric(10, 4))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(&active_account).small().color(p.muted),
                                );
                            });
                    });
                });
            });

        egui::Panel::bottom("status")
            .frame(
                egui::Frame::new()
                    .fill(p.sidebar)
                    .inner_margin(egui::Margin::symmetric(14, 5))
                    .stroke(egui::Stroke::new(1.0, p.border)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!("Data: {}", self.data_dir.display()))
                            .small()
                            .color(p.muted),
                    );
                    ui.separator();
                    ui.label(egui::RichText::new(&self.status).small());
                    if self.last_deleted.is_some() && ui.small_button("Undo delete").clicked() {
                        undo_requested = true;
                    }
                });
            });

        egui::Panel::left("folders")
            .resizable(true)
            .default_size(235.0)
            .frame(
                egui::Frame::new()
                    .fill(p.sidebar)
                    .inner_margin(egui::Margin::symmetric(12, 12)),
            )
            .show(ui, |ui| {
                let compose = egui::Button::new(
                    egui::RichText::new("＋  Compose")
                        .strong()
                        .color(p.on_accent),
                )
                .fill(p.accent)
                .min_size(egui::vec2(ui.available_width(), 38.0));
                if ui.add(compose).clicked() {
                    self.request_compose();
                }
                ui.add_space(14.0);
                ui.label(egui::RichText::new("MAILBOXES").small().color(p.muted));
                ui.add_space(4.0);
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for account in &self.accounts {
                        ui.add_space(6.0);
                        let selected = self.selected_account == Some(account.id);
                        let width = ui.available_width();
                        let (rect, response) =
                            ui.allocate_exact_size(egui::vec2(width, 34.0), egui::Sense::click());
                        let response = response.on_hover_text(account_label(account));
                        if response.hovered() {
                            ui.painter()
                                .rect_filled(rect, egui::CornerRadius::same(8), p.hover);
                        }
                        let avatar_center = rect.left_center() + egui::vec2(16.0, 0.0);
                        ui.painter()
                            .circle_filled(avatar_center, 12.0, p.accent_soft);
                        let _ = ui.painter().text(
                            avatar_center,
                            egui::Align2::CENTER_CENTER,
                            account_initial(account),
                            egui::FontId::proportional(11.0),
                            p.accent,
                        );
                        let label = fit_text(ui, &account_label(account), (width - 46.0).max(40.0));
                        let _ = ui.painter().text(
                            rect.left_center() + egui::vec2(36.0, 0.0),
                            egui::Align2::LEFT_CENTER,
                            label,
                            egui::FontId::proportional(13.0),
                            if selected { p.accent } else { p.text },
                        );
                        if response.clicked() {
                            select_account_request = Some(account.id);
                        }
                        ui.spacing_mut().item_spacing.y = 3.0;
                        for row in self
                            .folders
                            .iter()
                            .filter(|row| row.folder.account_id == account.id)
                        {
                            let selected = self.selected_folder == Some(row.folder.id);
                            let width = ui.available_width();
                            let (rect, response) = ui
                                .allocate_exact_size(egui::vec2(width, 28.0), egui::Sense::click());
                            if selected || response.hovered() {
                                ui.painter().rect_filled(
                                    rect,
                                    egui::CornerRadius::same(8),
                                    if selected { p.selection } else { p.hover },
                                );
                            }
                            let color = if selected { p.accent } else { p.text };
                            let label =
                                format!("{}   {}", folder_glyph(&row.folder.role), row.folder.name);
                            let label = fit_text(ui, &label, (width - 20.0).max(40.0));
                            let _ = ui.painter().text(
                                rect.left_center() + egui::vec2(10.0, 0.0),
                                egui::Align2::LEFT_CENTER,
                                label,
                                egui::FontId::proportional(14.0),
                                color,
                            );
                            if response.clicked() {
                                select_folder = Some(row.folder.id);
                            }
                        }
                        ui.spacing_mut().item_spacing.y = 8.0;
                        ui.add_space(8.0);
                    }
                });
            });

        egui::Panel::right("reader")
            .resizable(true)
            .default_size(540.0)
            .frame(
                egui::Frame::new()
                    .fill(p.bg)
                    .inner_margin(egui::Margin::symmetric(18, 14)),
            )
            .show(ui, |ui| {
                if let Some(reader) = &self.reader {
                    egui::Frame::new()
                        .fill(p.surface)
                        .stroke(egui::Stroke::new(1.0, p.border))
                        .corner_radius(egui::CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(16))
                        .show(ui, |ui| {
                            ui.heading(egui::RichText::new(&reader.subject));
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                let initial = sender_initial(&reader.from);
                                let (avatar, _) = ui.allocate_exact_size(
                                    egui::vec2(36.0, 36.0),
                                    egui::Sense::hover(),
                                );
                                ui.painter()
                                    .circle_filled(avatar.center(), 18.0, p.accent_soft);
                                let _ = ui.painter().text(
                                    avatar.center(),
                                    egui::Align2::CENTER_CENTER,
                                    initial,
                                    egui::FontId::proportional(15.0),
                                    p.accent,
                                );
                                ui.add_space(4.0);
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new(addresses_label(&reader.from))
                                            .strong(),
                                    );
                                    if !reader.to.is_empty() {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "To: {}",
                                                addresses_label(&reader.to)
                                            ))
                                            .small()
                                            .color(p.muted),
                                        );
                                    }
                                });
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if let Some(date) = &reader.date {
                                            ui.label(
                                                egui::RichText::new(short_date(Some(date)))
                                                    .small()
                                                    .color(p.muted),
                                            );
                                        }
                                    },
                                );
                            });
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                if ui.button("Reply").clicked() {
                                    reply_action = Some(ReplyMode::Reply);
                                }
                                if ui.button("Reply all").clicked() {
                                    reply_action = Some(ReplyMode::ReplyAll);
                                }
                                if ui.button("Forward").clicked() {
                                    reply_action = Some(ReplyMode::Forward);
                                }
                            });
                            if let Some(stored) = self
                                .messages
                                .iter()
                                .find(|message| Some(message.id) == self.selected_message)
                            {
                                let seen = has_flag(&stored.flags, "\\Seen");
                                let flagged = has_flag(&stored.flags, "\\Flagged");
                                ui.add_space(2.0);
                                ui.separator();
                                ui.horizontal(|ui| {
                                    if ui
                                        .button(if seen {
                                            "Mark unread"
                                        } else {
                                            "Mark read"
                                        })
                                        .clicked()
                                    {
                                        flag_action = Some(FlagAction::Seen(!seen));
                                    }
                                    if ui
                                        .button(if flagged { "Unflag" } else { "Flag" })
                                        .clicked()
                                    {
                                        flag_action = Some(FlagAction::Flagged(!flagged));
                                    }
                                    if ui.button("Move...").clicked() {
                                        move_requested = Some(stored.id);
                                    }
                                    if ui.button("Delete").clicked() {
                                        delete_requested = Some(stored.id);
                                    }
                                    if self.flag_receiver.is_some() {
                                        ui.label(
                                            egui::RichText::new("Updating flags...")
                                                .small()
                                                .color(p.muted),
                                        );
                                    }
                                });
                            }
                        });
                    ui.add_space(12.0);
                    if !reader.attachments.is_empty() {
                        ui.separator();
                        ui.label(format!("{} attachment(s)", reader.attachments.len()));
                        ui.horizontal(|ui| {
                            ui.label("Save to:");
                            ui.text_edit_singleline(&mut self.attachment_dir);
                        });
                        for (index, attachment) in reader.attachments.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(format!(
                                    "  {}  ({} , {})",
                                    attachment.name,
                                    attachment.content_type,
                                    format_size(attachment.size)
                                ));
                                if ui.button("Save").clicked() {
                                    save_attachment_index = Some(index);
                                }
                            });
                        }
                    }
                    ui.separator();
                    if let Some(sanitized) = &self.reader_html {
                        let note = if sanitized.blocked_remote_content {
                            "HTML shown as sanitized text; scripts, forms, images, and remote content were blocked."
                        } else {
                            "HTML shown as sanitized text; scripts and forms were blocked."
                        };
                        ui.label(egui::RichText::new(note).small().weak());
                    }
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        if let Some(text) = &reader.body_text {
                            ui.label(text);
                        } else if let Some(sanitized) = &self.reader_html {
                            if sanitized.text.is_empty() {
                                ui.label("This message has no readable text.");
                            } else {
                                ui.label(&sanitized.text);
                            }
                        } else if reader.body_html.is_some() {
                            ui.label("This HTML message could not be rendered safely.");
                        } else {
                            ui.label("This message has no body.");
                        }
                        if let Some(sanitized) = &self.reader_html
                            && !sanitized.links.is_empty()
                        {
                            ui.separator();
                            ui.label(
                                egui::RichText::new("Links (not opened automatically)")
                                    .small()
                                    .weak(),
                            );
                            for link in &sanitized.links {
                                let _ = ui.selectable_label(false, egui::RichText::new(link).small());
                            }
                        }
                    });
                } else if let Some(error) = &self.reader_error {
                    ui.colored_label(egui::Color32::RED, error);
                } else {
                    ui.label("Select a message to read it.");
                }
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(p.bg)
                    .inner_margin(egui::Margin::symmetric(14, 12)),
            )
            .show(ui, |ui| {
                let title = if self.search_active {
                    format!("Search: {}", self.search_query.trim())
                } else {
                    self.selected_folder
                        .and_then(|id| {
                            self.folders
                                .iter()
                                .find(|row| row.folder.id == id)
                                .map(|row| row.folder.name.clone())
                        })
                        .unwrap_or_else(|| "No folder".to_owned())
                };
                ui.horizontal(|ui| {
                    ui.heading(egui::RichText::new(title).size(20.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::Frame::new()
                            .fill(p.surface)
                            .stroke(egui::Stroke::new(1.0, p.border))
                            .corner_radius(egui::CornerRadius::same(12))
                            .inner_margin(egui::Margin::symmetric(10, 3))
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} message(s)",
                                        self.messages.len()
                                    ))
                                    .small()
                                    .color(p.muted),
                                );
                            });
                    });
                });
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    if ui.small_button("Refresh").clicked() {
                        refresh_requested = true;
                    }
                    if ui.small_button("Folders").clicked() {
                        folder_refresh_requested = true;
                    }
                    if ui.small_button("Sync").clicked() {
                        folder_sync_requested = true;
                    }
                    if ui.small_button("Sync all").clicked() {
                        sync_all_requested = true;
                    }
                    if self.watch_stop.is_some() && ui.small_button("Stop watching").clicked() {
                        if let Some(stop) = &self.watch_stop {
                            stop.store(true, Ordering::Relaxed);
                        }
                        self.status = "Stopping the watch...".to_owned();
                    }
                });
                ui.add_space(4.0);
                ui.separator();
                egui::ScrollArea::vertical().show(ui, |ui| {
                    if self.messages.is_empty() {
                        ui.add_space(30.0);
                        ui.vertical_centered(|ui| {
                            let (message, hint) = if self.search_active {
                                ("No messages match this search.", None)
                            } else if self.accounts.is_empty() {
                                (
                                    "No account yet.",
                                    Some("Use File → Add account & sync..., or run with --demo."),
                                )
                            } else {
                                (
                                    "No messages in this folder.",
                                    Some("Use File → Import EML folder..., or run with --demo."),
                                )
                            };
                            ui.label(egui::RichText::new(message).color(p.muted));
                            if let Some(hint) = hint {
                                ui.label(egui::RichText::new(hint).small().color(p.muted));
                            }
                        });
                    }
                    for message in &self.messages {
                        let selected = self.selected_message == Some(message.id);
                        let unread = !has_flag(&message.flags, "\\Seen");
                        let flagged = has_flag(&message.flags, "\\Flagged");
                        let snippet = list_snippet(&message.search_text);
                        let subject_line = if snippet.is_empty() {
                            message.subject.clone()
                        } else {
                            format!("{} — {snippet}", message.subject)
                        };
                        let date = short_date(message.date.as_deref());
                        ui.horizontal(|ui| {
                            let (dot, _) = ui
                                .allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                            if unread {
                                ui.painter().circle_filled(dot.center(), 3.0, p.accent);
                            }
                            let flag_text = if flagged { "⚑" } else { "☆" };
                            let flag = ui.add(
                                egui::Button::new(
                                    egui::RichText::new(flag_text).color(if flagged {
                                        p.accent
                                    } else {
                                        p.muted
                                    }),
                                )
                                .frame(false)
                                .min_size(egui::vec2(24.0, 24.0)),
                            );
                            if flag.clicked() {
                                row_flag_requested = Some((message.id, !flagged));
                            }
                            let width = ui.available_width();
                            let detail = if date.is_empty() {
                                subject_line.clone()
                            } else {
                                format!("{date}  ·  {subject_line}")
                            };
                            let text_width = (width - 24.0).max(60.0);
                            let sender_line = addresses_label(&message.from);
                            let label = format!(
                                "{}\n{}",
                                fit_text(ui, &sender_line, text_width),
                                fit_text(ui, &detail, text_width)
                            );
                            let text = egui::RichText::new(label);
                            let text = if unread { text.strong() } else { text };
                            if ui
                                .add_sized([width, 54.0], egui::Button::selectable(selected, text))
                                .clicked()
                            {
                                select_message = Some(message.id);
                            }
                        });
                        ui.add_space(2.0);
                    }
                });
            });

        if self.compose_open {
            let mut open = true;
            let mut close_requested = false;
            let title = if self.draft_subject.starts_with("Re:") {
                "Reply"
            } else if self.draft_subject.starts_with("Fwd:") {
                "Forward"
            } else {
                "New message"
            };
            egui::Window::new(title)
                .id(egui::Id::unique("compose"))
                .open(&mut open)
                .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-16.0, -16.0))
                .default_size(egui::vec2(560.0, 520.0))
                .resizable(true)
                .collapsible(false)
                .show(ui.ctx(), |ui| {
                    egui::Grid::new("compose-fields")
                        .num_columns(2)
                        .spacing([8.0, 4.0])
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("To").small().color(p.muted),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.draft_to)
                                    .hint_text("Recipients")
                                    .background_color(p.faint)
                                    .margin(egui::Margin::symmetric(10, 5))
                                    .desired_width(ui.available_width()),
                            );
                            ui.end_row();
                            ui.label(
                                egui::RichText::new("Cc").small().color(p.muted),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.draft_cc)
                                    .hint_text("Optional")
                                    .background_color(p.faint)
                                    .margin(egui::Margin::symmetric(10, 5))
                                    .desired_width(ui.available_width()),
                            );
                            ui.end_row();
                            ui.label(
                                egui::RichText::new("Subject")
                                    .small()
                                    .color(p.muted),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.draft_subject)
                                    .hint_text("Subject")
                                    .background_color(p.faint)
                                    .margin(egui::Margin::symmetric(10, 5))
                                    .desired_width(ui.available_width()),
                            );
                            ui.end_row();
                        });
                    ui.separator();
                    ui.add(
                        egui::TextEdit::multiline(&mut self.draft_body)
                            .hint_text("Write a message")
                            .background_color(p.faint)
                            .margin(egui::Margin::symmetric(12, 10))
                            .desired_rows(14)
                            .desired_width(f32::INFINITY),
                    );
                    ui.collapsing("Attachments", |ui| {
                        ui.label("One path per line, or ; separated.");
                        ui.add(
                            egui::TextEdit::multiline(&mut self.draft_attachments)
                                .background_color(p.faint)
                                .margin(egui::Margin::symmetric(10, 5))
                                .desired_rows(2)
                                .desired_width(f32::INFINITY),
                        );
                        if !self.draft_forwarded_attachments.is_empty() {
                            ui.label(format!(
                                "{} forwarded attachment(s) will be included.",
                                self.draft_forwarded_attachments.len()
                            ));
                        }
                    });
                    ui.label(
                        egui::RichText::new(
                            "Files are read when you save or send. Max 10 MiB each, 25 MiB total; file names are encoded safely in the MIME headers.",
                        )
                        .small()
                        .weak(),
                    );
                    ui.separator();
                    ui.horizontal(|ui| {
                        let can_send =
                            self.send_receiver.is_none() && !self.accounts.is_empty();
                        let send = egui::Button::new(
                            egui::RichText::new("Send").strong().color(p.on_accent),
                        )
                        .fill(p.accent);
                        if ui.add_enabled(can_send, send).clicked() {
                            send_mail = true;
                        }
                        if ui.button("Save draft").clicked() {
                            save_draft = true;
                        }
                        if ui.button("Close").clicked() {
                            close_requested = true;
                        }
                        if self.send_receiver.is_some() {
                            ui.label("Sending...");
                        }
                    });
                    ui.label(
                        egui::RichText::new(
                            "Saving a draft builds a real EML and stores it in the Drafts folder. Send uses the account's SMTP settings and a password saved in the OS keychain.",
                        )
                        .small()
                        .weak(),
                    );
                });
            if close_requested {
                open = false;
            }
            self.compose_open = open;
        }

        if self.shortcuts_open {
            let mut open = true;
            egui::Window::new("Keyboard shortcuts")
                .open(&mut open)
                .default_width(360.0)
                .show(ui.ctx(), |ui| {
                    egui::Grid::new("shortcut-grid")
                        .num_columns(2)
                        .striped(true)
                        .spacing([16.0, 4.0])
                        .show(ui, |ui| {
                            for (keys, action) in [
                                ("j", "Next (older) message"),
                                ("k", "Previous (newer) message"),
                                ("o / Enter", "Open the first message"),
                                ("c", "Compose a new message"),
                                ("r", "Reply to the selected message"),
                                ("f", "Forward the selected message"),
                                ("/", "Focus search"),
                                ("?", "Show this list"),
                            ] {
                                ui.label(egui::RichText::new(keys).monospace());
                                ui.label(action);
                                ui.end_row();
                            }
                        });
                    ui.label(
                        egui::RichText::new("Shortcuts are ignored while a text field has focus.")
                            .small()
                            .weak(),
                    );
                });
            self.shortcuts_open = open;
        }

        if self.import_open {
            let mut open = true;
            egui::Window::new("Import EML folder")
                .open(&mut open)
                .default_width(520.0)
                .show(ui.ctx(), |ui| {
                    ui.label("Folder containing .eml files:");
                    ui.text_edit_singleline(&mut self.import_path);
                    ui.label(
                        egui::RichText::new(
                            "The files are imported into the selected folder. Duplicates are skipped by Message-ID or content hash.",
                        )
                        .small()
                        .weak(),
                    );
                    if ui.button("Import folder").clicked() {
                        import_folder = true;
                    }
                });
            self.import_open = open;
        }

        if self.account_open {
            let mut open = true;
            let mut submit = None;
            let mut authorize_requested = false;
            let mut revoke_requested = false;
            egui::Window::new("Add account & sync")
                .open(&mut open)
                .default_width(560.0)
                .show(ui.ctx(), |ui| {
                    ui.label("Email address:");
                    ui.text_edit_singleline(&mut self.new_address);
                    ui.label("Display name (optional):");
                    ui.text_edit_singleline(&mut self.new_name);
                    ui.separator();
                    ui.label("IMAP server:");
                    ui.text_edit_singleline(&mut self.new_imap_host);
                    ui.horizontal(|ui| {
                        ui.label("Port:");
                        ui.text_edit_singleline(&mut self.new_imap_port);
                    });
                    ui.label("Security:");
                    ui.radio_value(
                        &mut self.new_imap_security,
                        Security::ImplicitTls,
                        "Implicit TLS (993)",
                    );
                    ui.radio_value(
                        &mut self.new_imap_security,
                        Security::StartTls,
                        "STARTTLS (143)",
                    );
                    ui.radio_value(
                        &mut self.new_imap_security,
                        Security::Plaintext,
                        "Plaintext (localhost lab only)",
                    );
                    ui.label("Username (empty: the email address):");
                    ui.text_edit_singleline(&mut self.new_imap_user);
                    ui.separator();
                    ui.label("SMTP server (for Send; optional now):");
                    ui.text_edit_singleline(&mut self.new_smtp_host);
                    ui.horizontal(|ui| {
                        ui.label("Port:");
                        ui.text_edit_singleline(&mut self.new_smtp_port);
                    });
                    ui.label("Security:");
                    ui.radio_value(
                        &mut self.new_smtp_security,
                        Security::StartTls,
                        "STARTTLS (587)",
                    );
                    ui.radio_value(
                        &mut self.new_smtp_security,
                        Security::ImplicitTls,
                        "Implicit TLS (465)",
                    );
                    ui.radio_value(
                        &mut self.new_smtp_security,
                        Security::Plaintext,
                        "Plaintext (localhost lab only)",
                    );
                    ui.label("SMTP username (empty: no AUTH; use a full login for providers):");
                    ui.text_edit_singleline(&mut self.new_smtp_user);
                    ui.separator();
                    ui.label("Signature (plain text; added to new messages and above replies):");
                    ui.add(
                        egui::TextEdit::multiline(&mut self.new_signature)
                            .desired_rows(3)
                            .desired_width(f32::INFINITY),
                    );
                    ui.separator();
                    ui.label("Authentication:");
                    ui.radio_value(
                        &mut self.new_auth_kind,
                        AuthKind::Password,
                        "Password / app password",
                    );
                    ui.radio_value(
                        &mut self.new_auth_kind,
                        AuthKind::OAuth2,
                        "OAuth2 (XOAUTH2)",
                    );
                    match self.new_auth_kind {
                        AuthKind::Password => {
                            ui.label("Password / app password:");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.new_imap_password)
                                    .password(true),
                            );
                            ui.checkbox(
                                &mut self.remember_password,
                                "Remember password in the OS keychain",
                            );
                            ui.label(
                                egui::RichText::new(
                                    "Leave the password empty to use a saved one. Remember stores it in the OS keychain; on Linux that is a keyutils cache backed by the Secret Service (GNOME Keyring, KWallet).",
                                )
                                .small()
                                .weak(),
                            );
                        }
                        AuthKind::OAuth2 => {
                            ui.label("Authorization endpoint:");
                            ui.text_edit_singleline(&mut self.new_oauth_auth_endpoint);
                            ui.label("Token endpoint:");
                            ui.text_edit_singleline(&mut self.new_oauth_endpoint);
                            ui.label("Client ID:");
                            ui.text_edit_singleline(&mut self.new_oauth_client_id);
                            ui.label("Scope (optional):");
                            ui.text_edit_singleline(&mut self.new_oauth_scope);
                            ui.label("Refresh token (empty: use a saved one):");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.new_oauth_refresh_token)
                                    .password(true),
                            );
                            ui.label("Client secret (optional; stored in the OS keychain):");
                            ui.add(
                                egui::TextEdit::singleline(&mut self.new_oauth_client_secret)
                                    .password(true),
                            );
                            ui.label("Revocation endpoint (optional; for sign-out):");
                            ui.text_edit_singleline(&mut self.new_oauth_revocation_endpoint);
                            ui.horizontal(|ui| {
                                let can_authorize = self.auth_flow_receiver.is_none();
                                if ui
                                    .add_enabled(
                                        can_authorize,
                                        egui::Button::new("Authorize in browser..."),
                                    )
                                    .clicked()
                                {
                                    authorize_requested = true;
                                }
                                if self.auth_flow_receiver.is_some() {
                                    ui.label("Waiting for the browser...");
                                }
                            });
                            ui.horizontal(|ui| {
                                let can_revoke = self.revoke_receiver.is_none();
                                if ui
                                    .add_enabled(
                                        can_revoke,
                                        egui::Button::new("Revoke & forget tokens"),
                                    )
                                    .clicked()
                                {
                                    revoke_requested = true;
                                }
                                if self.revoke_receiver.is_some() {
                                    ui.label("Revoking...");
                                }
                            });
                            ui.label(
                                egui::RichText::new(
                                    "Authorize opens the system browser and listens on loopback for the callback; the refresh token is saved in the OS keychain. You can also paste a refresh token from your provider. Access tokens are refreshed in the background and never written to SQLite.",
                                )
                                .small()
                                .weak(),
                            );
                        }
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        let available = self.sync_receiver.is_none();
                        if ui
                            .add_enabled(available, egui::Button::new("Add & sync"))
                            .clicked()
                        {
                            submit = Some(SyncMode::Once);
                        }
                        if ui
                            .add_enabled(
                                available,
                                egui::Button::new("Watch INBOX (until stopped)"),
                            )
                            .clicked()
                        {
                            submit = Some(SyncMode::Watch);
                        }
                        if !available {
                            ui.label("A sync/watch is running; use Stop watching in the toolbar.");
                        }
                    });
                });
            self.account_open = open;
            if authorize_requested {
                self.start_browser_authorization();
            }
            if revoke_requested {
                self.start_revoke_oauth();
            }
            if let Some(mode) = submit {
                self.start_add_and_sync(mode);
            }
        }

        if let Some(id) = self.pending_delete {
            let mut open = true;
            let mut confirm = false;
            let mut cancel = false;
            egui::Window::new("Delete message?")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ui.ctx(), |ui| {
                    ui.label("Remove the local copy and mark the message \\Deleted on the server?");
                    ui.horizontal(|ui| {
                        if ui.button("Delete").clicked() {
                            confirm = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if confirm {
                self.pending_delete = None;
                self.delete_message(id);
            } else if cancel || !open {
                self.pending_delete = None;
            }
        }

        if self.purge_confirm {
            let mut open = true;
            let mut confirm = false;
            let mut cancel = false;
            egui::Window::new("Empty deleted messages?")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ui.ctx(), |ui| {
                    ui.label(
                        "Permanently remove every deleted message for the selected account? \
                         This cannot be undone.",
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Empty").clicked() {
                            confirm = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if confirm {
                self.purge_confirm = false;
                self.empty_deleted_messages();
            } else if cancel || !open {
                self.purge_confirm = false;
            }
        }

        if let Some(account_id) = self.pending_account_remove {
            let label = self
                .accounts
                .iter()
                .find(|account| account.id == account_id)
                .map(account_label)
                .unwrap_or_else(|| format!("account {account_id}"));
            let mut open = true;
            let mut confirm = false;
            let mut cancel = false;
            egui::Window::new("Remove account?")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ui.ctx(), |ui| {
                    ui.label(format!("Remove {label} from Corvid?"));
                    ui.label(
                        "Local messages, folders, rules, settings, and saved keychain secrets \
                         for this account will be deleted. Mail on the server is not touched.",
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Remove account").clicked() {
                            confirm = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });
            if confirm {
                self.pending_account_remove = None;
                self.remove_account(account_id);
            } else if cancel || !open {
                self.pending_account_remove = None;
            }
        }

        if self.move_dialog_open {
            let mut open = true;
            let mut do_move = false;
            egui::Window::new("Move message")
                .collapsible(false)
                .resizable(false)
                .open(&mut open)
                .show(ui.ctx(), |ui| {
                    if let Some(message_id) = self.pending_move
                        && let Some(message) = self
                            .messages
                            .iter()
                            .find(|message| message.id == message_id)
                    {
                        ui.label(format!("Move \"{}\" to:", message.subject));
                        let targets: Vec<(i64, String)> = self
                            .folders
                            .iter()
                            .filter(|row| {
                                row.folder.account_id == message.account_id
                                    && row.folder.id != message.folder_id
                            })
                            .map(|row| (row.folder.id, row.folder.name.clone()))
                            .collect();
                        if targets.is_empty() {
                            ui.label("No other folders. Use Refresh folders first.");
                        }
                        let selected = targets
                            .iter()
                            .find(|(id, _)| Some(*id) == self.move_target)
                            .map(|(_, name)| name.clone())
                            .unwrap_or_else(|| "Select a folder".to_owned());
                        egui::ComboBox::from_label("Folder")
                            .selected_text(selected)
                            .show_ui(ui, |ui| {
                                for (id, name) in targets {
                                    ui.selectable_value(&mut self.move_target, Some(id), name);
                                }
                            });
                        if ui
                            .add_enabled(self.move_target.is_some(), egui::Button::new("Move"))
                            .clicked()
                        {
                            do_move = true;
                        }
                    }
                });
            if do_move {
                if let (Some(message_id), Some(target)) = (self.pending_move, self.move_target) {
                    self.move_dialog_open = false;
                    self.move_message_to(message_id, target);
                }
            } else if !open {
                self.move_dialog_open = false;
                self.pending_move = None;
                self.move_target = None;
            }
        }

        if self.rules_open {
            let mut open = true;
            let mut toggle = None;
            let mut delete = None;
            let mut add = false;
            egui::Window::new("Rules")
                .open(&mut open)
                .default_width(680.0)
                .show(ui.ctx(), |ui| {
                    ui.label(
                        egui::RichText::new(
                            "First enabled matching rule wins. Rules apply to messages fetched after they are saved; the folder is created on first use.",
                        )
                        .small()
                        .weak(),
                    );
                    ui.separator();
                    if self.rules.is_empty() {
                        ui.label("No rules yet.");
                    }
                    for rule in &self.rules {
                        ui.horizontal(|ui| {
                            let mut enabled = rule.enabled;
                            if ui.checkbox(&mut enabled, "").changed() {
                                toggle = Some((rule.id, enabled));
                            }
                            ui.label(rule_description(rule));
                            if ui.button("Delete").clicked() {
                                delete = Some(rule.id);
                            }
                        });
                    }
                    ui.separator();
                    ui.label("Add a rule for the first account:");
                    egui::ComboBox::from_label("Match")
                        .selected_text(rule_field_label(self.new_rule_field))
                        .show_ui(ui, |ui| {
                            for field in [RuleField::From, RuleField::To, RuleField::Subject] {
                                ui.selectable_value(
                                    &mut self.new_rule_field,
                                    field,
                                    rule_field_label(field),
                                );
                            }
                        });
                    ui.horizontal(|ui| {
                        ui.label("Contains:");
                        ui.text_edit_singleline(&mut self.new_rule_value);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Move to folder (empty: keep in place):");
                        ui.text_edit_singleline(&mut self.new_rule_folder);
                    });
                    ui.checkbox(&mut self.new_rule_seen, "Mark as read");
                    ui.checkbox(&mut self.new_rule_flagged, "Flag");
                    if ui.button("Add rule").clicked() {
                        add = true;
                    }
                });
            self.rules_open = open;
            if let Some((id, enabled)) = toggle {
                self.set_rule_enabled(id, enabled);
            }
            if let Some(id) = delete {
                self.delete_rule(id);
            }
            if add {
                self.add_rule_from_form();
            }
        }

        if let Some(account_id) = select_account_request {
            self.select_account(account_id);
        }
        if let Some(folder_id) = select_folder {
            self.select_folder(folder_id);
        }
        if let Some(message_id) = select_message {
            self.select_message(message_id);
        }
        if let Some((message_id, add)) = row_flag_requested {
            self.select_message(message_id);
            self.toggle_flag("\\Flagged", add);
        }
        if let Some(mode) = reply_action {
            self.begin_reply(mode);
        }
        if search_requested {
            self.run_search();
        }
        if folder_refresh_requested {
            self.refresh_server_folders();
        }
        if folder_sync_requested {
            self.sync_selected_folder();
        }
        if sync_all_requested {
            self.sync_all_account_folders();
        }
        if let Some(id) = delete_requested {
            self.pending_delete = Some(id);
        }
        if undo_requested {
            self.undo_delete();
        }
        if let Some(id) = move_requested {
            self.pending_move = Some(id);
            self.move_target = None;
            self.move_dialog_open = true;
        }
        if let Some(index) = save_attachment_index {
            self.save_attachment(index);
        }
        if let Some(action) = flag_action {
            match action {
                FlagAction::Seen(add) => self.toggle_flag("\\Seen", add),
                FlagAction::Flagged(add) => self.toggle_flag("\\Flagged", add),
            }
        }
        if save_draft {
            self.save_draft();
        }
        if send_mail {
            self.send_draft();
        }
        if import_folder {
            self.import_folder();
        }
        if refresh_requested {
            self.refresh();
        }
    }
}

fn demo_fixtures_dir() -> PathBuf {
    std::env::var_os("CORVID_DEMO_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/lab/fixtures")
        })
}

fn account_initial(account: &Account) -> String {
    let source = if account.display_name.trim().is_empty() {
        &account.address
    } else {
        &account.display_name
    };
    source
        .trim()
        .chars()
        .next()
        .map(|initial| initial.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_owned())
}

fn folder_glyph(role: &str) -> &'static str {
    match role {
        "inbox" => "◉",
        "sent" => "↗",
        "drafts" => "✎",
        "trash" => "⌫",
        "junk" => "!",
        "archive" => "▣",
        _ => "▫",
    }
}

fn account_label(account: &Account) -> String {
    if account.display_name.is_empty() {
        account.address.clone()
    } else {
        format!("{} <{}>", account.display_name, account.address)
    }
}

/// A short, whitespace-collapsed body excerpt for the message list.
fn list_snippet(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return String::new();
    }
    let mut snippet: String = collapsed.chars().take(90).collect();
    if collapsed.chars().count() > 90 {
        snippet.push('…');
    }
    snippet
}

/// Compact date for a list row: `MM-DD HH:MM` when the stored value is an ISO timestamp.
fn short_date(date: Option<&str>) -> String {
    let Some(date) = date else {
        return String::new();
    };
    let date = date.trim();
    if let Some((day, rest)) = date.split_once('T') {
        let day = day.get(5..).unwrap_or(day);
        let time = rest.get(0..5).unwrap_or(rest);
        return format!("{day} {time}");
    }
    date.to_owned()
}

/// Truncate a single line to the available pixel width, adding an ellipsis when needed.
fn fit_text(ui: &egui::Ui, text: &str, max_width: f32) -> String {
    let font_id = egui::TextStyle::Body.resolve(ui.style());
    let measure = |candidate: &str| {
        ui.painter()
            .layout_no_wrap(candidate.to_owned(), font_id.clone(), egui::Color32::WHITE)
            .size()
            .x
    };
    if max_width <= 0.0 || measure(text) <= max_width {
        return text.to_owned();
    }
    let characters: Vec<char> = text.chars().collect();
    let mut low = 0usize;
    let mut high = characters.len();
    while low < high {
        let mid = (low + high).div_ceil(2);
        let candidate: String = characters[..mid].iter().collect();
        if measure(&candidate) <= max_width {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let mut output: String = characters[..low.saturating_sub(1)].iter().collect();
    output.push('…');
    output
}

#[derive(Clone, Copy)]
struct Palette {
    dark: bool,
    bg: egui::Color32,
    sidebar: egui::Color32,
    surface: egui::Color32,
    hover: egui::Color32,
    border: egui::Color32,
    text: egui::Color32,
    muted: egui::Color32,
    accent: egui::Color32,
    accent_soft: egui::Color32,
    selection: egui::Color32,
    faint: egui::Color32,
    extreme: egui::Color32,
    error: egui::Color32,
    warn: egui::Color32,
    on_accent: egui::Color32,
}

fn palette_for(dark: bool) -> Palette {
    if dark {
        Palette {
            dark,
            bg: egui::Color32::from_rgb(12, 17, 23),
            sidebar: egui::Color32::from_rgb(15, 21, 28),
            surface: egui::Color32::from_rgb(20, 28, 37),
            hover: egui::Color32::from_rgb(28, 38, 49),
            border: egui::Color32::from_rgb(38, 50, 64),
            text: egui::Color32::from_rgb(230, 237, 243),
            muted: egui::Color32::from_rgb(139, 153, 168),
            accent: egui::Color32::from_rgb(45, 212, 191),
            accent_soft: egui::Color32::from_rgba_unmultiplied(45, 212, 191, 34),
            selection: egui::Color32::from_rgba_unmultiplied(45, 212, 191, 52),
            faint: egui::Color32::from_rgb(16, 23, 31),
            extreme: egui::Color32::from_rgb(9, 14, 19),
            error: egui::Color32::from_rgb(248, 113, 113),
            warn: egui::Color32::from_rgb(251, 191, 36),
            on_accent: egui::Color32::from_rgb(8, 20, 18),
        }
    } else {
        Palette {
            dark,
            bg: egui::Color32::from_rgb(246, 247, 249),
            sidebar: egui::Color32::from_rgb(238, 241, 245),
            surface: egui::Color32::from_rgb(255, 255, 255),
            hover: egui::Color32::from_rgb(231, 236, 242),
            border: egui::Color32::from_rgb(215, 222, 231),
            text: egui::Color32::from_rgb(17, 24, 39),
            muted: egui::Color32::from_rgb(102, 112, 133),
            accent: egui::Color32::from_rgb(15, 118, 110),
            accent_soft: egui::Color32::from_rgba_unmultiplied(15, 118, 110, 26),
            selection: egui::Color32::from_rgba_unmultiplied(15, 118, 110, 38),
            faint: egui::Color32::from_rgb(240, 243, 247),
            extreme: egui::Color32::from_rgb(255, 255, 255),
            error: egui::Color32::from_rgb(220, 38, 38),
            warn: egui::Color32::from_rgb(217, 119, 6),
            on_accent: egui::Color32::WHITE,
        }
    }
}

fn palette(ctx: &egui::Context) -> Palette {
    palette_for(ctx.theme() == egui::Theme::Dark)
}

/// Give both themes an original Corvid look: layered neutral surfaces, a teal accent, rounded
/// controls, comfortable spacing, and text that is readable at 100% DPI.
fn apply_theme(ctx: &egui::Context) {
    ctx.all_styles_mut(|style| {
        let p = palette_for(style.visuals.dark_mode);
        style.text_styles = [
            (egui::TextStyle::Heading, egui::FontId::proportional(23.0)),
            (egui::TextStyle::Body, egui::FontId::proportional(14.0)),
            (egui::TextStyle::Button, egui::FontId::proportional(14.0)),
            (egui::TextStyle::Small, egui::FontId::proportional(11.5)),
            (egui::TextStyle::Monospace, egui::FontId::monospace(13.0)),
        ]
        .into();
        style.spacing.item_spacing = egui::vec2(8.0, 8.0);
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.window_margin = egui::Margin::same(16);
        style.spacing.menu_margin = egui::Margin::same(8);
        style.spacing.interact_size = egui::vec2(0.0, 30.0);
        style.spacing.extra_text_line_spacing = 2.0;
        style.spacing.scroll.floating = true;
        style.spacing.scroll.bar_width = 7.0;
        style.spacing.scroll.bar_inner_margin = 4.0;
        style.spacing.scroll.content_margin = egui::Margin::symmetric(2, 2);

        let v = &mut style.visuals;
        v.dark_mode = p.dark;
        v.override_text_color = Some(p.text);
        v.weak_text_color = Some(p.muted);
        v.selection.bg_fill = p.selection;
        v.selection.stroke = egui::Stroke::new(1.0, p.text);
        v.hyperlink_color = p.accent;
        v.faint_bg_color = p.faint;
        v.extreme_bg_color = p.extreme;
        v.text_edit_bg_color = Some(p.extreme);
        v.code_bg_color = p.faint;
        v.warn_fg_color = p.warn;
        v.error_fg_color = p.error;
        v.window_fill = p.surface;
        v.window_stroke = egui::Stroke::new(1.0, p.border);
        v.window_corner_radius = egui::CornerRadius::same(12);
        v.window_shadow = egui::epaint::Shadow {
            offset: [0, 8],
            blur: 24,
            spread: 0,
            color: egui::Color32::from_rgba_unmultiplied(0, 0, 0, if p.dark { 120 } else { 36 }),
        };
        v.popup_shadow = egui::epaint::Shadow {
            offset: [0, 6],
            blur: 20,
            spread: 0,
            color: egui::Color32::from_rgba_unmultiplied(0, 0, 0, if p.dark { 110 } else { 30 }),
        };
        v.menu_corner_radius = egui::CornerRadius::same(10);
        v.panel_fill = p.bg;
        v.window_highlight_topmost = false;
        v.indent_has_left_vline = false;
        v.button_frame = true;
        v.striped = false;
        v.interact_cursor = Some(egui::CursorIcon::PointingHand);

        let radius = egui::CornerRadius::same(8);
        v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, p.text);
        v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, p.border);
        v.widgets.noninteractive.bg_fill = p.bg;
        v.widgets.noninteractive.weak_bg_fill = p.bg;
        v.widgets.noninteractive.corner_radius = radius;

        v.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, p.text);
        v.widgets.inactive.bg_stroke = egui::Stroke::NONE;
        v.widgets.inactive.bg_fill = p.surface;
        v.widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
        v.widgets.inactive.corner_radius = radius;

        v.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, p.text);
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, p.border);
        v.widgets.hovered.bg_fill = p.hover;
        v.widgets.hovered.weak_bg_fill = p.hover;
        v.widgets.hovered.corner_radius = radius;

        v.widgets.active.fg_stroke = egui::Stroke::new(1.0, p.text);
        v.widgets.active.bg_stroke = egui::Stroke::new(1.0, p.accent);
        v.widgets.active.bg_fill = p.accent_soft;
        v.widgets.active.weak_bg_fill = p.accent_soft;
        v.widgets.active.corner_radius = radius;

        v.widgets.open.fg_stroke = egui::Stroke::new(1.0, p.text);
        v.widgets.open.bg_stroke = egui::Stroke::new(1.0, p.border);
        v.widgets.open.bg_fill = p.hover;
        v.widgets.open.weak_bg_fill = p.hover;
        v.widgets.open.corner_radius = radius;
    });
}

fn rule_field_label(field: RuleField) -> &'static str {
    match field {
        RuleField::From => "From",
        RuleField::To => "To/Cc",
        RuleField::Subject => "Subject",
    }
}

fn rule_description(rule: &Rule) -> String {
    let mut text = format!(
        "If {} contains \"{}\"",
        rule_field_label(rule.field),
        rule.value
    );
    if let Some(folder) = &rule.move_to {
        text.push_str(&format!(" → move to {folder}"));
    }
    if rule.mark_seen {
        text.push_str(", mark read");
    }
    if rule.mark_flagged {
        text.push_str(", flag");
    }
    text
}

fn has_flag(flags: &[String], flag: &str) -> bool {
    flags
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(flag))
}

fn sender_header(account: &Account) -> String {
    if account.display_name.is_empty() || account.display_name == account.address {
        account.address.clone()
    } else {
        format!("{} <{}>", account.display_name, account.address)
    }
}

/// Read the attachment paths typed into the composer. The path is used only to read the file;
/// the MIME part carries the base name and the bytes.
fn read_attachments(input: &str) -> Result<Vec<OutgoingAttachment>, String> {
    const MAX_FILE: u64 = 10 * 1024 * 1024;
    const MAX_TOTAL: u64 = 25 * 1024 * 1024;

    let mut attachments = Vec::new();
    let mut total = 0u64;
    for line in input.split(['\n', ';']) {
        let path = line.trim();
        if path.is_empty() {
            continue;
        }
        let path = PathBuf::from(path);
        let metadata = std::fs::metadata(&path)
            .map_err(|error| format!("Attachment {}: {error}", path.display()))?;
        if !metadata.is_file() {
            return Err(format!("Attachment {} is not a file.", path.display()));
        }
        if metadata.len() > MAX_FILE {
            return Err(format!(
                "Attachment {} is larger than 10 MiB.",
                path.display()
            ));
        }
        total = total.saturating_add(metadata.len());
        if total > MAX_TOTAL {
            return Err("Attachments total more than 25 MiB.".to_owned());
        }
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| format!("Attachment name for {} is not valid UTF-8.", path.display()))?
            .to_owned();
        let data = std::fs::read(&path)
            .map_err(|error| format!("Could not read attachment {}: {error}", path.display()))?;
        attachments.push(OutgoingAttachment {
            content_type: content_type_for(&file_name).to_owned(),
            file_name,
            data,
        });
    }
    Ok(attachments)
}

fn sender_initial(addresses: &[corvid_core_mail::Address]) -> String {
    addresses
        .first()
        .and_then(|address| {
            address
                .name
                .as_deref()
                .filter(|name| !name.trim().is_empty())
                .map(str::to_owned)
                .or_else(|| Some(address.email.clone()))
        })
        .and_then(|value| value.trim().chars().next())
        .map(|initial| initial.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_owned())
}

fn addresses_label(addresses: &[corvid_core_mail::Address]) -> String {
    if addresses.is_empty() {
        return "(no address)".to_owned();
    }
    addresses
        .iter()
        .map(|address| {
            address
                .name
                .clone()
                .unwrap_or_else(|| address.email.clone())
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn split_addresses(input: &str) -> Vec<String> {
    input
        .split([',', ';'])
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host
            .parse::<std::net::IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
}

fn security_label(security: Security) -> &'static str {
    match security {
        Security::Plaintext => "plaintext",
        Security::StartTls => "start_tls",
        Security::ImplicitTls => "implicit_tls",
    }
}

fn security_from_label(label: &str) -> Option<Security> {
    match label {
        "plaintext" => Some(Security::Plaintext),
        "start_tls" => Some(Security::StartTls),
        "implicit_tls" => Some(Security::ImplicitTls),
        _ => None,
    }
}

/// `Bob <bob@example.test>` becomes `bob@example.test` for the SMTP envelope (`RCPT TO` takes
/// an address, not a display name). `SmtpClient::send` validates the result.
fn bare_address(address: &str) -> String {
    match (address.rfind('<'), address.rfind('>')) {
        (Some(start), Some(end)) if start < end => address[start + 1..end].trim().to_owned(),
        _ => address.trim().to_owned(),
    }
}

fn format_size(bytes: usize) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    let size = bytes as f64;
    if size >= MIB {
        format!("{:.1} MiB", size / MIB)
    } else if size >= KIB {
        format!("{:.1} KiB", size / KIB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_short_dates_for_list_rows() {
        assert_eq!(short_date(Some("2026-12-12T10:05:00Z")), "12-12 10:05");
        assert_eq!(short_date(Some("2026-12-12")), "2026-12-12");
        assert_eq!(short_date(Some("  ")), "");
        assert_eq!(short_date(None), "");
    }

    #[test]
    fn collapses_and_bounds_list_snippets() {
        assert_eq!(list_snippet("hello \n  world"), "hello world");
        assert_eq!(list_snippet("   "), "");
        let long = "x".repeat(200);
        let snippet = list_snippet(&long);
        assert_eq!(snippet.chars().count(), 91);
        assert!(snippet.ends_with('…'));
    }
}
