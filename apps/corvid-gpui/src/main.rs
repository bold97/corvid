#![recursion_limit = "512"]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Corvid's GPUI shell.
//!
//! GPUI is presentation only. Every mailbox read and mutation goes through the same
//! `corvid-core-*` crates as the egui and Tauri shells: SQLite metadata, EML files, MIME parsing,
//! flag updates, and HTML sanitization. The UI never parses untrusted mail itself and never
//! renders raw HTML.

mod demo;
mod features;
mod theme;

use std::path::PathBuf;

use corvid_core_mail::{Address, parse};
use corvid_core_secrets::KeyringSecretStore;
use corvid_core_security::sanitize_html;
use corvid_core_store::{Account, Folder, Store, StoredMessage};
use features::{ComposeForm, Page, SettingsForm, SyncTask};
use gpui_kit as gpui;
use gpui_kit::component::Sizable as _;
use gpui_kit::component::input::InputState;
use gpui_kit::prelude::*;
use gpui_kit::*;
use jiff::{Timestamp, Zoned, tz::TimeZone};
use theme::{Palette, avatar_colors};

#[derive(Clone)]
struct AccountView {
    id: i64,
    address: String,
    display_name: String,
    initial: String,
}

#[derive(Clone)]
struct FolderView {
    id: i64,
    name: String,
    role: String,
    unread: usize,
    total: usize,
}

#[derive(Clone)]
struct MessageView {
    id: i64,
    sender: String,
    subject: String,
    snippet: String,
    date: String,
    unread: bool,
    flagged: bool,
}

#[derive(Clone)]
struct AttachmentView {
    index: usize,
    name: String,
    content_type: String,
    size: usize,
}

#[derive(Clone)]
struct ReadView {
    id: i64,
    subject: String,
    from: String,
    from_email: String,
    to: String,
    cc: String,
    date: String,
    body: String,
    attachments: Vec<AttachmentView>,
    unread: bool,
    flagged: bool,
}

struct MailboxView {
    account: AccountView,
    folders: Vec<FolderView>,
    folder_id: Option<i64>,
    messages: Vec<MessageView>,
    selected: Option<i64>,
    read: Option<ReadView>,
    read_error: Option<String>,
}

pub struct CorvidApp {
    store: Option<Store>,
    mailbox: Option<MailboxView>,
    dark: bool,
    status: SharedString,
    fatal: Option<SharedString>,
    db_path: PathBuf,
    eml_dir: PathBuf,
    secrets: KeyringSecretStore,
    search_input: Entity<InputState>,
    search_results: Option<Vec<MessageView>>,
    search_query: String,
    view: Page,
    settings: Option<SettingsForm>,
    compose: Option<ComposeForm>,
    sync_task: Option<SyncTask>,
    send_task: Option<features::SendTaskHandle>,
    _search_subscription: Option<Subscription>,
}

