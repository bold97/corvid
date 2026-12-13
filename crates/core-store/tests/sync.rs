use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use corvid_core_rules::RuleField;
use corvid_core_store::sync::{
    move_message, refresh_folders, sync_account, sync_all_folders, update_flags, update_flags_with,
    watch_account, watch_account_until,
};
use corvid_core_store::{Credential, Store};
use tempfile::tempdir;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/lab/fixtures")
        .join(name);
    fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn search_uids(messages: &[(u32, Vec<u8>)], command: &str) -> Vec<u32> {
    let tokens: Vec<&str> = command.split_whitespace().collect();
    if tokens.get(2) == Some(&"ALL") {
        return messages.iter().map(|(uid, _)| *uid).collect();
    }
    if tokens.get(2) == Some(&"UID") {
        if let Some(start) = tokens
            .get(3)
            .and_then(|range| range.split(':').next())
            .and_then(|value| value.parse::<u32>().ok())
        {
            return messages
                .iter()
                .map(|(uid, _)| *uid)
                .filter(|uid| *uid >= start)
                .collect();
        }
    }
    Vec::new()
}

/// UIDs from a `UID FETCH 1,2,...` command.
fn fetch_uids(command: &str) -> Vec<u32> {
    command
        .split_whitespace()
        .nth(2)
        .map(|set| {
            set.split(',')
                .filter_map(|uid| uid.parse::<u32>().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn start_imap_lab(
    messages: Vec<(u32, Vec<u8>)>,
    uidvalidity: u32,
) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let count = messages.len();
        let uidnext = messages.iter().map(|(uid, _)| *uid).max().unwrap_or(0) + 1;
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer
            .write_all(b"* OK fake IMAP ready\r\n")
            .expect("greeting");

        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let Some((tag, command)) = line.split_once(' ') else {
                continue;
            };
            let upper = command.to_ascii_uppercase();

            if upper.starts_with("SELECT") {
                writer
                    .write_all(
                        format!(
                            "* {count} EXISTS\r\n* OK [UIDVALIDITY {uidvalidity}] UIDs valid\r\n* OK [UIDNEXT {uidnext}] next\r\n{tag} OK [READ-WRITE] selected\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("select");
            } else if upper.starts_with("UID SEARCH") {
                let uids = search_uids(&messages, command);
                let list = uids
                    .iter()
                    .map(|uid| uid.to_string())
                    .collect::<Vec<_>>()
                    .join(" ");
                writer
                    .write_all(format!("* SEARCH {list}\r\n{tag} OK done\r\n").as_bytes())
                    .expect("search");
            } else if upper.starts_with("UID FETCH")
                && upper.contains("FLAGS")
                && !upper.contains("BODY")
            {
                let mut response = String::new();
                for (index, (uid, _)) in messages.iter().enumerate() {
                    response.push_str(&format!(
                        "* {} FETCH (UID {} FLAGS (\\Seen))\r\n",
                        index + 1,
                        uid
                    ));
                }
                response.push_str(&format!("{tag} OK done\r\n"));
                writer
                    .write_all(response.as_bytes())
                    .expect("flags response");
            } else if upper.starts_with("UID FETCH") {
                for uid in fetch_uids(command) {
                    let body = messages
                        .iter()
                        .find(|(message_uid, _)| *message_uid == uid)
                        .map(|(_, body)| body)
                        .expect("fetch body");
                    let head = format!(
                        "* 1 FETCH (UID {uid} FLAGS (\\Seen) RFC822.SIZE {} BODY[] {{{}}}\r\n",
                        body.len(),
                        body.len()
                    );
                    writer.write_all(head.as_bytes()).expect("fetch head");
                    writer.write_all(body).expect("fetch body");
                    writer.write_all(b")\r\n").expect("fetch tail");
                }
                writer
                    .write_all(format!("{tag} OK FETCH completed\r\n").as_bytes())
                    .expect("fetch ok");
            } else if upper.starts_with("LOGOUT") {
                writer
                    .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                    .expect("logout");
                break;
            } else {
                // LOGIN and anything else used by the client.
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        }
    });
    (port, handle)
}

fn start_flags_lab(flags: Vec<(u32, Vec<String>)>) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let count = flags.len();
        let uidnext = flags.iter().map(|(uid, _)| *uid).max().unwrap_or(0) + 1;
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer
            .write_all(b"* OK fake IMAP ready\r\n")
            .expect("greeting");

        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let Some((tag, command)) = line.split_once(' ') else {
                continue;
            };
            let upper = command.to_ascii_uppercase();

            if upper.starts_with("SELECT") {
                writer
                    .write_all(
                        format!(
                            "* {count} EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n* OK [UIDNEXT {uidnext}] next\r\n{tag} OK [READ-WRITE] selected\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("select");
            } else if upper.starts_with("UID SEARCH") {
                writer
                    .write_all(format!("* SEARCH\r\n{tag} OK done\r\n").as_bytes())
                    .expect("search");
            } else if upper.starts_with("UID FETCH")
                && upper.contains("FLAGS")
                && !upper.contains("BODY")
            {
                let mut response = String::new();
                for (index, (uid, flags)) in flags.iter().enumerate() {
                    response.push_str(&format!(
                        "* {} FETCH (UID {} FLAGS ({}))\r\n",
                        index + 1,
                        uid,
                        flags.join(" ")
                    ));
                }
                response.push_str(&format!("{tag} OK done\r\n"));
                writer
                    .write_all(response.as_bytes())
                    .expect("flags response");
            } else if upper.starts_with("LOGOUT") {
                writer
                    .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                    .expect("logout");
                break;
            } else {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        }
    });
    (port, handle)
}

fn start_watch_lab(first: Vec<u8>, second: Vec<u8>) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer
            .write_all(b"* OK fake IMAP ready\r\n")
            .expect("greeting");
        let mut select_count = 0;

        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let Some((tag, command)) = line.split_once(' ') else {
                continue;
            };
            let upper = command.to_ascii_uppercase();

            if upper.starts_with("SELECT") {
                select_count += 1;
                let count = if select_count == 1 { 1 } else { 2 };
                let uidnext = count + 1;
                writer
                    .write_all(
                        format!(
                            "* {count} EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n* OK [UIDNEXT {uidnext}] next\r\n{tag} OK [READ-WRITE] selected\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("select");
            } else if upper.starts_with("UID SEARCH") {
                let tokens: Vec<&str> = command.split_whitespace().collect();
                let start = if tokens.get(2) == Some(&"ALL") {
                    1
                } else {
                    tokens
                        .get(3)
                        .and_then(|range| range.split(':').next())
                        .and_then(|value| value.parse::<u32>().ok())
                        .unwrap_or(1)
                };
                let mut uids = Vec::new();
                if start <= 1 && select_count >= 1 {
                    uids.push(1);
                }
                if start <= 2 && select_count >= 2 {
                    uids.push(2);
                }
                let list = uids
                    .iter()
                    .map(|uid| uid.to_string())
                    .collect::<Vec<_>>()
                    .join(" ");
                writer
                    .write_all(format!("* SEARCH {list}\r\n{tag} OK done\r\n").as_bytes())
                    .expect("search");
            } else if upper.starts_with("UID FETCH")
                && upper.contains("FLAGS")
                && !upper.contains("BODY")
            {
                let mut response = String::new();
                response.push_str("* 1 FETCH (UID 1 FLAGS (\\Seen))\r\n");
                if select_count >= 2 {
                    response.push_str("* 2 FETCH (UID 2 FLAGS (\\Seen))\r\n");
                }
                response.push_str(&format!("{tag} OK done\r\n"));
                writer
                    .write_all(response.as_bytes())
                    .expect("flags response");
            } else if upper.starts_with("UID FETCH") {
                for uid in fetch_uids(command) {
                    let body = match uid {
                        1 => &first,
                        2 => &second,
                        _ => panic!("unexpected UID {uid}"),
                    };
                    let head = format!(
                        "* 1 FETCH (UID {uid} FLAGS (\\Seen) RFC822.SIZE {} BODY[] {{{}}}\r\n",
                        body.len(),
                        body.len()
                    );
                    writer.write_all(head.as_bytes()).expect("fetch head");
                    writer.write_all(body).expect("fetch body");
                    writer.write_all(b")\r\n").expect("fetch tail");
                }
                writer
                    .write_all(format!("{tag} OK FETCH completed\r\n").as_bytes())
                    .expect("fetch ok");
            } else if upper.starts_with("IDLE") {
                writer.write_all(b"+ idling\r\n").expect("continuation");
                writer.write_all(b"* 2 EXISTS\r\n").expect("exists");
                let mut done = String::new();
                reader.read_line(&mut done).expect("done");
                assert_eq!(done.trim_end_matches(['\r', '\n']), "DONE");
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("idle ok");
            } else if upper.starts_with("LOGOUT") {
                writer
                    .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                    .expect("logout");
                break;
            } else {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        }
    });
    (port, handle)
}

/// One message, and an IDLE that never reports an event: the client must be stopped by its flag.
fn start_quiet_watch_lab(first: Vec<u8>) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer
            .write_all(b"* OK fake IMAP ready\r\n")
            .expect("greeting");

        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let Some((tag, command)) = line.split_once(' ') else {
                continue;
            };
            let upper = command.to_ascii_uppercase();

            if upper.starts_with("SELECT") {
                writer
                    .write_all(
                        format!(
                            "* 1 EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n* OK [UIDNEXT 2] next\r\n{tag} OK [READ-WRITE] selected\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("select");
            } else if upper.starts_with("UID SEARCH") {
                writer
                    .write_all(format!("* SEARCH 1\r\n{tag} OK done\r\n").as_bytes())
                    .expect("search");
            } else if upper.starts_with("UID FETCH")
                && upper.contains("FLAGS")
                && !upper.contains("BODY")
            {
                writer
                    .write_all(
                        format!("* 1 FETCH (UID 1 FLAGS (\\Seen))\r\n{tag} OK done\r\n").as_bytes(),
                    )
                    .expect("flags");
            } else if upper.starts_with("UID FETCH") {
                for _uid in fetch_uids(command) {
                    let head = format!(
                        "* 1 FETCH (UID 1 FLAGS (\\Seen) RFC822.SIZE {} BODY[] {{{}}}\r\n",
                        first.len(),
                        first.len()
                    );
                    writer.write_all(head.as_bytes()).expect("fetch head");
                    writer.write_all(&first).expect("fetch body");
                    writer.write_all(b")\r\n").expect("fetch tail");
                }
                writer
                    .write_all(format!("{tag} OK FETCH completed\r\n").as_bytes())
                    .expect("fetch ok");
            } else if upper.starts_with("IDLE") {
                writer.write_all(b"+ idling\r\n").expect("continuation");
                let mut done = String::new();
                reader.read_line(&mut done).expect("done");
                assert_eq!(done.trim_end_matches(['\r', '\n']), "DONE");
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("idle ok");
            } else if upper.starts_with("LOGOUT") {
                writer
                    .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                    .expect("logout");
                break;
            } else {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        }
    });
    (port, handle)
}

