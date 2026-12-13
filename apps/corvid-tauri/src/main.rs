//! Corvid's Tauri host.
//!
//! The web UI in `frontend/` is presentation only. All mailbox state, parsing, sanitization, and
//! local mutations go through the Rust commands below, which use the same `corvid-core-*` crates
//! as the egui shell. The webview never owns credentials or SQLite.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use corvid_core_mail::{Address, OutgoingMessage, build as build_message, parse};
use corvid_core_security::sanitize_html;
use corvid_core_store::{Account, Folder, Store, StoredMessage};
use serde::Serialize;
use tauri::{Manager, State};

struct AppState {
    store: Mutex<Store>,
}

#[derive(Serialize)]
struct AccountView {
    id: i64,
    address: String,
    display_name: String,
    initial: String,
}

#[derive(Serialize)]
struct FolderView {
    id: i64,
    account_id: i64,
    name: String,
    role: String,
    unread: usize,
    total: usize,
}

#[derive(Serialize)]
struct MessageView {
    id: i64,
    folder_id: i64,
    sender: String,
    sender_email: String,
    subject: String,
    snippet: String,
    date: String,
    unread: bool,
    flagged: bool,
}

#[derive(Serialize)]
struct FolderData {
    account_id: i64,
    folders: Vec<FolderView>,
    selected_folder: Option<i64>,
    messages: Vec<MessageView>,
}

#[derive(Serialize)]
struct Bootstrap {
    accounts: Vec<AccountView>,
    folder_data: Option<FolderData>,
    demo_status: String,
}

#[derive(Serialize)]
struct AttachmentView {
    name: String,
    content_type: String,
    size: usize,
}

#[derive(Serialize)]
struct ReadView {
    id: i64,
    folder_id: i64,
    subject: String,
    from: String,
    from_email: String,
    to: String,
    cc: String,
    date: String,
    body: String,
    links: Vec<String>,
    attachments: Vec<AttachmentView>,
    unread: bool,
    flagged: bool,
}