impl CorvidApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let dark = std::env::var("CORVID_THEME").is_ok_and(|value| value == "dark");
        let data_dir = std::env::var_os("CORVID_DATA_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                dirs::data_dir()
                    .unwrap_or_else(|| PathBuf::from("."))
                    .join("Corvid")
            });
        let db_path = data_dir.join("mail.db");
        let eml_dir = data_dir.join("eml");
        let search_input = Self::new_search_input(window, cx);
        let mut app = Self {
            store: None,
            mailbox: None,
            dark,
            status: "正在打开本地邮件库…".into(),
            fatal: None,
            db_path: db_path.clone(),
            eml_dir: eml_dir.clone(),
            secrets: KeyringSecretStore::new(),
            search_input: search_input.clone(),
            search_results: None,
            search_query: String::new(),
            view: Page::Mailbox,
            settings: None,
            compose: None,
            sync_task: None,
            send_task: None,
            _search_subscription: None,
        };
        app.sync_component_theme(cx);
        let subscription = cx.subscribe(&search_input, |this, _input, event, cx| {
            this.on_search_event(event, cx);
        });
        app._search_subscription = Some(subscription);

        match Store::open(&db_path, &eml_dir) {
            Ok(store) => {
                let mut status = "本地邮件库已就绪 · 无遥测".to_owned();
                match demo::seed_if_empty(&store) {
                    Ok(true) => {
                        status = "演示邮箱 · 数据保存在本地 SQLite".to_owned();
                    }
                    Ok(false) => {}
                    Err(error) => status = format!("演示数据未能载入：{error}"),
                }
                app.store = Some(store);
                app.status = status.into();
                app.load(None, None);
            }
            Err(error) => {
                app.fatal = Some(format!("无法打开邮件库：{error}").into());
            }
        }
        app.start_background_pump(cx);
        app
    }

    /// Rebuild the view from the store. A missing `selected_hint` previews the first message
    /// without marking it read, so opening the app does not consume unread state.
    fn load(&mut self, folder_hint: Option<i64>, selected_hint: Option<i64>) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let built = (|| -> Result<MailboxView, String> {
            let account = store
                .list_accounts()
                .map_err(|error| error.to_string())?
                .into_iter()
                .next()
                .ok_or_else(|| "邮件库里还没有账户".to_owned())?;
            let account_view = account_view(&account);

            let mut folders = Vec::new();
            for folder in store
                .list_folders(account.id)
                .map_err(|error| error.to_string())?
            {
                let messages = store
                    .list_messages(folder.id, 5000)
                    .map_err(|error| error.to_string())?;
                folders.push(folder_view(folder, &messages));
            }

            let folder_id = folder_hint
                .filter(|id| folders.iter().any(|folder| folder.id == *id))
                .or_else(|| {
                    folders
                        .iter()
                        .find(|folder| folder.role == "inbox")
                        .map(|folder| folder.id)
                })
                .or_else(|| folders.first().map(|folder| folder.id));

            let stored = match folder_id {
                Some(folder_id) => store
                    .list_messages(folder_id, 500)
                    .map_err(|error| error.to_string())?,
                None => Vec::new(),
            };
            let messages: Vec<MessageView> = stored.iter().map(message_view).collect();
            let selected = selected_hint
                .filter(|id| messages.iter().any(|message| message.id == *id))
                .or_else(|| messages.first().map(|message| message.id));

            let (read, read_error) = match selected {
                Some(id) => match stored.iter().find(|message| message.id == id) {
                    Some(message) => match read_view(store, message) {
                        Ok(read) => (Some(read), None),
                        Err(error) => (None, Some(error)),
                    },
                    None => (None, None),
                },
                None => (None, None),
            };

            Ok(MailboxView {
                account: account_view,
                folders,
                folder_id,
                messages,
                selected,
                read,
                read_error,
            })
        })();

        match built {
            Ok(mailbox) => self.mailbox = Some(mailbox),
            Err(error) => self.status = format!("邮件库读取失败：{error}").into(),
        }
    }

    fn current_folder(&self) -> Option<&FolderView> {
        let mailbox = self.mailbox.as_ref()?;
        let folder_id = mailbox.folder_id?;
        mailbox.folders.iter().find(|folder| folder.id == folder_id)
    }

    fn select_folder(&mut self, folder_id: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.clear_search(window, cx);
        self.load(Some(folder_id), None);
        if let Some(folder) = self.current_folder() {
            self.status = format!(
                "{} · {} 封邮件",
                folder_label(&folder.role, &folder.name),
                folder.total
            )
            .into();
        }
        cx.notify();
    }

    fn open_message(&mut self, id: i64, cx: &mut Context<Self>) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        if let Ok(Some(message)) = store.get_message(id)
            && !has_flag(&message.flags, "\\Seen")
        {
            let mut flags = message.flags.clone();
            flags.push("\\Seen".to_owned());
            let _ = store.set_flags(id, &flags);
        }
        let folder = self.mailbox.as_ref().and_then(|mailbox| mailbox.folder_id);
        if self.search_results.is_some() {
            self.refresh_folder_counts();
            self.refresh_search_results(Some(id), cx);
        } else {
            self.load(folder, Some(id));
        }
        self.status = "已打开邮件".into();
        cx.notify();
    }

    /// Reload the selected message body without rebuilding the folder list or search results.
    fn load_read(&mut self, id: Option<i64>) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let (read, read_error) = match id {
            Some(id) => match store.get_message(id) {
                Ok(Some(message)) => match read_view(store, &message) {
                    Ok(read) => (Some(read), None),
                    Err(error) => (None, Some(error)),
                },
                Ok(None) => (None, Some("找不到这封邮件".to_owned())),
                Err(error) => (None, Some(error.to_string())),
            },
            None => (None, None),
        };
        if let Some(mailbox) = self.mailbox.as_mut() {
            mailbox.selected = id;
            mailbox.read = read;
            mailbox.read_error = read_error;
        }
    }

    fn refresh_folder_counts(&mut self) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let Some(mailbox) = self.mailbox.as_ref() else {
            return;
        };
        let account_id = mailbox.account.id;
        let mut folders = Vec::new();
        if let Ok(rows) = store.list_folders(account_id) {
            for folder in rows {
                if let Ok(messages) = store.list_messages(folder.id, 5000) {
                    folders.push(folder_view(folder, &messages));
                }
            }
        }
        if !folders.is_empty()
            && let Some(mailbox) = self.mailbox.as_mut()
        {
            mailbox.folders = folders;
        }
    }

    fn refresh_search_results(&mut self, selected: Option<i64>, cx: &mut Context<Self>) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let Some(account_id) = self.mailbox.as_ref().map(|mailbox| mailbox.account.id) else {
            return;
        };
        let Ok(messages) = store.search_messages(&self.search_query, 200) else {
            return;
        };
        let results = messages
            .iter()
            .filter(|message| message.account_id == account_id)
            .map(message_view)
            .collect::<Vec<_>>();
        let selected = selected
            .filter(|id| results.iter().any(|message| message.id == *id))
            .or_else(|| results.first().map(|message| message.id));
        self.search_results = Some(results);
        self.load_read(selected);
        let _ = cx;
    }

    fn reload_after_mutation(
        &mut self,
        folder: Option<i64>,
        selected: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        if self.search_results.is_some() {
            self.refresh_folder_counts();
            self.refresh_search_results(selected, cx);
        } else {
            self.load(folder, selected);
        }
    }

    fn set_flag(&mut self, id: i64, flag: &str, add: bool) -> Result<(), String> {
        let store = self
            .store
            .as_ref()
            .ok_or_else(|| "邮件库未打开".to_owned())?;
        let message = store
            .get_message(id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "找不到这封邮件".to_owned())?;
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
            .map_err(|error| error.to_string())
    }

    fn toggle_selected_flag(&mut self, cx: &mut Context<Self>) {
        let Some(read) = self
            .mailbox
            .as_ref()
            .and_then(|mailbox| mailbox.read.as_ref())
        else {
            return;
        };
        let id = read.id;
        let add = !read.flagged;
        let folder = self.mailbox.as_ref().and_then(|mailbox| mailbox.folder_id);
        match self.set_flag(id, "\\Flagged", add) {
            Ok(()) => {
                self.reload_after_mutation(folder, Some(id), cx);
                self.status = if add {
                    "已添加旗标"
                } else {
                    "已取消旗标"
                }
                .into();
            }
            Err(error) => self.status = format!("操作失败：{error}").into(),
        }
        cx.notify();
    }

    fn toggle_message_flag(&mut self, id: i64, add: bool, cx: &mut Context<Self>) {
        let folder = self.mailbox.as_ref().and_then(|mailbox| mailbox.folder_id);
        let selected = self.mailbox.as_ref().and_then(|mailbox| mailbox.selected);
        match self.set_flag(id, "\\Flagged", add) {
            Ok(()) => {
                self.reload_after_mutation(folder, selected, cx);
                self.status = if add {
                    "已添加旗标"
                } else {
                    "已取消旗标"
                }
                .into();
            }
            Err(error) => self.status = format!("操作失败：{error}").into(),
        }
        cx.notify();
    }

    fn mark_selected_unread(&mut self, cx: &mut Context<Self>) {
        let Some(read) = self
            .mailbox
            .as_ref()
            .and_then(|mailbox| mailbox.read.as_ref())
        else {
            return;
        };
        let id = read.id;
        let folder = self.mailbox.as_ref().and_then(|mailbox| mailbox.folder_id);
        match self.set_flag(id, "\\Seen", false) {
            Ok(()) => {
                self.reload_after_mutation(folder, Some(id), cx);
                self.status = "已标为未读".into();
            }
            Err(error) => self.status = format!("操作失败：{error}").into(),
        }
        cx.notify();
    }

    fn mark_all_read(&mut self, cx: &mut Context<Self>) {
        let Some(mailbox) = self.mailbox.as_ref() else {
            return;
        };
        let ids: Vec<i64> = mailbox
            .messages
            .iter()
            .filter(|message| message.unread)
            .map(|message| message.id)
            .collect();
        let folder = mailbox.folder_id;
        let selected = mailbox.selected;
        if ids.is_empty() {
            self.status = "当前文件夹没有未读邮件".into();
            cx.notify();
            return;
        }
        let mut changed = 0;
        for id in ids {
            if self.set_flag(id, "\\Seen", true).is_ok() {
                changed += 1;
            }
        }
        self.load(folder, selected);
        self.status = format!("已将 {changed} 封邮件标为已读").into();
        cx.notify();
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let Some(read) = self
            .mailbox
            .as_ref()
            .and_then(|mailbox| mailbox.read.as_ref())
        else {
            return;
        };
        let id = read.id;
        let folder = self.mailbox.as_ref().and_then(|mailbox| mailbox.folder_id);
        let Some(store) = self.store.as_ref() else {
            return;
        };
        match store.soft_delete_message(id) {
            Ok(_) => {
                self.reload_after_mutation(folder, None, cx);
                self.status = "邮件已删除（本地可恢复）".into();
            }
            Err(error) => self.status = format!("删除失败：{error}").into(),
        }
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        let folder = self.mailbox.as_ref().and_then(|mailbox| mailbox.folder_id);
        let selected = self.mailbox.as_ref().and_then(|mailbox| mailbox.selected);
        self.load(folder, selected);
        self.status = "已从本地邮件库重新载入".into();
        cx.notify();
    }

    fn top_bar(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let account = self.mailbox.as_ref().map(|mailbox| &mailbox.account);
        let folder = self.current_folder();
        let search_mode = self.search_results.is_some();
        let unread: usize = if search_mode {
            self.search_results
                .as_ref()
                .map(|results| results.iter().filter(|message| message.unread).count())
                .unwrap_or(0)
        } else {
            folder.map_or(0, |folder| folder.unread)
        };
        let folder_name = if search_mode {
            format!("搜索：{}", self.search_query)
        } else {
            folder
                .map(|folder| folder_label(&folder.role, &folder.name))
                .unwrap_or_else(|| "邮件".to_owned())
        };
        let account_name = account
            .map(|account| {
                if account.display_name.trim().is_empty() {
                    account.address.clone()
                } else {
                    account.display_name.clone()
                }
            })
            .unwrap_or_else(|| "本地邮件".to_owned());
        let account_address = account
            .map(|account| account.address.clone())
            .unwrap_or_default();
        let initial = account
            .map(|account| account.initial.clone())
            .unwrap_or_else(|| "C".to_owned());
        let (avatar_bg, avatar_fg) = avatar_colors(&account_address);

        div()
            .h(px(64.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap_4()
            .px(px(20.))
            .bg(rgb(p.panel))
            .border_b_1()
            .border_color(rgb(p.border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .size(px(34.))
                            .rounded_lg()
                            .bg(rgb(p.accent))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(gpui::white())
                            .font_weight(FontWeight::BOLD)
                            .text_lg()
                            .child("C"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_2()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(p.text))
                                    .child("Corvid"),
                            )
                            .child(div().text_sm().text_color(rgb(p.muted)).child("邮件")),
                    ),
            )
            .child(div().w(px(1.)).h(px(24.)).bg(rgb(p.border)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(p.text))
                            .child(folder_name),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(if unread > 0 { p.accent_text } else { p.muted }))
                            .child(if unread > 0 {
                                format!("{unread} 封未读")
                            } else {
                                "全部已读".to_owned()
                            }),
                    ),
            )
            .child(
                div().w(px(360.)).ml(px(8.)).child(
                    gpui_kit::component::input::Input::new(&self.search_input)
                        .small()
                        .cleanable(true)
                        .aria_label("搜索邮件"),
                ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("settings")
                    .size(px(34.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(rgb(p.muted))
                    .hover(move |style| style.bg(rgb(p.hover)))
                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx)))
                    .child("⚙"),
            )
            .child(
                div()
                    .id("refresh")
                    .size(px(34.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(rgb(p.muted))
                    .hover(move |style| style.bg(rgb(p.hover)))
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)))
                    .child("↻"),
            )
            .child(
                div()
                    .id("sync")
                    .flex_shrink_0()
                    .h(px(32.))
                    .px(px(10.))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(p.muted))
                    .hover(move |style| style.bg(rgb(p.hover)))
                    .on_click(cx.listener(|this, _, window, cx| this.start_sync(window, cx)))
                    .child(
                        if self.sync_task.as_ref().is_some_and(|task| task.watching()) {
                            "监视中…"
                        } else if self.sync_task.is_some() {
                            "同步中…"
                        } else {
                            "同步"
                        },
                    ),
            )
            .child(
                div()
                    .id("watch")
                    .flex_shrink_0()
                    .h(px(32.))
                    .px(px(10.))
                    .rounded_md()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(rgb(
                        if self.sync_task.as_ref().is_some_and(|task| task.watching()) {
                            p.danger
                        } else {
                            p.muted
                        },
                    ))
                    .hover(move |style| style.bg(rgb(p.hover)))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_watch(window, cx)))
                    .child(
                        if self.sync_task.as_ref().is_some_and(|task| task.watching()) {
                            "停止监视"
                        } else {
                            "监视"
                        },
                    ),
            )
            .child(
                div()
                    .id("theme")
                    .h(px(34.))
                    .px(px(12.))
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(p.border))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .text_sm()
                    .text_color(rgb(p.muted))
                    .hover(move |style| style.bg(rgb(p.hover)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.dark = !this.dark;
                        this.sync_component_theme(cx);
                        this.status = if this.dark {
                            "已切换到深色主题"
                        } else {
                            "已切换到浅色主题"
                        }
                        .into();
                        cx.notify();
                    }))
                    .child(if self.dark { "☀" } else { "☾" })
                    .child(if self.dark { "浅色" } else { "深色" }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pl(px(4.))
                    .child(
                        div()
                            .size(px(32.))
                            .rounded_full()
                            .bg(rgb(avatar_bg))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(avatar_fg))
                            .child(initial),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(p.text))
                                    .child(account_name),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child(account_address),
                            ),
                    ),
            )
    }

    fn sidebar(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let folders = self
            .mailbox
            .as_ref()
            .map(|mailbox| mailbox.folders.clone())
            .unwrap_or_default();
        let selected_folder = self.mailbox.as_ref().and_then(|mailbox| mailbox.folder_id);
        let account = self.mailbox.as_ref().map(|mailbox| mailbox.account.clone());

        let mut folder_list = div().flex().flex_col().gap_2();
        for folder in folders {
            let selected = selected_folder == Some(folder.id);
            let folder_id = folder.id;
            let label = folder_label(&folder.role, &folder.name);
            let icon = folder_icon(&folder.role);
            let unread = folder.unread;
            let mut row =
                div()
                    .id(("folder", folder_id as usize))
                    .h(px(38.))
                    .px(px(10.))
                    .rounded_lg()
                    .flex()
                    .items_center()
                    .gap_3()
                    .cursor_pointer()
                    .text_sm()
                    .bg(if selected {
                        rgb(p.accent_soft)
                    } else {
                        rgb(p.sidebar)
                    })
                    .text_color(if selected {
                        rgb(p.accent_text)
                    } else {
                        rgb(p.text)
                    })
                    .hover(move |style| {
                        if selected {
                            style
                        } else {
                            style.bg(rgb(p.hover))
                        }
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_folder(folder_id, window, cx)
                    }))
                    .child(
                        div()
                            .w(px(18.))
                            .text_center()
                            .text_color(if selected {
                                rgb(p.accent)
                            } else {
                                rgb(p.muted)
                            })
                            .child(icon),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .child(label),
                    );
            if unread > 0 {
                row = row.child(
                    div()
                        .min_w(px(22.))
                        .h(px(20.))
                        .px(px(6.))
                        .rounded_full()
                        .bg(if selected {
                            rgb(p.accent)
                        } else {
                            rgb(p.accent_soft)
                        })
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if selected {
                            rgb(0xffffff)
                        } else {
                            rgb(p.accent_text)
                        })
                        .child(unread.to_string()),
                );
            }
            folder_list = folder_list.child(row);
        }

        let account_name = account
            .as_ref()
            .map(|account| {
                if account.display_name.trim().is_empty() {
                    account.address.clone()
                } else {
                    account.display_name.clone()
                }
            })
            .unwrap_or_else(|| "本地邮件".to_owned());
        let account_address = account
            .as_ref()
            .map(|account| account.address.clone())
            .unwrap_or_default();
        let (avatar_bg, avatar_fg) = avatar_colors(&account_address);

        div()
            .w(px(232.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .px(px(12.))
            .py(px(16.))
            .bg(rgb(p.sidebar))
            .border_r_1()
            .border_color(rgb(p.border))
            .child(
                div()
                    .id("compose")
                    .h(px(42.))
                    .w_full()
                    .rounded_xl()
                    .bg(rgb(p.accent))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .cursor_pointer()
                    .text_color(gpui::white())
                    .font_weight(FontWeight::SEMIBOLD)
                    .shadow_sm()
                    .hover(move |style| style.bg(rgb(p.accent_hover)))
                    .on_click(cx.listener(|this, _, window, cx| this.open_compose(window, cx)))
                    .child(div().text_lg().child("✎"))
                    .child("写邮件"),
            )
            .child(
                div()
                    .mt(px(18.))
                    .mb(px(8.))
                    .px(px(10.))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.faint))
                    .child("邮箱"),
            )
            .child(folder_list)
            .child(
                div()
                    .mt(px(8.))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .id("sync-side")
                            .h(px(32.))
                            .px(px(10.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(p.muted))
                            .hover(move |style| style.bg(rgb(p.hover)))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.start_sync(window, cx)),
                            )
                            .child("⟳")
                            .child(
                                if self.sync_task.as_ref().is_some_and(|task| task.watching()) {
                                    "监视中…"
                                } else if self.sync_task.is_some() {
                                    "同步中…"
                                } else {
                                    "同步当前文件夹"
                                },
                            ),
                    )
                    .child(
                        div()
                            .id("watch-side")
                            .h(px(32.))
                            .px(px(10.))
                            .rounded_md()
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(
                                if self.sync_task.as_ref().is_some_and(|task| task.watching()) {
                                    p.danger
                                } else {
                                    p.muted
                                },
                            ))
                            .hover(move |style| style.bg(rgb(p.hover)))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.toggle_watch(window, cx)),
                            )
                            .child("◉")
                            .child(
                                if self.sync_task.as_ref().is_some_and(|task| task.watching()) {
                                    "停止监视"
                                } else {
                                    "监视当前文件夹"
                                },
                            ),
                    ),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p(px(10.))
                    .rounded_xl()
                    .bg(rgb(p.panel_alt))
                    .border_1()
                    .border_color(rgb(p.border))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(28.))
                                    .rounded_full()
                                    .bg(rgb(avatar_bg))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(avatar_fg))
                                    .child(
                                        account
                                            .as_ref()
                                            .map(|account| account.initial.clone())
                                            .unwrap_or_else(|| "C".to_owned()),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .truncate()
                                            .child(account_name),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(p.muted))
                                            .truncate()
                                            .child(account_address),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("settings-side")
                            .flex()
                            .items_center()
                            .gap_2()
                            .px(px(6.))
                            .py(px(4.))
                            .rounded_md()
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(p.muted))
                            .hover(move |style| style.bg(rgb(p.hover)))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.open_settings(window, cx)),
                            )
                            .child("⚙")
                            .child("账户设置"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().size(px(6.)).rounded_full().bg(rgb(p.online)))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child("本地存储 · 无遥测"),
                            ),
                    ),
            )
    }

    fn list_pane(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let Some(mailbox) = self.mailbox.as_ref() else {
            return div()
                .w(px(378.))
                .h_full()
                .flex_shrink_0()
                .bg(rgb(p.panel))
                .border_r_1()
                .border_color(rgb(p.border));
        };
        let folder = mailbox
            .folders
            .iter()
            .find(|f| Some(f.id) == mailbox.folder_id);
        let search_mode = self.search_results.is_some();
        let title = if search_mode {
            format!("搜索：{}", self.search_query)
        } else {
            folder
                .map(|folder| folder_label(&folder.role, &folder.name))
                .unwrap_or_else(|| "邮件".to_owned())
        };
        let total = if let Some(results) = self.search_results.as_ref() {
            results.len()
        } else {
            folder.map_or(mailbox.messages.len(), |folder| folder.total)
        };
        let unread = if let Some(results) = self.search_results.as_ref() {
            results.iter().filter(|message| message.unread).count()
        } else {
            folder.map_or(0, |folder| folder.unread)
        };
        let messages = self
            .search_results
            .clone()
            .unwrap_or_else(|| mailbox.messages.clone());
        let selected = mailbox.selected;

        let mut list = div().flex().flex_col().gap_1().px(px(10.)).py(px(10.));
        let mut last_group = String::new();
        if messages.is_empty() {
            list = list.child(
                div()
                    .pt(px(80.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_2()
                    .child(div().text_3xl().text_color(rgb(p.faint)).child("▤"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(p.muted))
                            .child(if search_mode {
                                "没有匹配的邮件"
                            } else {
                                "这个文件夹还没有邮件"
                            }),
                    ),
            );
        }
        for message in messages {
            let group = relative_group(&message.date);
            if group != last_group {
                list = list.child(
                    div()
                        .px(px(8.))
                        .pt(px(6.))
                        .pb(px(2.))
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(p.faint))
                        .child(group.clone()),
                );
                last_group = group;
            }
            let is_selected = selected == Some(message.id);
            let id = message.id;
            let unread = message.unread;
            let flagged = message.flagged;
            let (avatar_bg, avatar_fg) = avatar_colors(&message.sender);
            let initial = message
                .sender
                .trim()
                .chars()
                .next()
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "?".to_owned());
            list = list.child(
                div()
                    .id(("message", id as usize))
                    .w_full()
                    .rounded_xl()
                    .px(px(10.))
                    .py(px(12.))
                    .flex()
                    .items_start()
                    .gap_3()
                    .cursor_pointer()
                    .bg(if is_selected {
                        rgb(p.selected)
                    } else {
                        rgb(p.panel)
                    })
                    .hover(move |style| {
                        if is_selected {
                            style
                        } else {
                            style.bg(rgb(p.hover))
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.open_message(id, cx)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_1()
                            .child(
                                div()
                                    .size(px(36.))
                                    .rounded_full()
                                    .bg(rgb(avatar_bg))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(avatar_fg))
                                    .child(initial),
                            )
                            .when(unread, |column| {
                                column.child(div().size(px(6.)).rounded_full().bg(rgb(p.accent)))
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div().flex().items_center().gap_2().child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(if unread {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(rgb(p.text))
                                        .child(message.sender),
                                ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(if unread {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(rgb(if unread { p.text } else { p.muted }))
                                    .child(message.subject),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .line_clamp(2)
                                    .text_xs()
                                    .line_height(rems(1.45))
                                    .text_color(rgb(p.faint))
                                    .child(message.snippet),
                            ),
                    )
                    .child(
                        div()
                            .w(px(48.))
                            .flex()
                            .flex_col()
                            .items_end()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child(relative_date(&message.date)),
                            )
                            .child(
                                div()
                                    .id(("star", id as usize))
                                    .cursor_pointer()
                                    .text_lg()
                                    .text_color(rgb(if flagged { p.star } else { p.faint }))
                                    .hover(move |style| style.text_color(rgb(p.star)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.toggle_message_flag(id, !flagged, cx);
                                    }))
                                    .child(if flagged { "★" } else { "☆" }),
                            ),
                    ),
            );
        }

        let has_unread = unread > 0;
        div()
            .w(px(378.))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(p.panel))
            .border_r_1()
            .border_color(rgb(p.border))
            .child(
                div()
                    .h(px(74.))
                    .flex_shrink_0()
                    .px(px(18.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(p.text))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child(format!("共 {total} 封 · {unread} 封未读")),
                            ),
                    )
                    .when(!search_mode, |header| {
                        header.child(
                            div()
                                .id("mark-all-read")
                                .px(px(10.))
                                .py(px(6.))
                                .rounded_md()
                                .cursor_pointer()
                                .text_xs()
                                .text_color(rgb(if has_unread { p.accent_text } else { p.faint }))
                                .hover(move |style| style.bg(rgb(p.hover)))
                                .on_click(cx.listener(|this, _, _, cx| this.mark_all_read(cx)))
                                .child("全部已读"),
                        )
                    }),
            )
            .child(
                div()
                    .id("message-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .scrollbar_width(px(8.))
                    .child(list),
            )
    }

    fn reader_pane(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let Some(mailbox) = self.mailbox.as_ref() else {
            return div().flex_1().h_full().bg(rgb(p.panel));
        };
        let read = mailbox.read.clone();
        let read_error = mailbox.read_error.clone();
        let selected = mailbox.selected;

        let Some(read) = read else {
            let mut pane = div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .bg(rgb(p.panel));
            if let Some(error) = read_error {
                pane = pane.child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .child(div().text_3xl().text_color(rgb(p.faint)).child("!"))
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("无法显示这封邮件"),
                        )
                        .child(
                            div()
                                .max_w(px(420.))
                                .text_sm()
                                .text_color(rgb(p.muted))
                                .text_center()
                                .child(error),
                        ),
                );
            } else {
                pane = pane.child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .child(
                            div()
                                .size(px(76.))
                                .rounded_full()
                                .bg(rgb(p.panel_alt))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_3xl()
                                .text_color(rgb(p.faint))
                                .child("✉"),
                        )
                        .child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(p.text))
                                .child(if selected.is_some() {
                                    "正在读取邮件…"
                                } else {
                                    "选择一封邮件开始阅读"
                                }),
                        )
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(p.muted))
                                .child("邮件内容在本地解析，HTML 已被安全过滤"),
                        ),
                );
            }
            return pane;
        };

        let (avatar_bg, avatar_fg) = avatar_colors(&read.from_email);
        let initial = read
            .from
            .trim()
            .chars()
            .next()
            .map(|c| c.to_uppercase().to_string())
            .unwrap_or_else(|| "?".to_owned());
        let flag_label = if read.flagged {
            "取消旗标"
        } else {
            "添加旗标"
        };
        let id = read.id;

        let mut attachment_row = div().flex().flex_wrap().gap_3();
        for attachment in &read.attachments {
            let extension = attachment_extension(&attachment.name);
            let attachment_index = attachment.index;
            attachment_row =
                attachment_row.child(
                    div()
                        .id(("attachment", attachment_index))
                        .w(px(250.))
                        .p(px(12.))
                        .rounded_xl()
                        .border_1()
                        .border_color(rgb(p.border))
                        .bg(rgb(p.panel_alt))
                        .flex()
                        .items_center()
                        .gap_3()
                        .cursor_pointer()
                        .hover(move |style| style.border_color(rgb(p.accent)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.save_attachment(attachment_index, cx)
                        }))
                        .child(
                            div()
                                .size(px(40.))
                                .rounded_lg()
                                .bg(rgb(p.accent_soft))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(p.accent_text))
                                .child(extension),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .truncate()
                                        .text_sm()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(p.text))
                                        .child(attachment.name.clone()),
                                )
                                .child(div().text_xs().text_color(rgb(p.muted)).child(format!(
                                    "{} · {}",
                                    human_size(attachment.size),
                                    attachment.content_type
                                ))),
                        )
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(p.accent_text))
                                .child("保存"),
                        ),
                );
        }

        let mut meta = div().flex().flex_col().gap_1().child(
            div()
                .text_xs()
                .text_color(rgb(p.muted))
                .child(format!("收件人：{}", read.to)),
        );
        if !read.cc.trim().is_empty() {
            meta = meta.child(
                div()
                    .text_xs()
                    .text_color(rgb(p.muted))
                    .child(format!("抄送：{}", read.cc)),
            );
        }

        let mut toolbar = div()
            .h(px(54.))
            .flex_shrink_0()
            .px(px(12.))
            .flex()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(rgb(p.border));
        toolbar = toolbar
            .child(action_button(
                "mark-unread",
                "标为未读",
                false,
                p,
                cx.listener(|this, _, _, cx| this.mark_selected_unread(cx)),
            ))
            .child(action_button(
                "toggle-flag",
                flag_label,
                false,
                p,
                cx.listener(|this, _, _, cx| this.toggle_selected_flag(cx)),
            ))
            .child(action_button(
                "delete",
                "删除",
                true,
                p,
                cx.listener(|this, _, _, cx| this.delete_selected(cx)),
            ))
            .child(div().flex_1())
            .child(
                div()
                    .px(px(10.))
                    .py(px(4.))
                    .rounded_full()
                    .bg(rgb(if read.unread {
                        p.accent_soft
                    } else {
                        p.panel_alt
                    }))
                    .text_xs()
                    .text_color(rgb(if read.unread { p.accent_text } else { p.muted }))
                    .child(if read.unread { "未读" } else { "已读" }),
            )
            .child(
                div()
                    .id("close-reader")
                    .size(px(30.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .text_color(rgb(p.muted))
                    .hover(move |style| style.bg(rgb(p.hover)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(mailbox) = this.mailbox.as_mut() {
                            mailbox.read = None;
                            mailbox.selected = None;
                        }
                        this.status = "已收起阅读区".into();
                        cx.notify();
                    }))
                    .child("×"),
            );

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(p.panel))
            .child(toolbar)
            .child(
                div()
                    .id("reader-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .scrollbar_width(px(8.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .px(px(32.))
                            .py(px(28.))
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(760.))
                                    .flex()
                                    .flex_col()
                                    .gap_5()
                                    .child(
                                        div()
                                            .flex()
                                            .items_start()
                                            .justify_between()
                                            .gap_6()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_2xl()
                                                    .line_height(rems(1.3))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(p.text))
                                                    .child(read.subject.clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(p.muted))
                                                    .child(full_date(&read.date)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_3()
                                            .child(
                                                div()
                                                    .size(px(42.))
                                                    .rounded_full()
                                                    .bg(rgb(avatar_bg))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .text_sm()
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(rgb(avatar_fg))
                                                    .child(initial),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .flex_col()
                                                    .gap_1()
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_baseline()
                                                            .gap_2()
                                                            .child(
                                                                div()
                                                                    .text_sm()
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(rgb(p.text))
                                                                    .child(read.from.clone()),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_xs()
                                                                    .text_color(rgb(p.muted))
                                                                    .child(format!(
                                                                        "<{}>",
                                                                        read.from_email
                                                                    )),
                                                            ),
                                                    )
                                                    .child(meta),
                                            ),
                                    )
                                    .child(div().h(px(1.)).bg(rgb(p.border)))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_size(px(15.))
                                            .line_height(rems(1.7))
                                            .text_color(rgb(p.text))
                                            .whitespace_normal()
                                            .child(if read.body.trim().is_empty() {
                                                "（这封邮件没有可显示的文本内容）".to_owned()
                                            } else {
                                                read.body.clone()
                                            }),
                                    )
                                    .when(!read.attachments.is_empty(), |content| {
                                        content
                                            .child(div().h(px(1.)).bg(rgb(p.border)))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(p.text))
                                                    .child(format!(
                                                        "附件 · {}",
                                                        read.attachments.len()
                                                    )),
                                            )
                                            .child(attachment_row)
                                    })
                                    .child(div().h(px(1.)).bg(rgb(p.border)))
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .id("reply")
                                                    .h(px(36.))
                                                    .px(px(16.))
                                                    .rounded_lg()
                                                    .bg(rgb(p.accent))
                                                    .flex()
                                                    .items_center()
                                                    .gap_2()
                                                    .cursor_pointer()
                                                    .text_sm()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(gpui::white())
                                                    .hover(move |style| {
                                                        style.bg(rgb(p.accent_hover))
                                                    })
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.reply_to_selected(window, cx)
                                                    }))
                                                    .child("回复"),
                                            )
                                            .child(
                                                div()
                                                    .id("forward")
                                                    .h(px(36.))
                                                    .px(px(16.))
                                                    .rounded_lg()
                                                    .border_1()
                                                    .border_color(rgb(p.border))
                                                    .flex()
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .text_sm()
                                                    .text_color(rgb(p.text))
                                                    .hover(move |style| style.bg(rgb(p.hover)))
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.forward_selected(window, cx)
                                                    }))
                                                    .child("转发"),
                                            )
                                            .child(div().flex_1())
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(p.faint))
                                                    .child(format!("本地邮件 #{id} · HTML 已过滤")),
                                            ),
                                    )
                                    .child(div().h(px(24.))),
                            ),
                    ),
            )
    }

    fn status_bar(&self, p: Palette) -> Div {
        div()
            .h(px(30.))
            .flex_shrink_0()
            .px(px(20.))
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(p.sidebar))
            .border_t_1()
            .border_color(rgb(p.border))
            .text_xs()
            .text_color(rgb(p.muted))
            .child(self.status.clone())
            .child("Corvid · Rust + GPUI")
    }
}

