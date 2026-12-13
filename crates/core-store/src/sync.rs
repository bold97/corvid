//! IMAP sync into the local store.
//!
//! The first sync fetches the mailbox; later syncs use `UID SEARCH UID <last+1>:*` and persist
//! `UIDVALIDITY`/`UIDNEXT`/`last_uid` per folder. A changed `UIDVALIDITY` triggers a full resync
//! (the store dedups by Message-ID/content hash). Flags are stored for new messages and refreshed
//! for existing messages on every sync (best effort). IDLE watches can run until a stop flag is
//! set (`watch_folder_until`); an `EXPUNGE` event also deletes local rows whose UID the server no
//! longer lists. Batched FETCH comes next. The sync layer lives here, not in `core-mail`, so the
//! protocol crate stays independent of storage.

use std::collections::HashMap;
use std::time::Duration;

use corvid_core_mail::{
    FetchedMessage, FolderListing, IdleEvent, ImapClient, ImapError, Security, parse,
};
use corvid_core_rules::{MessageView, Rule, RuleOutcome, evaluate};

use crate::{Credential, ImapSettings, Store, StoreError};

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("imap: {0}")]
    Imap(#[from] ImapError),
    #[error("store: {0}")]
    Store(#[from] StoreError),
    #[error("configuration: {0}")]
    Config(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncReport {
    pub fetched: usize,
    pub imported: usize,
    pub failed: Vec<(u32, String)>,
    pub resynced: bool,
    pub last_uid: u32,
    pub flags_synced: usize,
    /// Local messages removed because the server no longer has their UID.
    pub expunged: usize,
    /// New messages matched by a rule.
    pub filed: usize,
    /// The sync used a QRESYNC SELECT (incremental changes since the saved mod-sequence).
    pub qresync: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FolderSyncSummary {
    pub folders: usize,
    pub failed_folders: usize,
    pub fetched: usize,
    pub imported: usize,
    pub filed: usize,
    pub failed: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WatchReport {
    pub initial: SyncReport,
    pub updates: Vec<SyncReport>,
    pub events: usize,
    pub timeouts: usize,
}

/// Connect with the saved settings, log in, and sync a mailbox into the store.
pub fn sync_account(
    store: &Store,
    account_id: i64,
    folder_id: i64,
    settings: &ImapSettings,
    password: &str,
    mailbox: &str,
    limit: usize,
) -> Result<SyncReport, SyncError> {
    sync_account_with(
        store,
        account_id,
        folder_id,
        settings,
        &Credential::Password(password.to_owned()),
        mailbox,
        limit,
    )
}

/// Like [`sync_account`], with either a password or an OAuth2 access token.
pub fn sync_account_with(
    store: &Store,
    account_id: i64,
    folder_id: i64,
    settings: &ImapSettings,
    credential: &Credential,
    mailbox: &str,
    limit: usize,
) -> Result<SyncReport, SyncError> {
    let mut client = connect_and_login(settings, credential)?;
    let result = sync_folder(store, &mut client, account_id, folder_id, mailbox, limit);
    let _ = client.logout();
    result
}

/// Add and/or remove flags for one message on the server.
///
/// A fresh connection is used per update; `SELECT` is required before `UID STORE`. The caller
/// updates the local row optimistically and reverts it if this fails.
pub fn update_flags(
    settings: &ImapSettings,
    password: &str,
    mailbox: &str,
    uid: u32,
    add: &[String],
    remove: &[String],
) -> Result<(), SyncError> {
    update_flags_with(
        settings,
        &Credential::Password(password.to_owned()),
        mailbox,
        uid,
        add,
        remove,
    )
}

/// Like [`update_flags`], with either a password or an OAuth2 access token.
pub fn update_flags_with(
    settings: &ImapSettings,
    credential: &Credential,
    mailbox: &str,
    uid: u32,
    add: &[String],
    remove: &[String],
) -> Result<(), SyncError> {
    let mut client = connect_and_login(settings, credential)?;
    let result = (|| -> Result<(), SyncError> {
        client.select(mailbox)?;
        client.store_flags(uid, add, remove)?;
        Ok(())
    })();
    let _ = client.logout();
    result
}

/// List the server's folders and create/update the matching local rows. Message bodies are not
/// fetched here; a per-folder sync does that on demand.
pub fn refresh_folders(
    store: &Store,
    account_id: i64,
    settings: &ImapSettings,
    credential: &Credential,
) -> Result<usize, SyncError> {
    let mut client = connect_and_login(settings, credential)?;
    let result = (|| -> Result<usize, SyncError> {
        let folders = client.list_folders_detailed()?;
        let mut count = 0;
        for folder in folders {
            if folder
                .attributes
                .iter()
                .any(|attribute| attribute.eq_ignore_ascii_case("\\Noselect"))
            {
                continue;
            }
            store.ensure_folder(account_id, &folder.name, role_for_listing(&folder))?;
            count += 1;
        }
        Ok(count)
    })();
    let _ = client.logout();
    result
}

/// Prefer the server's special-use attributes and fall back to the name heuristic.
fn role_for_listing(folder: &FolderListing) -> &'static str {
    for attribute in &folder.attributes {
        let role = match attribute.to_ascii_lowercase().as_str() {
            "\\inbox" => "inbox",
            "\\sent" => "sent",
            "\\drafts" => "drafts",
            "\\trash" => "trash",
            "\\junk" => "junk",
            "\\archive" => "archive",
            "\\all" => "all",
            "\\flagged" => "flagged",
            _ => continue,
        };
        return role;
    }
    role_for_folder(&folder.name)
}

/// Infer a folder role from its name when the server sends no special-use attribute.
fn role_for_folder(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower == "inbox" {
        "inbox"
    } else if lower.contains("sent") {
        "sent"
    } else if lower.contains("draft") {
        "drafts"
    } else if lower.contains("trash") || lower.contains("deleted") {
        "trash"
    } else if lower.contains("junk") || lower.contains("spam") {
        "junk"
    } else if lower.contains("archive") {
        "archive"
    } else {
        "custom"
    }
}

/// Sync every local folder of one account over a single connection. A folder that fails (for
/// example a mailbox removed on the server) is counted and skipped; the rest continue.
pub fn sync_all_folders(
    store: &Store,
    account_id: i64,
    settings: &ImapSettings,
    credential: &Credential,
    limit: usize,
) -> Result<FolderSyncSummary, SyncError> {
    let mut client = connect_and_login(settings, credential)?;
    let result = (|| -> Result<FolderSyncSummary, SyncError> {
        let mut summary = FolderSyncSummary::default();
        for folder in store.list_folders(account_id)? {
            let mailbox = if folder.role == "inbox" {
                "INBOX".to_owned()
            } else {
                folder.name.clone()
            };
            match sync_folder(store, &mut client, account_id, folder.id, &mailbox, limit) {
                Ok(report) => {
                    summary.folders += 1;
                    summary.fetched += report.fetched;
                    summary.imported += report.imported;
                    summary.filed += report.filed;
                    summary.failed += report.failed.len();
                }
                Err(_) => summary.failed_folders += 1,
            }
        }
        Ok(summary)
    })();
    let _ = client.logout();
    result
}

/// Move one message to `destination` on the server. `mailbox` is the selected source mailbox.
pub fn move_message(
    settings: &ImapSettings,
    credential: &Credential,
    mailbox: &str,
    uid: u32,
    destination: &str,
) -> Result<(), SyncError> {
    let mut client = connect_and_login(settings, credential)?;
    let result = (|| -> Result<(), SyncError> {
        client.select(mailbox)?;
        client.move_message(uid, destination)?;
        Ok(())
    })();
    let _ = client.logout();
    result
}

fn connect_and_login(
    settings: &ImapSettings,
    credential: &Credential,
) -> Result<ImapClient, SyncError> {
    let security = match settings.security.as_str() {
        "plaintext" => Security::Plaintext,
        "start_tls" => Security::StartTls,
        "implicit_tls" => Security::ImplicitTls,
        other => {
            return Err(SyncError::Config(format!(
                "unknown IMAP security mode: {other}"
            )));
        }
    };

    let mut client = ImapClient::connect_with(
        &settings.host,
        settings.port,
        security,
        Duration::from_secs(30),
    )?;
    match credential {
        Credential::Password(password) => client.login(&settings.username, password)?,
        Credential::OAuthBearer(token) => client.authenticate_xoauth2(&settings.username, token)?,
    }
    Ok(client)
}

/// Sync `mailbox` into `folder_id`.
///
/// * First sync: `UID SEARCH ALL`.
/// * Later syncs: `UID SEARCH UID <last_uid+1>:*`.
/// * A changed `UIDVALIDITY` clears the local UID cursor and resyncs the mailbox.
/// * With CONDSTORE/QRESYNC, the folder's saved mod-sequence drives an incremental SELECT or
///   `CHANGEDSINCE` flag fetch instead of scanning every message; QRESYNC `VANISHED` removes
///   expunged local rows.
/// * Up to `limit` new messages are fetched per run, oldest first, so the cursor advances without
///   skipping a UID. `limit == 0` fetches nothing.
pub fn sync_folder(
    store: &Store,
    client: &mut ImapClient,
    account_id: i64,
    folder_id: i64,
    mailbox: &str,
    limit: usize,
) -> Result<SyncReport, SyncError> {
    let previous = store.get_folder_sync(folder_id)?;
    let capabilities = client.capability().unwrap_or_default();
    let has = |name: &str| {
        capabilities
            .iter()
            .any(|capability| capability.eq_ignore_ascii_case(name))
    };
    let condstore = has("CONDSTORE") || has("QRESYNC");
    // QRESYNC needs a previous mod-sequence for this UID space. Without one, a CONDSTORE
    // SELECT still records HIGHESTMODSEQ for the next run.
    let qresync_request = if has("QRESYNC") && has("ENABLE") {
        previous.uidvalidity.zip(previous.highest_modseq)
    } else {
        None
    };

    let mut qresync = None;
    let selection = if let Some((uidvalidity, modseq)) = qresync_request {
        match client
            .enable("QRESYNC")
            .and_then(|()| client.select_qresync(mailbox, uidvalidity, modseq))
        {
            Ok(info) => {
                let selection = info.select.clone();
                qresync = Some(info);
                selection
            }
            // A server may advertise QRESYNC but refuse this mailbox; a plain SELECT still works.
            Err(_) => client.select(mailbox)?,
        }
    } else if condstore {
        client.select_condstore(mailbox)?
    } else {
        client.select(mailbox)?
    };

    let resynced = match (previous.uidvalidity, selection.uidvalidity) {
        (Some(previous), Some(current)) => previous != current,
        _ => false,
    };
    let start_uid = if resynced { 0 } else { previous.last_uid };
    let mut report = SyncReport {
        resynced,
        last_uid: start_uid,
        qresync: qresync.is_some(),
        ..SyncReport::default()
    };

    // The QRESYNC SELECT response already lists expunges and flag changes since the saved
    // mod-sequence; no full UID or flag scan is needed.
    if let Some(info) = qresync.as_ref() {
        if !resynced {
            if info.vanished_overflow {
                let present = client.search_all_uids()?;
                report.expunged += store.retain_server_uids(account_id, folder_id, &present)?;
            } else if !info.vanished.is_empty() {
                report.expunged +=
                    store.delete_messages_by_uid(account_id, folder_id, &info.vanished)?;
            }
            for (uid, flags) in &info.flag_updates {
                if store.set_flags_for_uid(account_id, folder_id, *uid, flags)? {
                    report.flags_synced += 1;
                }
            }
        }
    }

    let mut uids = if start_uid == 0 {
        client.search_all_uids()?
    } else {
        client.search_uids_since(start_uid.saturating_add(1))?
    };
    uids.sort_unstable();
    if start_uid > 0 {
        uids.retain(|uid| *uid > start_uid);
    }
    if limit == 0 {
        uids.clear();
    } else if uids.len() > limit {
        // Oldest first: the persisted last_uid then advances without leaving a gap.
        uids.truncate(limit);
    }

    let mut highest = start_uid;
    // Rules are evaluated once per fetched message, so a move cannot trigger another rule.
    let rules = store.list_rules()?;
    let mut rule_folders: HashMap<String, i64> = HashMap::new();

    // Batches of 20 keep one malformed response from stalling a large mailbox; a failed batch
    // falls back to one-by-one fetches so a single bad message does not lose the whole chunk.
    const BATCH_SIZE: usize = 20;
    for chunk in uids.chunks(BATCH_SIZE) {
        report.fetched += chunk.len();
        match client.fetch_messages(chunk) {
            Ok(messages) => {
                for message in messages {
                    import_fetched(
                        store,
                        &rules,
                        &mut rule_folders,
                        account_id,
                        folder_id,
                        message,
                        &mut report,
                        &mut highest,
                    )?;
                }
            }
            Err(_) => {
                for &uid in chunk {
                    match client.fetch_message(uid) {
                        Ok(message) => import_fetched(
                            store,
                            &rules,
                            &mut rule_folders,
                            account_id,
                            folder_id,
                            message,
                            &mut report,
                            &mut highest,
                        )?,
                        Err(error) => report.failed.push((uid, error.to_string())),
                    }
                }
            }
        }
    }

    // QRESYNC already delivered flag changes in the SELECT response. Otherwise, with CONDSTORE,
    // fetch only changes after the saved mod-sequence; fall back to a full flags fetch. Best
    // effort: a server that refuses the flags-only FETCH must not fail the sync after the bodies
    // were stored.
    let qresync_refreshed_flags = qresync.is_some() && !resynced;
    if !qresync_refreshed_flags {
        let changed = if condstore && !resynced {
            previous
                .highest_modseq
                .and_then(|modseq| client.fetch_flags_changed_since(modseq).ok())
        } else {
            None
        };
        if let Some(updates) = changed.or_else(|| client.fetch_flags_since(1).ok()) {
            for (uid, flags) in updates {
                if store.set_flags_for_uid(account_id, folder_id, uid, &flags)? {
                    report.flags_synced += 1;
                }
            }
        }
    }

    report.last_uid = highest;
    // A failed fetch leaves the cursor at the start so the next sync retries it; successful
    // messages are deduplicated when they are fetched again.
    let persisted_last_uid = if report.failed.is_empty() {
        highest
    } else {
        start_uid
    };
    // Keep the newest mod-sequence for this UID space; a UIDVALIDITY reset discards the old one.
    let highest_modseq = match (selection.highest_modseq, previous.highest_modseq) {
        (Some(current), Some(previous)) if !resynced => Some(current.max(previous)),
        (Some(current), _) => Some(current),
        (None, Some(previous)) if !resynced => Some(previous),
        _ => None,
    };
    store.set_folder_sync(
        folder_id,
        selection.uidvalidity,
        selection.uidnext,
        persisted_last_uid,
        highest_modseq,
    )?;
    Ok(report)
}

/// Initial sync, then wait for IDLE events and sync again after each one.
///
/// `max_events` bounds both the number of IDLE events and consecutive timeouts, so a caller can
/// run this in a background worker without an unbounded loop. Expunges currently trigger a
/// resync but do not delete local messages; that is a later milestone.
pub fn watch_folder(
    store: &Store,
    client: &mut ImapClient,
    account_id: i64,
    folder_id: i64,
    mailbox: &str,
    limit: usize,
    max_events: usize,
) -> Result<WatchReport, SyncError> {
    watch_folder_until(
        store,
        client,
        account_id,
        folder_id,
        mailbox,
        limit,
        Some(max_events),
        &|| false,
        &mut |_| {},
    )
}

/// Initial sync, then IDLE until `should_stop` returns true (or `max_events` is reached).
///
/// The stop flag is polled about once a second by the IMAP client, so a UI can end a long-lived
/// watch promptly without waiting for the next server event. `on_update` runs once after the
/// initial sync and after every event's sync, carrying the accumulated report for progress UI.
/// Pass `max_events: None` for a watch that runs until stopped.
#[allow(clippy::too_many_arguments)]
pub fn watch_folder_until(
    store: &Store,
    client: &mut ImapClient,
    account_id: i64,
    folder_id: i64,
    mailbox: &str,
    limit: usize,
    max_events: Option<usize>,
    should_stop: &dyn Fn() -> bool,
    on_update: &mut dyn FnMut(&WatchReport),
) -> Result<WatchReport, SyncError> {
    let initial = sync_folder(store, client, account_id, folder_id, mailbox, limit)?;
    let mut report = WatchReport {
        initial,
        ..WatchReport::default()
    };
    on_update(&report);

    while !should_stop() {
        if max_events.is_some_and(|max| report.events >= max || report.timeouts >= max) {
            break;
        }
        match client.idle_until(should_stop)? {
            IdleEvent::Cancelled => break,
            IdleEvent::Expunge(_) => {
                report.events += 1;
                let mut update = sync_folder(store, client, account_id, folder_id, mailbox, limit)?;
                // A resynced UID space makes the local UIDs meaningless; failed fetches mean the
                // local folder is incomplete. Prune only when both are clean.
                if !update.resynced && update.failed.is_empty() {
                    let present = client.search_all_uids()?;
                    update.expunged = store.retain_server_uids(account_id, folder_id, &present)?;
                }
                report.updates.push(update);
                on_update(&report);
            }
            IdleEvent::Exists(_) | IdleEvent::Fetch | IdleEvent::Other(_) => {
                report.events += 1;
                report.updates.push(sync_folder(
                    store, client, account_id, folder_id, mailbox, limit,
                )?);
                on_update(&report);
            }
            IdleEvent::Timeout => {
                report.timeouts += 1;
            }
        }
    }

    Ok(report)
}

/// Connect, log in, run `watch_folder`, and log out.
// The public signature mirrors the sync settings; grouping these into a struct is a later
// refactor, not a behavior change.
#[allow(clippy::too_many_arguments)]
pub fn watch_account(
    store: &Store,
    account_id: i64,
    folder_id: i64,
    settings: &ImapSettings,
    password: &str,
    mailbox: &str,
    limit: usize,
    max_events: usize,
) -> Result<WatchReport, SyncError> {
    watch_account_until(
        store,
        account_id,
        folder_id,
        settings,
        password,
        mailbox,
        limit,
        Some(max_events),
        &|| false,
        &mut |_| {},
    )
}

/// Connect, log in, run [`watch_folder_until`], and log out.
///
/// `max_events: None` keeps the watch running until `should_stop` returns true. `on_update` is
/// called from the watch thread, so it must be cheap and non-blocking (send progress to a
/// channel rather than touching the UI directly).
#[allow(clippy::too_many_arguments)]
pub fn watch_account_until(
    store: &Store,
    account_id: i64,
    folder_id: i64,
    settings: &ImapSettings,
    password: &str,
    mailbox: &str,
    limit: usize,
    max_events: Option<usize>,
    should_stop: &dyn Fn() -> bool,
    on_update: &mut dyn FnMut(&WatchReport),
) -> Result<WatchReport, SyncError> {
    watch_account_until_with(
        store,
        account_id,
        folder_id,
        settings,
        &Credential::Password(password.to_owned()),
        mailbox,
        limit,
        max_events,
        should_stop,
        on_update,
    )
}

/// Like [`watch_account_until`], with either a password or an OAuth2 access token.
#[allow(clippy::too_many_arguments)]
pub fn watch_account_until_with(
    store: &Store,
    account_id: i64,
    folder_id: i64,
    settings: &ImapSettings,
    credential: &Credential,
    mailbox: &str,
    limit: usize,
    max_events: Option<usize>,
    should_stop: &dyn Fn() -> bool,
    on_update: &mut dyn FnMut(&WatchReport),
) -> Result<WatchReport, SyncError> {
    let mut client = connect_and_login(settings, credential)?;
    let result = watch_folder_until(
        store,
        &mut client,
        account_id,
        folder_id,
        mailbox,
        limit,
        max_events,
        should_stop,
        on_update,
    );
    let _ = client.logout();
    result
}

/// Apply rules and store one fetched message. Import failures are recorded per UID; store or
/// rule-folder errors on the shared path are returned.
#[allow(clippy::too_many_arguments)]
fn import_fetched(
    store: &Store,
    rules: &[Rule],
    rule_folders: &mut HashMap<String, i64>,
    account_id: i64,
    folder_id: i64,
    message: FetchedMessage,
    report: &mut SyncReport,
    highest: &mut u32,
) -> Result<(), SyncError> {
    let uid = message.uid;
    *highest = (*highest).max(uid);
    let outcome = parse(&message.raw)
        .map(|parsed| {
            evaluate(
                rules,
                &MessageView {
                    account_id,
                    from: &parsed.from,
                    to: &parsed.to,
                    cc: &parsed.cc,
                    subject: &parsed.subject,
                },
            )
        })
        .unwrap_or_else(|_| RuleOutcome::default());
    let target_folder = match &outcome.move_to {
        Some(name) => match rule_folders.get(name) {
            Some(id) => *id,
            None => {
                let id = store.ensure_folder(account_id, name, "custom")?;
                rule_folders.insert(name.clone(), id);
                id
            }
        },
        None => folder_id,
    };
    match store.import_eml_with_uid(account_id, target_folder, Some(uid), &message.raw) {
        Ok(id) => {
            let mut flags = message.flags.clone();
            if outcome.mark_seen && !has_flag(&flags, "\\Seen") {
                flags.push("\\Seen".to_owned());
            }
            if outcome.mark_flagged && !has_flag(&flags, "\\Flagged") {
                flags.push("\\Flagged".to_owned());
            }
            store.set_flags(id, &flags)?;
            if outcome.matched_rule.is_some() {
                report.filed += 1;
            }
            report.imported += 1;
        }
        Err(error) => report.failed.push((uid, error.to_string())),
    }
    Ok(())
}

fn has_flag(flags: &[String], flag: &str) -> bool {
    flags
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(flag))
}