/// Two messages; the first IDLE reports an EXPUNGE and the mailbox then holds only the second.
fn start_expunge_watch_lab(first: Vec<u8>, second: Vec<u8>) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer
            .write_all(b"* OK fake IMAP ready\r\n")
            .expect("greeting");
        let mut present = vec![(1u32, first), (2u32, second)];
        let mut idle_count = 0;

        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let Some((tag, command)) = line.split_once(' ') else {
                continue;
            };
            let upper = command.to_ascii_uppercase();

            if upper.starts_with("SELECT") {
                let uidnext = present.iter().map(|(uid, _)| *uid).max().unwrap_or(0) + 1;
                writer
                    .write_all(
                        format!(
                            "* {} EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n* OK [UIDNEXT {uidnext}] next\r\n{tag} OK [READ-WRITE] selected\r\n",
                            present.len()
                        )
                        .as_bytes(),
                    )
                    .expect("select");
            } else if upper.starts_with("UID SEARCH") {
                let uids = search_uids(&present, command);
                let list = uids
                    .iter()
                    .map(|uid| uid.to_string())
                    .collect::<Vec<_>>()
                    .join(" ");
                writer
                    .write_all(format!("* SEARCH {list}\r\n{tag} OK done\r\n").as_bytes())
                    .expect("search");
            } else if upper.starts_with("UID FETCH")
                && upper.contains("FLAGS")
                && !upper.contains("BODY")
            {
                let mut response = String::new();
                for (index, (uid, _)) in present.iter().enumerate() {
                    response.push_str(&format!(
                        "* {} FETCH (UID {uid} FLAGS (\\Seen))\r\n",
                        index + 1
                    ));
                }
                response.push_str(&format!("{tag} OK done\r\n"));
                writer
                    .write_all(response.as_bytes())
                    .expect("flags response");
            } else if upper.starts_with("UID FETCH") {
                for uid in fetch_uids(command) {
                    let body = present
                        .iter()
                        .find(|(present_uid, _)| *present_uid == uid)
                        .map(|(_, body)| body)
                        .expect("present uid");
                    let head = format!(
                        "* 1 FETCH (UID {uid} FLAGS (\\Seen) RFC822.SIZE {} BODY[] {{{}}}\r\n",
                        body.len(),
                        body.len()
                    );
                    writer.write_all(head.as_bytes()).expect("fetch head");
                    writer.write_all(body).expect("fetch body");
                    writer.write_all(b")\r\n").expect("fetch tail");
                }
                writer
                    .write_all(format!("{tag} OK FETCH completed\r\n").as_bytes())
                    .expect("fetch ok");
            } else if upper.starts_with("IDLE") {
                writer.write_all(b"+ idling\r\n").expect("continuation");
                idle_count += 1;
                if idle_count == 1 {
                    writer.write_all(b"* 1 EXPUNGE\r\n").expect("expunge");
                    present.retain(|(uid, _)| *uid != 1);
                }
                let mut done = String::new();
                reader.read_line(&mut done).expect("done");
                assert_eq!(done.trim_end_matches(['\r', '\n']), "DONE");
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("idle ok");
            } else if upper.starts_with("LOGOUT") {
                writer
                    .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                    .expect("logout");
                break;
            } else {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        }
    });
    (port, handle)
}