impl Render for CorvidApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = if self.dark {
            Palette::DARK
        } else {
            Palette::LIGHT
        };

        if let Some(fatal) = self.fatal.clone() {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(rgb(p.canvas))
                .font_family(font_family())
                .text_color(rgb(p.text))
                .child(
                    div()
                        .w(px(460.))
                        .p(px(28.))
                        .rounded_xl()
                        .bg(rgb(p.panel))
                        .border_1()
                        .border_color(rgb(p.border))
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .text_xl()
                                .font_weight(FontWeight::BOLD)
                                .child("无法启动 Corvid"),
                        )
                        .child(div().text_sm().text_color(rgb(p.muted)).child(fatal)),
                )
                .into_any_element();
        }

        if self.view == Page::Settings {
            return self.render_settings_page(p, cx).into_any_element();
        }
        if self.view == Page::Compose {
            return self.render_compose_page(p, cx).into_any_element();
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(p.canvas))
            .font_family(font_family())
            .text_sm()
            .text_color(rgb(p.text))
            .child(self.top_bar(p, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.sidebar(p, cx))
                    .child(self.list_pane(p, cx))
                    .child(self.reader_pane(p, cx)),
            )
            .child(self.status_bar(p))
            .into_any_element()
    }
}

fn action_button(
    id: &'static str,
    label: &'static str,
    danger: bool,
    p: Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(30.))
        .px(px(10.))
        .rounded_md()
        .flex()
        .items_center()
        .cursor_pointer()
        .text_xs()
        .text_color(rgb(if danger { p.danger } else { p.muted }))
        .hover(move |style| {
            style
                .bg(rgb(if danger { p.danger_soft } else { p.hover }))
                .text_color(rgb(if danger { p.danger } else { p.text }))
        })
        .on_click(on_click)
        .child(label)
}

