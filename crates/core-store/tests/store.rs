use std::fs;
use std::path::PathBuf;

use corvid_core_rules::RuleField;
use corvid_core_store::Store;
use tempfile::tempdir;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/lab/fixtures")
        .join(name);
    fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn open_temp_store() -> (tempfile::TempDir, Store) {
    let dir = tempdir().expect("temp dir");
    let store =
        Store::open(dir.path().join("mail.db"), dir.path().join("eml")).expect("open store");
    (dir, store)
}

#[test]
fn imports_and_reads_a_message() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");

    let id = store
        .import_eml(account, inbox, &fixture("plain.eml"))
        .expect("import");
    let message = store.get_message(id).expect("get").expect("message");
    assert_eq!(message.subject, "Plain hello");
    assert_eq!(message.from[0].email, "alice@example.test");
    assert!(message.search_text.contains("Hello, Bob."));

    let list = store.list_messages(inbox, 10).expect("list");
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, id);
}

#[test]
fn duplicate_message_id_is_not_imported_twice() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");

    let first = store
        .import_eml(account, inbox, &fixture("plain.eml"))
        .expect("first");
    let second = store
        .import_eml(account, inbox, &fixture("plain.eml"))
        .expect("second");
    assert_eq!(first, second);
    assert_eq!(store.list_messages(inbox, 10).expect("list").len(), 1);
}

#[test]
fn deduplicates_within_a_folder_but_not_across_folders() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("inbox");
    let archive = store
        .add_folder(account, "Archive", "archive")
        .expect("archive");

    let first = store
        .import_eml(account, inbox, &fixture("plain.eml"))
        .expect("first");
    let duplicate = store
        .import_eml(account, inbox, &fixture("plain.eml"))
        .expect("duplicate");
    let filed_elsewhere = store
        .import_eml(account, archive, &fixture("plain.eml"))
        .expect("archive copy");

    assert_eq!(first, duplicate);
    assert_ne!(first, filed_elsewhere);
    assert_eq!(store.list_messages(inbox, 10).expect("inbox").len(), 1);
    assert_eq!(store.list_messages(archive, 10).expect("archive").len(), 1);
}

#[test]
fn identical_bytes_without_a_message_id_are_deduplicated() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");
    let raw = b"From: x@example.test\nTo: y@example.test\nSubject: no id\n\nbody\n";

    let first = store.import_eml(account, inbox, raw).expect("first");
    let second = store.import_eml(account, inbox, raw).expect("second");
    assert_eq!(first, second);
    assert_eq!(store.list_messages(inbox, 10).expect("list").len(), 1);
}

#[test]
fn atomic_write_replaces_and_keeps_the_dir_clean() {
    let (_dir, store) = open_temp_store();
    let first = store.put_eml_atomic("note.eml", b"one").expect("first");
    assert_eq!(fs::read(&first).expect("read first"), b"one");

    let second = store.put_eml_atomic("note.eml", b"two").expect("second");
    assert_eq!(first, second);
    assert_eq!(fs::read(&second).expect("read second"), b"two");

    let files: Vec<_> = fs::read_dir(store.eml_dir())
        .expect("read eml dir")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    assert_eq!(files.len(), 1, "no temporary file may be left behind");
}

#[test]
fn sanitizes_traversal_in_eml_names() {
    let (_dir, store) = open_temp_store();
    let path = store.put_eml_atomic("../../evil.eml", b"x").expect("put");
    assert_eq!(
        path.file_name().and_then(|name| name.to_str()),
        Some("evil.eml")
    );
    assert!(path.starts_with(store.eml_dir()));
}

#[test]
fn lists_accounts_folders_and_loads_eml() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");
    let id = store
        .import_eml(account, inbox, &fixture("plain.eml"))
        .expect("import");

    let accounts = store.list_accounts().expect("accounts");
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0].address, "me@example.test");

    let folders = store.list_folders(account).expect("folders");
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].name, "Inbox");

    let all = store.list_all_folders().expect("all folders");
    assert_eq!(all.len(), 1);

    let message = store.get_message(id).expect("get").expect("message");
    let raw = store.load_eml(&message).expect("load eml");
    assert!(raw.starts_with(b"From: Alice"));
}

#[test]
fn ensure_folder_is_idempotent() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let first = store
        .ensure_folder(account, "Drafts", "drafts")
        .expect("first");
    let second = store
        .ensure_folder(account, "Drafts", "drafts")
        .expect("second");
    assert_eq!(first, second);
    assert_eq!(store.list_folders(account).expect("folders").len(), 1);
}