/// Accepts LOGIN, SELECT, one UID STORE, then LOGOUT; asserts the exact STORE command.
fn start_store_flags_lab() -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer
            .write_all(b"* OK fake IMAP ready\r\n")
            .expect("greeting");

        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let Some((tag, command)) = line.split_once(' ') else {
                continue;
            };
            let upper = command.to_ascii_uppercase();
            if upper.starts_with("LOGIN") {
                writer
                    .write_all(format!("{tag} OK logged in\r\n").as_bytes())
                    .expect("login");
            } else if upper.starts_with("SELECT") {
                writer
                    .write_all(
                        format!(
                            "* 1 EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n{tag} OK [READ-WRITE] selected\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("select");
            } else if upper.starts_with("UID STORE") {
                assert_eq!(command, "UID STORE 42 +FLAGS.SILENT (\\Seen)");
                writer
                    .write_all(format!("{tag} OK stored\r\n").as_bytes())
                    .expect("store");
            } else if upper.starts_with("LOGOUT") {
                writer
                    .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                    .expect("logout");
                break;
            } else {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        }
    });
    (port, handle)
}

/// LOGIN, LIST (INBOX/Sent/Work), LOGOUT.
fn start_folder_lab() -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer
            .write_all(b"* OK fake IMAP ready\r\n")
            .expect("greeting");

        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let Some((tag, command)) = line.split_once(' ') else {
                continue;
            };
            let upper = command.to_ascii_uppercase();
            if upper.starts_with("LOGIN") {
                writer
                    .write_all(format!("{tag} OK logged in\r\n").as_bytes())
                    .expect("login");
            } else if upper.starts_with("LIST") {
                writer
                    .write_all(
                        format!(
                            "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n* LIST (\\HasNoChildren) \"/\" \"Sent\"\r\n* LIST (\\HasNoChildren \\Sent) \"/\" \"Outbox\"\r\n* LIST (\\Noselect) \"/\" \"Public\"\r\n* LIST (\\HasNoChildren) \"/\" \"Work\"\r\n{tag} OK done\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("list");
            } else if upper.starts_with("LOGOUT") {
                writer
                    .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                    .expect("logout");
                break;
            } else {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        }
    });
    (port, handle)
}

