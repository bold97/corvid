//! Real IMAP lab test. Run only when the local Dovecot lab is up:
//!
//!   tools/lab/start-dovecot.sh
//!   cargo test -p corvid-core-store --test lab_imap -- --ignored
//!
//! It syncs one seeded message from Dovecot over loopback plaintext, lists folders, sets
//! `\Seen` through `UID STORE`, and checks that the next sync sees the flag without refetching
//! the body. Dovecot advertises CONDSTORE/QRESYNC, so the second sync also exercises the
//! mod-sequence path. Ignored by default so CI without the lab stays green.

use corvid_core_store::sync::{refresh_folders, sync_account, update_flags};
use corvid_core_store::{Credential, Store};
use tempfile::tempdir;

#[test]
#[ignore = "needs the local Dovecot lab (127.0.0.1:1143)"]
fn syncs_flags_and_lists_folders_on_real_dovecot() {
    let dir = tempdir().expect("temp dir");
    let store = Store::open(dir.path().join("mail.db"), dir.path().join("eml")).expect("store");
    let account = store
        .add_account("test@example.test", "Test")
        .expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");
    store
        .set_imap_settings(account, "127.0.0.1", 1143, "plaintext", "test@example.test")
        .expect("settings");
    let settings = store
        .get_imap_settings(account)
        .expect("get settings")
        .expect("settings");

    let folders = refresh_folders(
        &store,
        account,
        &settings,
        &Credential::Password("secret".to_owned()),
    )
    .expect("list folders");
    assert!(folders >= 1, "Dovecot should list at least INBOX");

    let report =
        sync_account(&store, account, inbox, &settings, "secret", "INBOX", 100).expect("sync");
    assert_eq!(report.imported, 1, "seed the lab maildir with one message");
    assert!(
        store
            .get_folder_sync(inbox)
            .expect("state")
            .highest_modseq
            .is_some(),
        "Dovecot should report HIGHESTMODSEQ for the CONDSTORE path"
    );
    let mut messages = store.list_messages(inbox, 10).expect("list");
    let message = messages.remove(0);
    assert_eq!(message.subject, "Plain hello");
    let uid = u32::try_from(message.uid.expect("uid")).expect("uid range");

    update_flags(
        &settings,
        "secret",
        "INBOX",
        uid,
        &["\\Seen".to_owned()],
        &[],
    )
    .expect("store flags");

    let report =
        sync_account(&store, account, inbox, &settings, "secret", "INBOX", 100).expect("resync");
    assert_eq!(report.fetched, 0, "the message was already fetched");
    assert!(report.qresync, "Dovecot should accept the QRESYNC SELECT");
    let updated = store
        .get_message(message.id)
        .expect("get")
        .expect("message");
    assert!(
        updated
            .flags
            .iter()
            .any(|flag| flag.eq_ignore_ascii_case("\\Seen")),
        "expected \\Seen, got {:?}",
        updated.flags
    );
}