#[test]
fn stores_imap_settings_and_finds_account_by_address() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");

    let found = store
        .find_account_by_address("me@example.test")
        .expect("find")
        .expect("account");
    assert_eq!(found.id, account);
    assert!(
        store
            .find_account_by_address("missing@example.test")
            .expect("find")
            .is_none()
    );

    store
        .set_imap_settings(
            account,
            "imap.example.test",
            993,
            "implicit_tls",
            "me@example.test",
        )
        .expect("set");
    let settings = store
        .get_imap_settings(account)
        .expect("get")
        .expect("settings");
    assert_eq!(settings.host, "imap.example.test");
    assert_eq!(settings.port, 993);
    assert_eq!(settings.security, "implicit_tls");
    assert_eq!(settings.username, "me@example.test");

    store
        .set_imap_settings(
            account,
            "imap2.example.test",
            143,
            "start_tls",
            "me2@example.test",
        )
        .expect("update");
    let updated = store
        .get_imap_settings(account)
        .expect("get")
        .expect("settings");
    assert_eq!(updated.host, "imap2.example.test");
    assert_eq!(updated.port, 143);
}

#[test]
fn migration_adds_smtp_columns_without_losing_accounts() {
    let dir = tempdir().expect("temp dir");
    let db_path = dir.path().join("mail.db");
    {
        let conn = rusqlite::Connection::open(&db_path).expect("sqlite");
        conn.execute_batch(
            "CREATE TABLE account_settings (
                 account_id INTEGER PRIMARY KEY,
                 imap_host TEXT NOT NULL,
                 imap_port INTEGER NOT NULL,
                 imap_security TEXT NOT NULL,
                 imap_username TEXT NOT NULL
             );
             INSERT INTO account_settings
                 VALUES (1, 'imap.example.test', 993, 'implicit_tls', 'me@example.test');",
        )
        .expect("old schema");
    }

    let store =
        Store::open(&db_path, dir.path().join("eml")).expect("open migrates the old database");
    let imap = store
        .get_imap_settings(1)
        .expect("imap")
        .expect("existing imap settings");
    assert_eq!(imap.host, "imap.example.test");
    assert!(store.get_smtp_settings(1).expect("smtp").is_none());
    assert_eq!(store.get_signature(1).expect("signature"), "");
    assert_eq!(store.get_auth_kind(1).expect("auth kind"), "password");
    assert!(store.get_oauth_settings(1).expect("oauth").is_none());

    store
        .set_smtp_settings(
            1,
            "smtp.example.test",
            465,
            "implicit_tls",
            "me@example.test",
        )
        .expect("set smtp after migration");
    assert_eq!(
        store.get_smtp_settings(1).expect("get").expect("smtp").host,
        "smtp.example.test"
    );
}

#[test]
fn stores_smtp_settings_after_imap_settings() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");

    let error = store
        .set_smtp_settings(
            account,
            "smtp.example.test",
            587,
            "start_tls",
            "me@example.test",
        )
        .expect_err("SMTP needs an existing account_settings row");
    assert!(error.to_string().contains("IMAP"));

    store
        .set_imap_settings(
            account,
            "imap.example.test",
            993,
            "implicit_tls",
            "me@example.test",
        )
        .expect("set imap");
    store
        .set_smtp_settings(
            account,
            "smtp.example.test",
            587,
            "start_tls",
            "me@example.test",
        )
        .expect("set smtp");
    let settings = store
        .get_smtp_settings(account)
        .expect("get")
        .expect("smtp settings");
    assert_eq!(settings.host, "smtp.example.test");
    assert_eq!(settings.port, 587);
    assert_eq!(settings.security, "start_tls");
    assert_eq!(settings.username, "me@example.test");

    // An empty host clears the configuration (the dialog allows adding SMTP later).
    store
        .set_smtp_settings(account, "", 0, "start_tls", "")
        .expect("clear");
    assert!(store.get_smtp_settings(account).expect("get").is_none());

    assert_eq!(store.get_signature(account).expect("signature"), "");
    let signature = "Corvid\n-- \nme@example.test";
    store
        .set_signature(account, signature)
        .expect("set signature");
    assert_eq!(store.get_signature(account).expect("signature"), signature);
}