#[test]
fn refreshes_folders_from_the_server() {
    let (port, handle) = start_folder_lab();
    let (_dir, store, account, _inbox) = open_store();
    store
        .set_imap_settings(account, "127.0.0.1", port, "plaintext", "me@example.test")
        .expect("settings");
    let settings = store
        .get_imap_settings(account)
        .expect("get settings")
        .expect("settings");

    let count = refresh_folders(
        &store,
        account,
        &settings,
        &Credential::Password("secret".to_owned()),
    )
    .expect("refresh");
    assert_eq!(count, 4);

    let folders = store.list_folders(account).expect("folders");
    let roles: Vec<(&str, &str)> = folders
        .iter()
        .map(|folder| (folder.name.as_str(), folder.role.as_str()))
        .collect();
    assert!(roles.contains(&("Inbox", "inbox")));
    assert!(roles.contains(&("Sent", "sent")));
    assert!(roles.contains(&("Outbox", "sent")));
    assert!(roles.contains(&("Work", "custom")));
    assert!(
        !roles.iter().any(|(name, _)| *name == "Public"),
        "a \\Noselect folder must be skipped"
    );
    handle.join().expect("server");
}

/// LIST with INBOX and Work; both SELECTs expose UID 1 with the same body.
fn start_two_folder_lab(body: Vec<u8>) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer
            .write_all(b"* OK fake IMAP ready\r\n")
            .expect("greeting");

        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let Some((tag, command)) = line.split_once(' ') else {
                continue;
            };
            let upper = command.to_ascii_uppercase();
            if upper.starts_with("LOGIN") {
                writer
                    .write_all(format!("{tag} OK logged in\r\n").as_bytes())
                    .expect("login");
            } else if upper.starts_with("LIST") {
                writer
                    .write_all(
                        format!(
                            "* LIST (\\HasNoChildren) \"/\" \"INBOX\"\r\n* LIST (\\HasNoChildren) \"/\" \"Work\"\r\n{tag} OK done\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("list");
            } else if upper.starts_with("SELECT") {
                writer
                    .write_all(
                        format!(
                            "* 1 EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n* OK [UIDNEXT 2] next\r\n{tag} OK [READ-WRITE] selected\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("select");
            } else if upper.starts_with("UID SEARCH") {
                writer
                    .write_all(format!("* SEARCH 1\r\n{tag} OK done\r\n").as_bytes())
                    .expect("search");
            } else if upper.starts_with("UID FETCH")
                && upper.contains("FLAGS")
                && !upper.contains("BODY")
            {
                writer
                    .write_all(
                        format!("* 1 FETCH (UID 1 FLAGS (\\Seen))\r\n{tag} OK done\r\n").as_bytes(),
                    )
                    .expect("flags");
            } else if upper.starts_with("UID FETCH") {
                for _uid in fetch_uids(command) {
                    let head = format!(
                        "* 1 FETCH (UID 1 FLAGS (\\Seen) RFC822.SIZE {} BODY[] {{{}}}\r\n",
                        body.len(),
                        body.len()
                    );
                    writer.write_all(head.as_bytes()).expect("fetch head");
                    writer.write_all(&body).expect("fetch body");
                    writer.write_all(b")\r\n").expect("fetch tail");
                }
                writer
                    .write_all(format!("{tag} OK FETCH completed\r\n").as_bytes())
                    .expect("fetch ok");
            } else if upper.starts_with("LOGOUT") {
                writer
                    .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                    .expect("logout");
                break;
            } else {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        }
    });
    (port, handle)
}

#[test]
fn syncs_every_folder_over_one_connection() {
    let (port, handle) = start_two_folder_lab(fixture("plain.eml"));
    let (_dir, store, account, inbox) = open_store();
    let work = store.add_folder(account, "Work", "custom").expect("work");
    store
        .set_imap_settings(account, "127.0.0.1", port, "plaintext", "me@example.test")
        .expect("settings");
    let settings = store
        .get_imap_settings(account)
        .expect("get settings")
        .expect("settings");

    let summary = sync_all_folders(
        &store,
        account,
        &settings,
        &Credential::Password("secret".to_owned()),
        100,
    )
    .expect("sync all");
    assert_eq!(summary.folders, 2);
    assert_eq!(summary.failed_folders, 0);
    assert_eq!(summary.imported, 2);
    assert_eq!(store.list_messages(inbox, 10).expect("inbox").len(), 1);
    assert_eq!(store.list_messages(work, 10).expect("work").len(), 1);
    handle.join().expect("server");
}

/// Fake IMAP server for the CONDSTORE/QRESYNC path.
///
/// Phase one advertises QRESYNC/CONDSTORE but has no saved mod-sequence, so the sync selects
/// with CONDSTORE and records HIGHESTMODSEQ 50. Phase two answers `ENABLE` and a QRESYNC SELECT
/// that reports UID 2 vanished and UID 1 flag-changed since mod-sequence 50.
fn start_qresync_lab(
    messages: Vec<(u32, Vec<u8>)>,
    phase_two: bool,
) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer
            .write_all(b"* OK fake IMAP ready\r\n")
            .expect("greeting");

        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let Some((tag, command)) = line.split_once(' ') else {
                continue;
            };
            let upper = command.to_ascii_uppercase();

            if upper.starts_with("CAPABILITY") {
                writer
                    .write_all(
                        format!(
                            "* CAPABILITY IMAP4rev1 ENABLE QRESYNC CONDSTORE\r\n{tag} OK done\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("capabilities");
            } else if upper.starts_with("ENABLE QRESYNC") {
                writer
                    .write_all(format!("* ENABLED QRESYNC\r\n{tag} OK done\r\n").as_bytes())
                    .expect("enable");
            } else if upper.starts_with("SELECT") && upper.contains("QRESYNC") {
                assert!(phase_two);
                assert_eq!(command, "SELECT \"INBOX\" (QRESYNC (7 50))");
                writer
                    .write_all(
                        format!(
                            "* 2 EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n* OK [UIDNEXT 4] next\r\n* OK [HIGHESTMODSEQ 60] highest\r\n* VANISHED (EARLIER) 2\r\n* 1 FETCH (UID 1 FLAGS (\\Seen \\Flagged) MODSEQ (60))\r\n{tag} OK [READ-WRITE] selected\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("qresync select");
            } else if upper.starts_with("SELECT") {
                assert!(!phase_two);
                assert!(upper.contains("CONDSTORE"), "unexpected SELECT: {command}");
                writer
                    .write_all(
                        format!(
                            "* {} EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n* OK [UIDNEXT 4] next\r\n* OK [HIGHESTMODSEQ 50] highest\r\n{tag} OK [READ-WRITE] selected\r\n",
                            messages.len()
                        )
                        .as_bytes(),
                    )
                    .expect("select");
            } else if upper.starts_with("UID SEARCH") {
                let uids = search_uids(&messages, command);
                let list = uids
                    .iter()
                    .map(|uid| uid.to_string())
                    .collect::<Vec<_>>()
                    .join(" ");
                writer
                    .write_all(format!("* SEARCH {list}\r\n{tag} OK done\r\n").as_bytes())
                    .expect("search");
            } else if upper.starts_with("UID FETCH")
                && upper.contains("FLAGS")
                && !upper.contains("BODY")
            {
                assert!(!phase_two, "QRESYNC must not fetch every message's flags");
                let mut response = String::new();
                for (index, (uid, _)) in messages.iter().enumerate() {
                    response.push_str(&format!(
                        "* {} FETCH (UID {} FLAGS (\\Seen))\r\n",
                        index + 1,
                        uid
                    ));
                }
                response.push_str(&format!("{tag} OK done\r\n"));
                writer
                    .write_all(response.as_bytes())
                    .expect("flags response");
            } else if upper.starts_with("UID FETCH") {
                for uid in fetch_uids(command) {
                    let body = messages
                        .iter()
                        .find(|(message_uid, _)| *message_uid == uid)
                        .map(|(_, body)| body)
                        .expect("fetch body");
                    let head = format!(
                        "* 1 FETCH (UID {uid} FLAGS (\\Seen) RFC822.SIZE {} BODY[] {{{}}}\r\n",
                        body.len(),
                        body.len()
                    );
                    writer.write_all(head.as_bytes()).expect("fetch head");
                    writer.write_all(body).expect("fetch body");
                    writer.write_all(b")\r\n").expect("fetch tail");
                }
                writer
                    .write_all(format!("{tag} OK FETCH completed\r\n").as_bytes())
                    .expect("fetch ok");
            } else if upper.starts_with("LOGOUT") {
                writer
                    .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                    .expect("logout");
                break;
            } else {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        }
    });
    (port, handle)
}

fn open_store() -> (tempfile::TempDir, Store, i64, i64) {
    let dir = tempdir().expect("temp dir");
    let store = Store::open(dir.path().join("mail.db"), dir.path().join("eml")).expect("store");
    let account = store.add_account("me@example.test", "Me").expect("account");
    let inbox = store.add_folder(account, "Inbox", "inbox").expect("folder");
    (dir, store, account, inbox)
}

fn sync_account_at(
    store: &Store,
    account: i64,
    inbox: i64,
    port: u16,
) -> corvid_core_store::sync::SyncReport {
    store
        .set_imap_settings(account, "127.0.0.1", port, "plaintext", "me@example.test")
        .expect("settings");
    let settings = store
        .get_imap_settings(account)
        .expect("get settings")
        .expect("settings");
    sync_account(store, account, inbox, &settings, "secret", "INBOX", 100).expect("sync")
}

#[test]
fn syncs_imap_messages_into_the_store() {
    let messages = vec![(1, fixture("plain.eml")), (2, fixture("html.eml"))];
    let (port, handle) = start_imap_lab(messages, 7);
    let (_dir, store, account, inbox) = open_store();

    let report = sync_account_at(&store, account, inbox, port);
    assert_eq!(report.fetched, 2);
    assert_eq!(report.imported, 2);
    assert!(!report.resynced);
    assert_eq!(report.last_uid, 2);

    let state = store.get_folder_sync(inbox).expect("state");
    assert_eq!(state.uidvalidity, Some(7));
    assert_eq!(state.last_uid, 2);

    let stored = store.list_messages(inbox, 10).expect("list");
    assert_eq!(stored.len(), 2);
    let subjects: Vec<&str> = stored
        .iter()
        .map(|message| message.subject.as_str())
        .collect();
    assert!(subjects.contains(&"Plain hello"));
    assert!(subjects.contains(&"HTML hello"));
    assert!(stored[0].uid.is_some());

    handle.join().expect("server");
}

/// Refuses a comma-separated UID FETCH but serves individual fetches: the sync must fall back.
fn start_batch_failure_lab(first: Vec<u8>, second: Vec<u8>) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer
            .write_all(b"* OK fake IMAP ready\r\n")
            .expect("greeting");

        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let Some((tag, command)) = line.split_once(' ') else {
                continue;
            };
            let upper = command.to_ascii_uppercase();
            if upper.starts_with("LOGIN") || upper.starts_with("LOGOUT") {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
                if upper.starts_with("LOGOUT") {
                    break;
                }
            } else if upper.starts_with("SELECT") {
                writer
                    .write_all(
                        format!(
                            "* 2 EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n* OK [UIDNEXT 3] next\r\n{tag} OK [READ-WRITE] selected\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("select");
            } else if upper.starts_with("UID SEARCH") {
                writer
                    .write_all(format!("* SEARCH 1 2\r\n{tag} OK done\r\n").as_bytes())
                    .expect("search");
            } else if upper.starts_with("UID FETCH")
                && upper.contains("FLAGS")
                && !upper.contains("BODY")
            {
                writer
                    .write_all(
                        format!(
                            "* 1 FETCH (UID 1 FLAGS (\\Seen))\r\n* 2 FETCH (UID 2 FLAGS (\\Seen))\r\n{tag} OK done\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("flags");
            } else if upper.starts_with("UID FETCH") && command.contains(',') {
                writer
                    .write_all(format!("{tag} BAD batch refused\r\n").as_bytes())
                    .expect("bad batch");
            } else if upper.starts_with("UID FETCH") {
                for uid in fetch_uids(command) {
                    let body = match uid {
                        1 => &first,
                        2 => &second,
                        _ => panic!("unexpected UID {uid}"),
                    };
                    let head = format!(
                        "* 1 FETCH (UID {uid} FLAGS (\\Seen) RFC822.SIZE {} BODY[] {{{}}}\r\n",
                        body.len(),
                        body.len()
                    );
                    writer.write_all(head.as_bytes()).expect("fetch head");
                    writer.write_all(body).expect("fetch body");
                    writer.write_all(b")\r\n").expect("fetch tail");
                }
                writer
                    .write_all(format!("{tag} OK FETCH completed\r\n").as_bytes())
                    .expect("fetch ok");
            } else {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        }
    });
    (port, handle)
}

#[test]
fn falls_back_to_single_fetches_when_a_batch_fails() {
    let (port, handle) = start_batch_failure_lab(fixture("plain.eml"), fixture("html.eml"));
    let (_dir, store, account, inbox) = open_store();
    let report = sync_account_at(&store, account, inbox, port);
    assert_eq!(report.fetched, 2);
    assert_eq!(report.imported, 2);
    assert!(report.failed.is_empty(), "failed: {:?}", report.failed);
    assert_eq!(store.list_messages(inbox, 10).expect("list").len(), 2);
    handle.join().expect("server");
}

#[test]
fn syncs_only_new_messages_incrementally() {
    let (first_port, first_handle) =
        start_imap_lab(vec![(1, fixture("plain.eml")), (2, fixture("html.eml"))], 7);
    let (_dir, store, account, inbox) = open_store();
    let first = sync_account_at(&store, account, inbox, first_port);
    assert_eq!(first.imported, 2);
    assert_eq!(first.last_uid, 2);
    first_handle.join().expect("first server");

    let (second_port, second_handle) = start_imap_lab(
        vec![
            (1, fixture("plain.eml")),
            (2, fixture("html.eml")),
            (3, fixture("attachment.eml")),
        ],
        7,
    );
    let second = sync_account_at(&store, account, inbox, second_port);
    assert_eq!(second.fetched, 1);
    assert_eq!(second.imported, 1);
    assert!(!second.resynced);
    assert_eq!(second.last_uid, 3);
    assert_eq!(store.list_messages(inbox, 10).expect("list").len(), 3);
    second_handle.join().expect("second server");
}

#[test]
fn updates_existing_message_flags() {
    let (first_port, first_handle) =
        start_imap_lab(vec![(1, fixture("plain.eml")), (2, fixture("html.eml"))], 7);
    let (_dir, store, account, inbox) = open_store();
    let first = sync_account_at(&store, account, inbox, first_port);
    assert_eq!(first.imported, 2);
    first_handle.join().expect("first server");

    let (second_port, second_handle) = start_flags_lab(vec![
        (1, vec!["\\Seen".to_owned(), "\\Flagged".to_owned()]),
        (2, Vec::new()),
    ]);
    let second = sync_account_at(&store, account, inbox, second_port);
    assert_eq!(second.fetched, 0);
    assert_eq!(second.flags_synced, 2);

    let messages = store.list_messages(inbox, 10).expect("list");
    let plain = messages
        .iter()
        .find(|message| message.subject == "Plain hello")
        .expect("plain");
    let html = messages
        .iter()
        .find(|message| message.subject == "HTML hello")
        .expect("html");
    assert!(plain.flags.contains(&"\\Flagged".to_owned()));
    assert!(html.flags.is_empty());
    second_handle.join().expect("second server");
}

#[test]
fn qresync_removes_vanished_messages_and_updates_changed_flags() {
    let messages = vec![
        (1, fixture("plain.eml")),
        (2, fixture("html.eml")),
        (3, fixture("attachment.eml")),
    ];
    let (first_port, first_handle) = start_qresync_lab(messages.clone(), false);
    let (_dir, store, account, inbox) = open_store();
    let first = sync_account_at(&store, account, inbox, first_port);
    assert_eq!(first.imported, 3);
    assert_eq!(
        store.get_folder_sync(inbox).expect("state").highest_modseq,
        Some(50)
    );
    first_handle.join().expect("first server");

    let (second_port, second_handle) = start_qresync_lab(messages, true);
    let second = sync_account_at(&store, account, inbox, second_port);
    assert!(!second.resynced);
    assert!(second.qresync);
    assert_eq!(second.fetched, 0);
    assert_eq!(second.expunged, 1);
    assert_eq!(second.flags_synced, 1);

    let messages = store.list_messages(inbox, 10).expect("list");
    assert_eq!(messages.len(), 2);
    assert!(messages.iter().all(|message| message.uid != Some(2)));
    let plain = messages
        .iter()
        .find(|message| message.subject == "Plain hello")
        .expect("plain");
    assert!(plain.flags.contains(&"\\Flagged".to_owned()));
    assert_eq!(
        store.get_folder_sync(inbox).expect("state").highest_modseq,
        Some(60)
    );
    second_handle.join().expect("second server");
}

#[test]
fn watches_for_one_idle_event_and_syncs() {
    let (port, handle) = start_watch_lab(fixture("plain.eml"), fixture("html.eml"));
    let (_dir, store, account, inbox) = open_store();
    store
        .set_imap_settings(account, "127.0.0.1", port, "plaintext", "me@example.test")
        .expect("settings");
    let settings = store
        .get_imap_settings(account)
        .expect("get settings")
        .expect("settings");

    let report =
        watch_account(&store, account, inbox, &settings, "secret", "INBOX", 100, 1).expect("watch");
    assert_eq!(report.events, 1);
    assert_eq!(report.timeouts, 0);
    assert_eq!(report.updates.len(), 1);
    assert_eq!(report.initial.imported, 1);
    assert_eq!(report.updates[0].imported, 1);

    let messages = store.list_messages(inbox, 10).expect("list");
    assert_eq!(messages.len(), 2);
    let subjects: Vec<&str> = messages
        .iter()
        .map(|message| message.subject.as_str())
        .collect();
    assert!(subjects.contains(&"Plain hello"));
    assert!(subjects.contains(&"HTML hello"));
    handle.join().expect("server");
}

#[test]
fn stops_a_long_lived_watch_while_idling() {
    let (port, handle) = start_quiet_watch_lab(fixture("plain.eml"));
    let (_dir, store, account, inbox) = open_store();
    store
        .set_imap_settings(account, "127.0.0.1", port, "plaintext", "me@example.test")
        .expect("settings");
    let settings = store
        .get_imap_settings(account)
        .expect("get settings")
        .expect("settings");

    let stop = Arc::new(AtomicBool::new(false));
    let stopper = Arc::clone(&stop);
    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        stopper.store(true, Ordering::Relaxed);
    });

    let started = Instant::now();
    let report = watch_account_until(
        &store,
        account,
        inbox,
        &settings,
        "secret",
        "INBOX",
        100,
        None,
        &|| stop.load(Ordering::Relaxed),
        &mut |_| {},
    )
    .expect("watch");
    let elapsed = started.elapsed();

    assert!(
        elapsed < Duration::from_secs(5),
        "the watch took {elapsed:?} to stop"
    );
    assert_eq!(report.events, 0);
    assert_eq!(report.initial.imported, 1);
    assert_eq!(store.list_messages(inbox, 10).expect("list").len(), 1);
    stopper.join().expect("stopper");
    handle.join().expect("server");
}

#[test]
fn reports_progress_after_the_initial_sync_and_each_event() {
    let (port, handle) = start_watch_lab(fixture("plain.eml"), fixture("html.eml"));
    let (_dir, store, account, inbox) = open_store();
    store
        .set_imap_settings(account, "127.0.0.1", port, "plaintext", "me@example.test")
        .expect("settings");
    let settings = store
        .get_imap_settings(account)
        .expect("get settings")
        .expect("settings");

    let mut progress = Vec::new();
    let report = watch_account_until(
        &store,
        account,
        inbox,
        &settings,
        "secret",
        "INBOX",
        100,
        Some(1),
        &|| false,
        &mut |report| {
            let imported = report.initial.imported
                + report
                    .updates
                    .iter()
                    .map(|update| update.imported)
                    .sum::<usize>();
            progress.push((report.events, imported));
        },
    )
    .expect("watch");

    assert_eq!(progress, vec![(0, 1), (1, 2)]);
    assert_eq!(report.events, 1);
    assert_eq!(report.updates.len(), 1);
    handle.join().expect("server");
}

#[test]
fn expunge_event_removes_the_message_locally() {
    let (port, handle) = start_expunge_watch_lab(fixture("plain.eml"), fixture("html.eml"));
    let (_dir, store, account, inbox) = open_store();
    store
        .set_imap_settings(account, "127.0.0.1", port, "plaintext", "me@example.test")
        .expect("settings");
    let settings = store
        .get_imap_settings(account)
        .expect("get settings")
        .expect("settings");

    // One event: the EXPUNGE of UID 1. The update's sync is followed by the local prune.
    let report =
        watch_account(&store, account, inbox, &settings, "secret", "INBOX", 100, 1).expect("watch");

    assert_eq!(report.events, 1);
    assert_eq!(report.updates.len(), 1);
    assert_eq!(report.updates[0].expunged, 1);
    let messages = store.list_messages(inbox, 10).expect("list");
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].subject, "HTML hello");
    handle.join().expect("server");
}