fn main() {
    let demo = std::env::args().any(|arg| arg == "--demo")
        || std::env::var("CORVID_DEMO").is_ok_and(|value| value == "1");
    let data_dir = std::env::var_os("CORVID_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("target/corvid-tauri-data"));

    tauri::Builder::default()
        .setup(move |app| {
            let store = open_store(&data_dir, demo)?;
            app.manage(AppState {
                store: Mutex::new(store),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            bootstrap,
            account_folders,
            folder_messages,
            search_messages,
            read_message,
            set_seen,
            toggle_flag,
            delete_message,
            save_draft,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Corvid");
}

fn open_store(data_dir: &Path, demo: bool) -> Result<Store, Box<dyn std::error::Error>> {
    let store = Store::open(data_dir.join("mail.db"), data_dir.join("eml"))?;
    if demo {
        seed_demo(&store);
    }
    Ok(store)
}

/// Seed the same synthetic demo mailbox as the egui shell (development only).
fn seed_demo(store: &Store) -> String {
    if !store.list_accounts().map(|a| a.is_empty()).unwrap_or(false) {
        return "Store already has accounts; demo seeding skipped.".to_owned();
    }
    let account = match store.add_account("demo@example.test", "Demo") {
        Ok(account) => account,
        Err(error) => return format!("Demo account failed: {error}"),
    };
    let inbox = match store.ensure_folder(account, "Inbox", "inbox") {
        Ok(folder) => folder,
        Err(error) => return format!("Demo inbox failed: {error}"),
    };
    let _ = store.ensure_folder(account, "Drafts", "drafts");
    let _ = store.ensure_folder(account, "Sent", "sent");
    let _ = store.ensure_folder(account, "Trash", "trash");
    let fixtures = std::env::var_os("CORVID_DEMO_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("tools/lab/fixtures"));
    match store.import_folder(account, inbox, &fixtures) {
        Ok(report) => format!(
            "Demo: imported {} message(s) from {}",
            report.imported,
            fixtures.display()
        ),
        Err(error) => format!("Demo import failed: {error}"),
    }
}

fn account_view(account: &Account) -> AccountView {
    let source = if account.display_name.trim().is_empty() {
        &account.address
    } else {
        &account.display_name
    };
    AccountView {
        id: account.id,
        address: account.address.clone(),
        display_name: account.display_name.clone(),
        initial: source
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".to_owned()),
    }
}

fn has_flag(flags: &[String], wanted: &str) -> bool {
    flags.iter().any(|flag| flag.eq_ignore_ascii_case(wanted))
}

fn short_snippet(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut snippet: String = collapsed.chars().take(140).collect();
    if collapsed.chars().count() > 140 {
        snippet.push('…');
    }
    snippet
}

fn display_name(addresses: &[Address]) -> (String, String) {
    let Some(address) = addresses.first() else {
        return (String::new(), String::new());
    };
    let name = address
        .name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(address.email.as_str())
        .to_owned();
    (name, address.email.clone())
}

fn message_view(message: &StoredMessage) -> MessageView {
    let (sender, sender_email) = display_name(&message.from);
    MessageView {
        id: message.id,
        folder_id: message.folder_id,
        sender,
        sender_email,
        subject: message.subject.clone(),
        snippet: short_snippet(&message.search_text),
        date: message.date.clone().unwrap_or_default(),
        unread: !has_flag(&message.flags, "\\Seen"),
        flagged: has_flag(&message.flags, "\\Flagged"),
    }
}

fn folder_views(store: &Store, account_id: i64) -> Result<Vec<FolderView>, String> {
    let folders = store
        .list_folders(account_id)
        .map_err(|error| error.to_string())?;
    let mut views = Vec::with_capacity(folders.len());
    for folder in folders {
        let messages = store
            .list_messages(folder.id, 5000)
            .map_err(|error| error.to_string())?;
        views.push(folder_view(folder, &messages));
    }
    Ok(views)
}

fn folder_view(folder: Folder, messages: &[StoredMessage]) -> FolderView {
    FolderView {
        id: folder.id,
        account_id: folder.account_id,
        name: folder.name,
        role: folder.role,
        unread: messages
            .iter()
            .filter(|message| !has_flag(&message.flags, "\\Seen"))
            .count(),
        total: messages.len(),
    }
}

fn messages_in(store: &Store, folder_id: i64) -> Result<Vec<MessageView>, String> {
    let messages = store
        .list_messages(folder_id, 500)
        .map_err(|error| error.to_string())?;
    Ok(messages.iter().map(message_view).collect())
}

fn preferred_folder(folders: &[FolderView]) -> Option<i64> {
    folders
        .iter()
        .find(|folder| folder.role == "inbox")
        .or_else(|| folders.first())
        .map(|folder| folder.id)
}

fn folder_data(store: &Store, account_id: i64) -> Result<FolderData, String> {
    let folders = folder_views(store, account_id)?;
    let selected_folder = preferred_folder(&folders);
    let messages = match selected_folder {
        Some(folder_id) => messages_in(store, folder_id)?,
        None => Vec::new(),
    };
    Ok(FolderData {
        account_id,
        folders,
        selected_folder,
        messages,
    })
}

#[tauri::command]
fn bootstrap(state: State<'_, AppState>) -> Result<Bootstrap, String> {
    let store = state.store.lock().map_err(|_| "mail store lock poisoned")?;
    let accounts = store
        .list_accounts()
        .map_err(|error| error.to_string())?
        .iter()
        .map(account_view)
        .collect::<Vec<_>>();
    let folder_data = accounts
        .first()
        .map(|account| folder_data(&store, account.id))
        .transpose()?;
    Ok(Bootstrap {
        accounts,
        folder_data,
        demo_status: String::new(),
    })
}

#[tauri::command]
fn account_folders(account_id: i64, state: State<'_, AppState>) -> Result<FolderData, String> {
    let store = state.store.lock().map_err(|_| "mail store lock poisoned")?;
    folder_data(&store, account_id)
}

#[tauri::command]
fn folder_messages(folder_id: i64, state: State<'_, AppState>) -> Result<Vec<MessageView>, String> {
    let store = state.store.lock().map_err(|_| "mail store lock poisoned")?;
    messages_in(&store, folder_id)
}

#[tauri::command]
fn search_messages(
    query: String,
    account_id: Option<i64>,
    state: State<'_, AppState>,
) -> Result<Vec<MessageView>, String> {
    let store = state.store.lock().map_err(|_| "mail store lock poisoned")?;
    let messages = store
        .search_messages(&query, 200)
        .map_err(|error| error.to_string())?;
    Ok(messages
        .iter()
        .filter(|message| account_id.is_none_or(|id| message.account_id == id))
        .map(message_view)
        .collect())
}

#[tauri::command]
fn read_message(id: i64, state: State<'_, AppState>) -> Result<ReadView, String> {
    let store = state.store.lock().map_err(|_| "mail store lock poisoned")?;
    let message = store
        .get_message(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "message not found".to_owned())?;
    let raw = fs::read(&message.eml_path).map_err(|error| error.to_string())?;
    let parsed = parse(&raw).map_err(|error| error.to_string())?;
    let sanitized = parsed.body_html.as_deref().map(sanitize_html);
    let body = parsed
        .body_text
        .clone()
        .or_else(|| sanitized.as_ref().map(|html| html.text.clone()))
        .unwrap_or_default();
    let (from, from_email) = display_name(&parsed.from);
    Ok(ReadView {
        id: message.id,
        folder_id: message.folder_id,
        subject: parsed.subject,
        from,
        from_email,
        to: parsed
            .to
            .iter()
            .map(|a| a.email.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        cc: parsed
            .cc
            .iter()
            .map(|a| a.email.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        date: parsed.date.unwrap_or_default(),
        body,
        links: sanitized.map(|html| html.links).unwrap_or_default(),
        attachments: parsed
            .attachments
            .iter()
            .map(|attachment| AttachmentView {
                name: attachment.name.clone(),
                content_type: attachment.content_type.clone(),
                size: attachment.size,
            })
            .collect(),
        unread: !has_flag(&message.flags, "\\Seen"),
        flagged: has_flag(&message.flags, "\\Flagged"),
    })
}

fn update_flag(
    state: &State<'_, AppState>,
    id: i64,
    flag: &str,
    add: bool,
) -> Result<MessageView, String> {
    let store = state.store.lock().map_err(|_| "mail store lock poisoned")?;
    let message = store
        .get_message(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "message not found".to_owned())?;
    let mut flags = message.flags.clone();
    if add {
        if !has_flag(&flags, flag) {
            flags.push(flag.to_owned());
        }
    } else {
        flags.retain(|existing| !existing.eq_ignore_ascii_case(flag));
    }
    store
        .set_flags(id, &flags)
        .map_err(|error| error.to_string())?;
    let updated = store
        .get_message(id)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "message not found".to_owned())?;
    Ok(message_view(&updated))
}

#[tauri::command]
fn set_seen(id: i64, seen: bool, state: State<'_, AppState>) -> Result<MessageView, String> {
    update_flag(&state, id, "\\Seen", seen)
}

#[tauri::command]
fn toggle_flag(id: i64, add: bool, state: State<'_, AppState>) -> Result<MessageView, String> {
    update_flag(&state, id, "\\Flagged", add)
}

#[tauri::command]
fn delete_message(id: i64, state: State<'_, AppState>) -> Result<bool, String> {
    let store = state.store.lock().map_err(|_| "mail store lock poisoned")?;
    store
        .soft_delete_message(id)
        .map_err(|error| error.to_string())
}

fn split_addresses(input: &str) -> Vec<String> {
    input
        .split([',', ';'])
        .map(str::trim)
        .filter(|address| !address.is_empty())
        .map(str::to_owned)
        .collect()
}

#[tauri::command]
fn save_draft(
    to: String,
    cc: String,
    subject: String,
    body: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let store = state.store.lock().map_err(|_| "mail store lock poisoned")?;
    let account = store
        .list_accounts()
        .map_err(|error| error.to_string())?
        .into_iter()
        .next()
        .ok_or_else(|| "Add an account before saving a draft.".to_owned())?;
    let drafts = store
        .ensure_folder(account.id, "Drafts", "drafts")
        .map_err(|error| error.to_string())?;
    let from = if account.display_name.trim().is_empty() {
        account.address.clone()
    } else {
        format!("{} <{}>", account.display_name, account.address)
    };
    let outgoing = OutgoingMessage {
        from,
        to: split_addresses(&to),
        cc: split_addresses(&cc),
        subject,
        date: None,
        message_id: None,
        body_text: body,
        body_html: None,
        attachments: Vec::new(),
    };
    let raw = build_message(&outgoing).map_err(|error| error.to_string())?;
    store
        .import_eml(account.id, drafts, &raw)
        .map_err(|error| error.to_string())?;
    Ok("草稿已保存到草稿箱".to_owned())
}