#[test]
fn stores_auth_kind_and_oauth_settings() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    assert_eq!(store.get_auth_kind(account).expect("kind"), "password");
    assert!(store.get_oauth_settings(account).expect("oauth").is_none());
    assert!(store.set_auth_kind(account, "oauth2").is_err());

    store
        .set_imap_settings(
            account,
            "imap.example.test",
            993,
            "implicit_tls",
            "me@example.test",
        )
        .expect("imap");
    store.set_auth_kind(account, "oauth2").expect("kind");
    assert_eq!(store.get_auth_kind(account).expect("kind"), "oauth2");
    assert!(store.set_auth_kind(account, "magic").is_err());

    store
        .set_oauth_settings(
            account,
            "https://oauth.example.test/authorize",
            "https://oauth.example.test/token",
            "https://oauth.example.test/revoke",
            "client-1",
            "https://mail.example.test/scope",
        )
        .expect("oauth");
    let oauth = store
        .get_oauth_settings(account)
        .expect("oauth")
        .expect("set");
    assert_eq!(oauth.auth_endpoint, "https://oauth.example.test/authorize");
    assert_eq!(oauth.token_endpoint, "https://oauth.example.test/token");
    assert_eq!(
        oauth.revocation_endpoint,
        "https://oauth.example.test/revoke"
    );
    assert_eq!(oauth.client_id, "client-1");
    assert_eq!(oauth.scope, "https://mail.example.test/scope");

    store
        .set_oauth_settings(account, "", "", "", "", "")
        .expect("clear");
    assert!(store.get_oauth_settings(account).expect("oauth").is_none());
}

#[test]
fn tracks_folder_sync_and_message_flags() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");

    let id = store
        .import_eml_with_uid(account, inbox, Some(42), &fixture("plain.eml"))
        .expect("import");
    let message = store.get_message(id).expect("get").expect("message");
    assert_eq!(message.uid, Some(42));

    store
        .set_flags(id, &["\\Seen".to_owned(), "\\Flagged".to_owned()])
        .expect("flags");
    let updated = store.get_message(id).expect("get").expect("message");
    assert_eq!(
        updated.flags,
        vec!["\\Seen".to_owned(), "\\Flagged".to_owned()]
    );

    assert!(
        store
            .set_flags_for_uid(account, inbox, 42, &["\\Seen".to_owned()])
            .expect("flags by uid")
    );
    let by_uid = store.get_message(id).expect("get").expect("message");
    assert_eq!(by_uid.flags, vec!["\\Seen".to_owned()]);

    let default_sync = store.get_folder_sync(inbox).expect("default sync");
    assert_eq!(default_sync.last_uid, 0);
    assert!(default_sync.uidvalidity.is_none());

    store
        .set_folder_sync(inbox, Some(7), Some(43), 42, Some(99))
        .expect("set sync");
    let sync = store.get_folder_sync(inbox).expect("sync");
    assert_eq!(sync.uidvalidity, Some(7));
    assert_eq!(sync.uidnext, Some(43));
    assert_eq!(sync.last_uid, 42);
    assert_eq!(sync.highest_modseq, Some(99));
    assert!(sync.last_sync_at.is_some());
}

#[test]
fn searches_subjects_and_bodies_with_fts_and_like() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");
    for fixture_name in ["plain.eml", "html.eml", "gbk.eml"] {
        store
            .import_eml(account, inbox, &fixture(fixture_name))
            .expect("import");
    }

    let hello = store.search_messages("hello", 10).expect("search hello");
    assert_eq!(hello.len(), 2);
    assert!(
        hello
            .iter()
            .all(|message| message.subject.to_lowercase().contains("hello"))
    );

    // CJK text uses the trigram index when the phrase has at least three characters.
    let chinese = store
        .search_messages("你好，世界", 10)
        .expect("search chinese");
    assert_eq!(chinese.len(), 1);
    assert_eq!(chinese[0].subject, "你好，世界");

    // Two characters fall back to LIKE.
    let short = store.search_messages("世界", 10).expect("search short");
    assert_eq!(short.len(), 1);
    assert_eq!(short[0].subject, "你好，世界");

    // FTS/LIKE syntax is treated as literal text, never as a query error.
    assert!(
        store
            .search_messages("\"hello", 10)
            .expect("quote")
            .is_empty()
    );
    assert!(store.search_messages("***", 10).expect("stars").is_empty());
    assert!(store.search_messages("%", 10).expect("percent").is_empty());
    assert!(store.search_messages("   ", 10).expect("blank").is_empty());
}

#[test]
fn pruning_messages_also_updates_the_search_index() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");
    store
        .import_eml_with_uid(account, inbox, Some(1), &fixture("plain.eml"))
        .expect("uid 1");
    store
        .import_eml_with_uid(account, inbox, Some(2), &fixture("html.eml"))
        .expect("uid 2");

    assert_eq!(
        store
            .search_messages("Plain hello", 10)
            .expect("before")
            .len(),
        1
    );
    store
        .retain_server_uids(account, inbox, &[2])
        .expect("prune");
    assert!(
        store
            .search_messages("Plain hello", 10)
            .expect("after")
            .is_empty()
    );
    assert_eq!(
        store.search_messages("HTML hello", 10).expect("kept").len(),
        1
    );
}