#[test]
fn files_matching_messages_into_a_rule_folder() {
    let (port, handle) = start_imap_lab(vec![(1, fixture("plain.eml"))], 7);
    let (_dir, store, account, inbox) = open_store();
    store
        .add_rule(
            Some(account),
            RuleField::Subject,
            "plain",
            Some("Work"),
            false,
            true,
        )
        .expect("add rule");

    let report = sync_account_at(&store, account, inbox, port);
    assert_eq!(report.imported, 1);
    assert_eq!(report.filed, 1);

    let work = store
        .list_folders(account)
        .expect("folders")
        .into_iter()
        .find(|folder| folder.name == "Work")
        .expect("rule folder");
    let messages = store.list_messages(work.id, 10).expect("work messages");
    assert_eq!(messages.len(), 1);
    assert!(
        messages[0]
            .flags
            .iter()
            .any(|flag| flag.eq_ignore_ascii_case("\\Flagged"))
    );
    assert!(store.list_messages(inbox, 10).expect("inbox").is_empty());
    handle.join().expect("server");
}

#[test]
fn updates_one_message_flag_on_the_server() {
    let (port, handle) = start_store_flags_lab();
    let (_dir, store, account, _inbox) = open_store();
    store
        .set_imap_settings(account, "127.0.0.1", port, "plaintext", "me@example.test")
        .expect("settings");
    let settings = store
        .get_imap_settings(account)
        .expect("get settings")
        .expect("settings");

    update_flags(
        &settings,
        "secret",
        "INBOX",
        42,
        &["\\Seen".to_owned()],
        &[],
    )
    .expect("update flags");
    handle.join().expect("server");
}