fn font_family() -> &'static str {
    if cfg!(target_os = "linux") {
        "Noto Sans CJK SC"
    } else if cfg!(target_os = "macos") {
        "PingFang SC"
    } else if cfg!(target_os = "windows") {
        "Microsoft YaHei UI"
    } else {
        "sans-serif"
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

fn folder_view(folder: Folder, messages: &[StoredMessage]) -> FolderView {
    FolderView {
        id: folder.id,
        name: folder.name,
        role: folder.role,
        unread: messages
            .iter()
            .filter(|message| !has_flag(&message.flags, "\\Seen"))
            .count(),
        total: messages.len(),
    }
}

fn folder_label(role: &str, name: &str) -> String {
    match role {
        "inbox" => "收件箱",
        "sent" => "已发送",
        "drafts" => "草稿箱",
        "trash" => "垃圾箱",
        "archive" => "存档",
        "junk" => "垃圾邮件",
        _ => name,
    }
    .to_owned()
}

fn folder_icon(role: &str) -> &'static str {
    match role {
        "inbox" => "▤",
        "sent" => "➤",
        "drafts" => "✎",
        "trash" => "⌫",
        "archive" => "▦",
        "junk" => "⚑",
        _ => "▸",
    }
}

fn has_flag(flags: &[String], wanted: &str) -> bool {
    flags.iter().any(|flag| flag.eq_ignore_ascii_case(wanted))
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

fn short_snippet(text: &str) -> String {
    let body = text
        .lines()
        .skip(1)
        .filter(|line| !line.trim().is_empty() && !line.contains('@'))
        .collect::<Vec<_>>()
        .join(" ");
    let collapsed = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut snippet: String = collapsed.chars().take(180).collect();
    if collapsed.chars().count() > 180 {
        snippet.push('…');
    }
    if snippet.is_empty() {
        "（无文本预览）".to_owned()
    } else {
        snippet
    }
}

fn message_view(message: &StoredMessage) -> MessageView {
    let (sender, _) = display_name(&message.from);
    MessageView {
        id: message.id,
        sender,
        subject: message.subject.clone(),
        snippet: short_snippet(&message.search_text),
        date: message.date.clone().unwrap_or_default(),
        unread: !has_flag(&message.flags, "\\Seen"),
        flagged: has_flag(&message.flags, "\\Flagged"),
    }
}

fn read_view(store: &Store, message: &StoredMessage) -> Result<ReadView, String> {
    let raw = store.load_eml(message).map_err(|error| error.to_string())?;
    let parsed = parse(&raw).map_err(|error| error.to_string())?;
    let sanitized_text = parsed
        .body_html
        .as_deref()
        .map(|html| sanitize_html(html).text);
    let body = parsed.body_text.or(sanitized_text).unwrap_or_default();
    let (from, from_email) = display_name(&parsed.from);
    Ok(ReadView {
        id: message.id,
        subject: parsed.subject,
        from,
        from_email,
        to: parsed
            .to
            .iter()
            .map(|address| address.email.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        cc: parsed
            .cc
            .iter()
            .map(|address| address.email.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        date: parsed.date.unwrap_or_default(),
        body,
        attachments: parsed
            .attachments
            .iter()
            .enumerate()
            .map(|(index, attachment)| AttachmentView {
                index,
                name: attachment.name.clone(),
                content_type: attachment.content_type.clone(),
                size: attachment.size,
            })
            .collect(),
        unread: !has_flag(&message.flags, "\\Seen"),
        flagged: has_flag(&message.flags, "\\Flagged"),
    })
}

fn relative_group(raw: &str) -> String {
    let Ok(timestamp) = raw.parse::<Timestamp>() else {
        return "更早".to_owned();
    };
    let date = timestamp.to_zoned(TimeZone::system()).date();
    let today = Zoned::now().date();
    if date == today {
        "今天".to_owned()
    } else if date == today.yesterday().unwrap_or(today) {
        "昨天".to_owned()
    } else if date.year() == today.year() {
        "更早".to_owned()
    } else {
        "往年".to_owned()
    }
}

fn relative_date(raw: &str) -> String {
    let Ok(timestamp) = raw.parse::<Timestamp>() else {
        return raw.to_owned();
    };
    let zoned = timestamp.to_zoned(TimeZone::system());
    let date = zoned.date();
    let today = Zoned::now().date();
    if date == today {
        zoned.strftime("%H:%M").to_string()
    } else if date == today.yesterday().unwrap_or(today) {
        "昨天".to_owned()
    } else if date.year() == today.year() {
        zoned.strftime("%m月%d日").to_string()
    } else {
        zoned.strftime("%Y/%m/%d").to_string()
    }
}

fn full_date(raw: &str) -> String {
    let Ok(timestamp) = raw.parse::<Timestamp>() else {
        return raw.to_owned();
    };
    timestamp
        .to_zoned(TimeZone::system())
        .strftime("%Y年%m月%d日 %H:%M")
        .to_string()
}

fn human_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
    }
}

fn attachment_extension(name: &str) -> String {
    std::path::Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_uppercase())
        .filter(|extension| extension.len() <= 5)
        .unwrap_or_else(|| "FILE".to_owned())
}