#[test]
fn accounts_isolate_folders_and_messages() {
    let (_dir, store) = open_temp_store();
    let first = store.add_account("one@example.test", "One").expect("first");
    let second = store
        .add_account("two@example.test", "Two")
        .expect("second");
    let first_inbox = store
        .add_folder(first, "Inbox", "inbox")
        .expect("first inbox");
    let second_inbox = store
        .add_folder(second, "Inbox", "inbox")
        .expect("second inbox");

    let first_message = store
        .import_eml(first, first_inbox, &fixture("plain.eml"))
        .expect("first message");
    let second_message = store
        .import_eml(second, second_inbox, &fixture("plain.eml"))
        .expect("second message");
    assert_ne!(first_message, second_message);

    assert_eq!(store.list_accounts().expect("accounts").len(), 2);
    assert_eq!(store.list_folders(first).expect("first folders").len(), 1);
    assert_eq!(store.list_folders(second).expect("second folders").len(), 1);
    assert_eq!(
        store.list_messages(first_inbox, 10).expect("first").len(),
        1
    );
    assert_eq!(
        store.list_messages(second_inbox, 10).expect("second").len(),
        1
    );
    assert_eq!(
        store
            .get_message(first_message)
            .expect("get")
            .expect("message")
            .account_id,
        first
    );
}

#[test]
fn update_account_changes_identity_and_keeps_messages() {
    let (_dir, store) = open_temp_store();
    let account = store
        .add_account("old@example.test", "Old")
        .expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");
    let message = store
        .import_eml(account, inbox, &fixture("plain.eml"))
        .expect("message");

    assert!(
        store
            .update_account(account, "new@example.test", "New Name")
            .expect("update")
    );
    let account_row = store
        .list_accounts()
        .expect("accounts")
        .into_iter()
        .next()
        .expect("account");
    assert_eq!(account_row.address, "new@example.test");
    assert_eq!(account_row.display_name, "New Name");
    assert_eq!(
        store
            .get_message(message)
            .expect("get")
            .expect("message")
            .account_id,
        account
    );
    assert!(
        !store
            .update_account(account + 100, "missing@example.test", "Missing")
            .expect("missing update")
    );
}

#[test]
fn soft_delete_hides_a_message_until_restored_or_purged() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");
    let id = store
        .import_eml(account, inbox, &fixture("plain.eml"))
        .expect("import");

    assert!(store.soft_delete_message(id).expect("soft delete"));
    assert!(!store.soft_delete_message(id).expect("already deleted"));
    assert!(store.list_messages(inbox, 10).expect("list").is_empty());
    assert!(
        store
            .search_messages("Plain hello", 10)
            .expect("search")
            .is_empty()
    );

    assert!(store.restore_message(id).expect("restore"));
    assert_eq!(store.list_messages(inbox, 10).expect("list").len(), 1);
    assert_eq!(
        store
            .search_messages("Plain hello", 10)
            .expect("search")
            .len(),
        1
    );

    store.soft_delete_message(id).expect("delete again");
    assert_eq!(
        store.purge_deleted_messages(Some(account)).expect("purge"),
        1
    );
    assert!(store.list_messages(inbox, 10).expect("list").is_empty());
    assert!(
        store
            .search_messages("Plain hello", 10)
            .expect("search")
            .is_empty()
    );
}

#[test]
fn deleting_a_message_removes_it_and_its_search_entry() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");
    let id = store
        .import_eml(account, inbox, &fixture("plain.eml"))
        .expect("import");

    assert_eq!(
        store
            .search_messages("Plain hello", 10)
            .expect("search")
            .len(),
        1
    );
    assert!(store.delete_message(id).expect("delete"));
    assert!(!store.delete_message(id).expect("delete again"));
    assert!(store.list_messages(inbox, 10).expect("list").is_empty());
    assert!(
        store
            .search_messages("Plain hello", 10)
            .expect("search")
            .is_empty(),
        "the FTS trigger must drop the deleted row"
    );
}