/// LOGIN via SASL XOAUTH2, then SELECT and one UID STORE.
fn start_xoauth2_store_flags_lab() -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer
            .write_all(b"* OK fake IMAP ready\r\n")
            .expect("greeting");

        let mut auth = String::new();
        reader.read_line(&mut auth).expect("auth");
        let (tag, command) = auth
            .trim_end_matches(['\r', '\n'])
            .split_once(' ')
            .expect("auth command");
        assert_eq!(command, "AUTHENTICATE XOAUTH2");
        writer.write_all(b"+ \r\n").expect("continuation");
        let mut token = String::new();
        reader.read_line(&mut token).expect("token");
        use base64::Engine as _;
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(token.trim_end_matches(['\r', '\n']))
            .expect("base64");
        assert_eq!(
            String::from_utf8(decoded).expect("utf8"),
            "user=me@example.test\u{1}auth=Bearer access-token\u{1}\u{1}"
        );
        writer
            .write_all(format!("{tag} OK authenticated\r\n").as_bytes())
            .expect("auth ok");

        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let Some((tag, command)) = line.split_once(' ') else {
                continue;
            };
            let upper = command.to_ascii_uppercase();
            if upper.starts_with("SELECT") {
                writer
                    .write_all(
                        format!(
                            "* 1 EXISTS\r\n* OK [UIDVALIDITY 7] UIDs valid\r\n{tag} OK [READ-WRITE] selected\r\n"
                        )
                        .as_bytes(),
                    )
                    .expect("select");
            } else if upper.starts_with("UID STORE") {
                assert_eq!(command, "UID STORE 42 +FLAGS.SILENT (\\Seen)");
                writer
                    .write_all(format!("{tag} OK stored\r\n").as_bytes())
                    .expect("store");
            } else if upper.starts_with("LOGOUT") {
                writer
                    .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                    .expect("logout");
                break;
            } else {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        }
    });
    (port, handle)
}