fn main() {
    application()
        .with_assets(gpui_kit::assets::Assets)
        .run(|cx: &mut App| {
            gpui_kit::init(cx);
            let bounds = Bounds::centered(None, size(px(1360.), px(860.)), cx);
            gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Corvid 邮件".into()),
                        ..Default::default()
                    }),
                    app_id: Some("corvid".to_owned()),
                    window_min_size: Some(size(px(1080.), px(640.))),
                    ..Default::default()
                },
                cx,
                |window, cx| cx.new(|cx| CorvidApp::new(window, cx)),
            )
            .detach_and_log_err(cx);
            cx.activate(true);
        });
}

#[cfg(test)]
mod tests {
    use super::{
        attachment_extension, demo, folder_label, has_flag, human_size, read_view, short_snippet,
    };
    use corvid_core_store::Store;

    #[test]
    fn demo_mailbox_uses_the_real_store() {
        let directory = tempfile::tempdir().expect("temp dir");
        let store = Store::open(
            directory.path().join("mail.db"),
            directory.path().join("eml"),
        )
        .expect("store");
        assert!(demo::seed_if_empty(&store).expect("seed"));
        assert!(!demo::seed_if_empty(&store).expect("second seed is a no-op"));

        let account = store
            .list_accounts()
            .expect("accounts")
            .into_iter()
            .next()
            .expect("demo account");
        let folders = store.list_folders(account.id).expect("folders");
        let inbox = folders
            .iter()
            .find(|folder| folder.role == "inbox")
            .expect("inbox");
        let messages = store.list_messages(inbox.id, 100).expect("messages");
        assert_eq!(messages.len(), 8);
        assert_eq!(
            messages
                .iter()
                .filter(|message| !has_flag(&message.flags, "\\Seen"))
                .count(),
            3
        );

        let design = messages
            .iter()
            .find(|message| message.subject.contains("设计评审"))
            .expect("design message");
        let read = read_view(&store, design).expect("read view");
        assert_eq!(read.attachments.len(), 2);
        assert!(read.body.contains("议程"));
    }

    #[test]
    fn list_helpers_strip_headers_and_format_sizes() {
        assert_eq!(
            short_snippet("Subject\nAlice alice@example.test\nHello body."),
            "Hello body."
        );
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(attachment_extension("report.tar.gz"), "GZ");
        assert_eq!(attachment_extension("no-extension"), "FILE");
        assert_eq!(folder_label("inbox", "Inbox"), "收件箱");
    }
}