#[test]
fn retaining_server_uids_keeps_messages_without_a_uid() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");

    let gone = store
        .import_eml_with_uid(account, inbox, Some(1), &fixture("plain.eml"))
        .expect("uid 1");
    let kept = store
        .import_eml_with_uid(account, inbox, Some(2), &fixture("html.eml"))
        .expect("uid 2");
    let draft = store
        .import_eml(account, inbox, &fixture("attachment.eml"))
        .expect("local draft");

    let removed = store
        .retain_server_uids(account, inbox, &[2])
        .expect("prune");
    assert_eq!(removed, 1);

    let ids: Vec<i64> = store
        .list_messages(inbox, 10)
        .expect("list")
        .into_iter()
        .map(|message| message.id)
        .collect();
    assert!(!ids.contains(&gone));
    assert!(ids.contains(&kept));
    assert!(ids.contains(&draft), "a message without a UID must survive");
}

#[test]
fn stores_toggles_and_deletes_rules() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let first = store
        .add_rule(
            Some(account),
            RuleField::Subject,
            "invoice",
            Some("Work"),
            true,
            false,
        )
        .expect("first rule");
    store
        .add_rule(
            None,
            RuleField::From,
            "boss@example.test",
            None,
            false,
            true,
        )
        .expect("second rule");

    let rules = store.list_rules().expect("list");
    assert_eq!(rules.len(), 2);
    assert_eq!(rules[0].id, first);
    assert_eq!(rules[0].field, RuleField::Subject);
    assert_eq!(rules[0].move_to.as_deref(), Some("Work"));
    assert!(rules[0].mark_seen);
    assert_eq!(rules[1].account_id, None);
    assert!(rules[1].mark_flagged);

    assert!(store.set_rule_enabled(first, false).expect("disable"));
    assert!(!store.list_rules().expect("list")[0].enabled);

    assert!(store.delete_rule(first).expect("delete"));
    assert!(!store.delete_rule(first).expect("delete again"));
    let rules = store.list_rules().expect("list");
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].field, RuleField::From);
}

#[test]
fn imports_a_folder_of_fixtures() {
    let (_dir, store) = open_temp_store();
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tools/lab/fixtures");

    let report = store
        .import_folder(account, inbox, &fixtures)
        .expect("import folder");
    assert!(report.failed.is_empty(), "failed: {:?}", report.failed);
    assert_eq!(report.imported, 8);
    assert_eq!(store.list_messages(inbox, 100).expect("list").len(), 8);
}

#[test]
fn removing_an_account_deletes_its_mail_and_keeps_shared_eml_files() {
    let (_dir, store) = open_temp_store();
    let first = store.add_account("one@example.test", "One").expect("first");
    let second = store
        .add_account("two@example.test", "Two")
        .expect("second");
    let first_inbox = store
        .add_folder(first, "Inbox", "inbox")
        .expect("first inbox");
    let second_inbox = store
        .add_folder(second, "Inbox", "inbox")
        .expect("second inbox");

    let first_message = store
        .import_eml(first, first_inbox, &fixture("plain.eml"))
        .expect("first message");
    let second_message = store
        .import_eml(second, second_inbox, &fixture("plain.eml"))
        .expect("second message");
    let first_path = store
        .get_message(first_message)
        .expect("get first")
        .expect("first row")
        .eml_path;
    let second_path = store
        .get_message(second_message)
        .expect("get second")
        .expect("second row")
        .eml_path;
    assert_eq!(first_path, second_path, "EML files are content-addressed");
    assert!(std::path::Path::new(&first_path).exists());

    let removal = store.remove_account(first).expect("remove first");
    assert_eq!(removal.messages, 1);
    assert_eq!(
        removal.files_removed, 0,
        "the file is shared with the second account"
    );
    assert_eq!(removal.files_failed, 0);
    assert!(
        store
            .get_message(first_message)
            .expect("get removed")
            .is_none()
    );
    assert!(
        store
            .list_accounts()
            .expect("accounts")
            .iter()
            .all(|a| a.id != first)
    );
    assert!(
        std::path::Path::new(&first_path).exists(),
        "a shared EML file must survive"
    );

    let removal = store.remove_account(second).expect("remove second");
    assert_eq!(removal.messages, 1);
    assert_eq!(removal.files_removed, 1);
    assert_eq!(removal.files_failed, 0);
    assert!(store.list_accounts().expect("accounts").is_empty());
    assert!(store.list_folders(second).expect("folders").is_empty());
    assert!(
        !std::path::Path::new(&first_path).exists(),
        "the last reference removes the EML file"
    );
}

#[test]
fn removing_a_missing_account_is_a_no_op() {
    let (_dir, store) = open_temp_store();
    let removal = store.remove_account(42).expect("remove missing account");
    assert_eq!(removal, corvid_core_store::AccountRemoval::default());
    assert!(store.list_accounts().expect("accounts").is_empty());
}