#[test]
fn updates_flags_with_an_oauth_access_token() {
    let (port, handle) = start_xoauth2_store_flags_lab();
    let (_dir, store, account, _inbox) = open_store();
    store
        .set_imap_settings(account, "127.0.0.1", port, "plaintext", "me@example.test")
        .expect("settings");
    let settings = store
        .get_imap_settings(account)
        .expect("get settings")
        .expect("settings");

    update_flags_with(
        &settings,
        &Credential::OAuthBearer("access-token".to_owned()),
        "INBOX",
        42,
        &["\\Seen".to_owned()],
        &[],
    )
    .expect("update flags");
    handle.join().expect("server");
}

/// LOGIN, CAPABILITY (MOVE), SELECT, UID MOVE, LOGOUT.
fn start_move_lab() -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        let mut reader = BufReader::new(stream.try_clone().expect("clone"));
        let mut writer = stream;
        writer
            .write_all(b"* OK fake IMAP ready\r\n")
            .expect("greeting");

        loop {
            let mut line = String::new();
            let read = reader.read_line(&mut line).expect("read");
            if read == 0 {
                break;
            }
            let line = line.trim_end_matches(['\r', '\n']).to_owned();
            let Some((tag, command)) = line.split_once(' ') else {
                continue;
            };
            let upper = command.to_ascii_uppercase();
            if upper.starts_with("LOGIN") || upper.starts_with("SELECT") {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            } else if upper.starts_with("CAPABILITY") {
                writer
                    .write_all(
                        format!("* CAPABILITY IMAP4rev1 MOVE\r\n{tag} OK done\r\n").as_bytes(),
                    )
                    .expect("capabilities");
            } else if upper.starts_with("UID MOVE") {
                assert_eq!(command, "UID MOVE 42 \"Archive\"");
                writer
                    .write_all(format!("{tag} OK moved\r\n").as_bytes())
                    .expect("move");
            } else if upper.starts_with("LOGOUT") {
                writer
                    .write_all(format!("* BYE bye\r\n{tag} OK done\r\n").as_bytes())
                    .expect("logout");
                break;
            } else {
                writer
                    .write_all(format!("{tag} OK done\r\n").as_bytes())
                    .expect("ok");
            }
        }
    });
    (port, handle)
}

#[test]
fn moves_a_message_on_the_server() {
    let (port, handle) = start_move_lab();
    let (_dir, store, account, _inbox) = open_store();
    store
        .set_imap_settings(account, "127.0.0.1", port, "plaintext", "me@example.test")
        .expect("settings");
    let settings = store
        .get_imap_settings(account)
        .expect("get settings")
        .expect("settings");

    move_message(
        &settings,
        &Credential::Password("secret".to_owned()),
        "INBOX",
        42,
        "Archive",
    )
    .expect("move");
    handle.join().expect("server");
}

#[test]
fn resyncs_when_uidvalidity_changes() {
    let (first_port, first_handle) =
        start_imap_lab(vec![(1, fixture("plain.eml")), (2, fixture("html.eml"))], 7);
    let (_dir, store, account, inbox) = open_store();
    let first = sync_account_at(&store, account, inbox, first_port);
    assert_eq!(first.last_uid, 2);
    first_handle.join().expect("first server");

    let (second_port, second_handle) = start_imap_lab(
        vec![
            (1, fixture("plain.eml")),
            (2, fixture("html.eml")),
            (3, fixture("attachment.eml")),
        ],
        8,
    );
    let second = sync_account_at(&store, account, inbox, second_port);
    assert!(second.resynced);
    assert_eq!(second.last_uid, 3);
    assert_eq!(store.list_messages(inbox, 10).expect("list").len(), 3);
    let state = store.get_folder_sync(inbox).expect("state");
    assert_eq!(state.uidvalidity, Some(8));
    assert_eq!(state.last_uid, 3);
    second_handle.join().expect("second server");
}
