//! Mailbox features for the GPUI shell: search, account settings, background sync/watch,
//! compose/send, and attachment saving.
//!
//! Everything here still goes through the shared core crates. UI state only holds entity handles,
//! message summaries, and short status strings; passwords are read from the OS keychain as late
//! as possible and are passed to worker threads without being written anywhere.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::Duration;

use corvid_core_mail::{OutgoingMessage, Security, build as build_message};
use corvid_core_secrets::SecretStore;
use corvid_core_security::safe_file_name;
use corvid_core_store::send::send_and_save;
use corvid_core_store::sync::{sync_account, watch_account_until};
use corvid_core_store::{ImapSettings, SmtpSettings};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::prelude::*;
use gpui_kit::*;

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Mailbox,
    Settings,
    Compose,
}

pub(crate) struct SettingsForm {
    pub(crate) email: Entity<InputState>,
    pub(crate) display_name: Entity<InputState>,
    pub(crate) imap_host: Entity<InputState>,
    pub(crate) imap_port: Entity<InputState>,
    pub(crate) imap_user: Entity<InputState>,
    pub(crate) smtp_host: Entity<InputState>,
    pub(crate) smtp_port: Entity<InputState>,
    pub(crate) smtp_user: Entity<InputState>,
    pub(crate) password: Entity<InputState>,
    pub(crate) imap_security: Security,
    pub(crate) smtp_security: Security,
}

pub(crate) struct ComposeForm {
    pub(crate) to: Entity<InputState>,
    pub(crate) cc: Entity<InputState>,
    pub(crate) subject: Entity<InputState>,
    pub(crate) body: Entity<TextareaState>,
    pub(crate) sending: bool,
}

pub(crate) struct SyncTask {
    rx: Receiver<SyncEvent>,
    stop: Arc<AtomicBool>,
    pub(crate) watching: bool,
}

impl SyncTask {
    pub(crate) fn watching(&self) -> bool {
        self.watching
    }
}

enum SyncEvent {
    Progress(String),
    Finished(Result<String, String>),
}

pub(crate) struct SendTaskHandle {
    rx: Receiver<Result<String, String>>,
}

impl CorvidApp {
    pub(crate) fn new_search_input(
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("搜索邮件、发件人或主题（回车）")
                .clean_on_escape()
        })
    }

    pub(crate) fn sync_component_theme(&self, cx: &mut App) {
        Theme::change(
            if self.dark {
                ThemeMode::Dark
            } else {
                ThemeMode::Light
            },
            None,
            cx,
        );
    }

    pub(crate) fn on_search_event(&mut self, event: &InputEvent, cx: &mut Context<Self>) {
        match event {
            InputEvent::PressEnter { .. } => self.run_search(cx),
            InputEvent::Change
                if self.search_input.read(cx).value().trim().is_empty()
                    && self.search_results.is_some() =>
            {
                self.clear_search_state(cx);
            }
            _ => {}
        }
    }

    pub(crate) fn run_search(&mut self, cx: &mut Context<Self>) {
        let query = self.search_input.read(cx).value().trim().to_owned();
        if query.is_empty() {
            return;
        }
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let Some(account_id) = self.mailbox.as_ref().map(|mailbox| mailbox.account.id) else {
            return;
        };
        let results = match store.search_messages(&query, 200) {
            Ok(messages) => messages
                .iter()
                .filter(|message| message.account_id == account_id)
                .map(message_view)
                .collect::<Vec<_>>(),
            Err(error) => {
                self.status = format!("搜索失败：{error}").into();
                cx.notify();
                return;
            }
        };
        let selected = results.first().map(|message| message.id);
        self.search_results = Some(results);
        self.search_query = query.clone();
        if let Some(mailbox) = self.mailbox.as_mut() {
            mailbox.selected = selected;
        }
        self.load_read(selected);
        self.status = format!("搜索“{query}”：{} 封邮件", self.search_count()).into();
        cx.notify();
    }

    pub(crate) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.search_results.is_none() {
            return;
        }
        let input = self.search_input.clone();
        input.update(cx, |input, cx| input.set_value("", window, cx));
        self.clear_search_state(cx);
    }

    fn clear_search_state(&mut self, cx: &mut Context<Self>) {
        if self.search_results.take().is_none() {
            return;
        }
        self.search_query.clear();
        let folder = self.mailbox.as_ref().and_then(|mailbox| mailbox.folder_id);
        self.load(folder, None);
        self.status = "已清除搜索".into();
        cx.notify();
    }

    pub(crate) fn search_count(&self) -> usize {
        self.search_results.as_ref().map_or(0, Vec::len)
    }

    fn current_account_id(&self) -> Option<i64> {
        self.mailbox.as_ref().map(|mailbox| mailbox.account.id)
    }

    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let Some(account_id) = self.current_account_id() else {
            return;
        };
        let account = match store.list_accounts() {
            Ok(accounts) => accounts
                .into_iter()
                .find(|account| account.id == account_id),
            Err(error) => {
                self.status = format!("读取账户失败：{error}").into();
                cx.notify();
                return;
            }
        };
        let Some(account) = account else {
            return;
        };
        let imap = store.get_imap_settings(account_id).ok().flatten();
        let smtp = store.get_smtp_settings(account_id).ok().flatten();
        let form = SettingsForm::new(window, cx, &account, imap.as_ref(), smtp.as_ref());
        let email_focus = form.email.read(cx).focus_handle(cx).clone();
        self.settings = Some(form);
        self.view = Page::Settings;
        self.status = "账户设置只保存在本机；密码写入系统钥匙串".into();
        window.focus(&email_focus, cx);
        cx.notify();
    }

    pub(crate) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings = None;
        self.view = Page::Mailbox;
        self.status = "已取消账户设置".into();
        cx.notify();
    }

    pub(crate) fn save_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.settings.as_ref() else {
            return;
        };
        let email = input_value(&form.email, cx);
        let display_name = input_value(&form.display_name, cx);
        let imap_host = input_value(&form.imap_host, cx);
        let imap_port = input_value(&form.imap_port, cx);
        let imap_user = input_value(&form.imap_user, cx);
        let smtp_host = input_value(&form.smtp_host, cx);
        let smtp_port = input_value(&form.smtp_port, cx);
        let smtp_user = input_value(&form.smtp_user, cx);
        let password = form.password.read(cx).value().to_string();
        let imap_security = form.imap_security;
        let smtp_security = form.smtp_security;

        let validated = (|| -> Result<(), String> {
            if email.is_empty() || !email.contains('@') || email.contains(['\r', '\n', ' ']) {
                return Err("请输入有效的邮箱地址".to_owned());
            }
            if display_name.contains(['\r', '\n']) {
                return Err("显示名不能包含换行".to_owned());
            }
            if imap_host.is_empty() {
                return Err("请输入 IMAP 服务器地址".to_owned());
            }
            let imap_port = parse_port(&imap_port).ok_or("请输入有效的 IMAP 端口")?;
            if imap_security == Security::Plaintext && !is_loopback_host(&imap_host) {
                return Err("IMAP 明文连接只允许本机回环地址".to_owned());
            }
            if !smtp_host.is_empty() {
                let smtp_port = parse_port(&smtp_port).ok_or("请输入有效的 SMTP 端口")?;
                if smtp_security == Security::Plaintext && !is_loopback_host(&smtp_host) {
                    return Err("SMTP 明文连接只允许本机回环地址".to_owned());
                }
                let _ = smtp_port;
            }
            let _ = imap_port;
            Ok(())
        })();
        if let Err(error) = validated {
            self.status = error.into();
            cx.notify();
            return;
        }

        let account_id = self.current_account_id().unwrap_or_default();
        let imap_port = parse_port(&imap_port).unwrap_or(993);
        let smtp_port = if smtp_host.is_empty() {
            0
        } else {
            parse_port(&smtp_port).unwrap_or(465)
        };
        let imap_user = if imap_user.is_empty() {
            email.clone()
        } else {
            imap_user
        };

        let Some(store) = self.store.as_ref() else {
            return;
        };
        let result = (|| -> Result<(), String> {
            store
                .update_account(account_id, &email, &display_name)
                .map_err(|error| error.to_string())?;
            store
                .set_imap_settings(
                    account_id,
                    &imap_host,
                    imap_port,
                    security_label(imap_security),
                    &imap_user,
                )
                .map_err(|error| error.to_string())?;
            store
                .set_smtp_settings(
                    account_id,
                    &smtp_host,
                    smtp_port,
                    security_label(smtp_security),
                    &smtp_user,
                )
                .map_err(|error| error.to_string())?;
            if !password.is_empty() {
                self.secrets
                    .set(account_id, &password)
                    .map_err(|error| format!("设置已保存，但密码写入钥匙串失败：{error}"))?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.settings = None;
                self.view = Page::Mailbox;
                self.search_results = None;
                self.search_query.clear();
                let input = self.search_input.clone();
                input.update(cx, |input, cx| input.set_value("", window, cx));
                self.load(None, None);
                self.status = "账户设置已保存".into();
            }
            Err(error) => self.status = error.into(),
        }
        cx.notify();
    }

    pub(crate) fn start_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync_task.is_some() {
            self.status = "已有同步或监视任务在运行".into();
            cx.notify();
            return;
        }
        let context = match self.sync_context() {
            Ok(context) => context,
            Err(error) => {
                self.status = error.into();
                self.open_settings(window, cx);
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (db_path, eml_dir) = (self.db_path.clone(), self.eml_dir.clone());
        let SyncContext {
            account_id,
            folder_id,
            settings,
            password,
            mailbox,
        } = context;
        self.sync_task = Some(SyncTask {
            rx,
            stop,
            watching: false,
        });
        self.status = format!("正在同步 {mailbox}…").into();
        thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let store = Store::open(&db_path, &eml_dir)
                    .map_err(|error| format!("打开邮件库失败：{error}"))?;
                let report = sync_account(
                    &store, account_id, folder_id, &settings, &password, &mailbox, 100,
                )
                .map_err(|error| error.to_string())?;
                Ok(format!(
                    "同步完成：获取 {} 封，导入 {} 封，旗标 {} 条{}",
                    report.fetched,
                    report.imported,
                    report.flags_synced,
                    if report.failed.is_empty() {
                        String::new()
                    } else {
                        format!("，失败 {} 封", report.failed.len())
                    }
                ))
            })();
            let _ = tx.send(SyncEvent::Finished(result));
        });
        cx.notify();
    }

    pub(crate) fn toggle_watch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(task) = self.sync_task.as_ref() {
            if task.watching {
                task.stop.store(true, Ordering::Relaxed);
                self.status = "正在停止监视…".into();
            } else {
                self.status = "同步任务仍在进行，请稍候".into();
            }
            cx.notify();
            return;
        }
        let context = match self.sync_context() {
            Ok(context) => context,
            Err(error) => {
                self.status = error.into();
                self.open_settings(window, cx);
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let (db_path, eml_dir) = (self.db_path.clone(), self.eml_dir.clone());
        let SyncContext {
            account_id,
            folder_id,
            settings,
            password,
            mailbox,
        } = context;
        self.sync_task = Some(SyncTask {
            rx,
            stop,
            watching: true,
        });
        self.status = format!("正在监视 {mailbox}；收到新邮件会自动刷新").into();
        thread::spawn(move || {
            let tx_progress = tx.clone();
            let result = (|| -> Result<String, String> {
                let store = Store::open(&db_path, &eml_dir)
                    .map_err(|error| format!("打开邮件库失败：{error}"))?;
                let report = watch_account_until(
                    &store,
                    account_id,
                    folder_id,
                    &settings,
                    &password,
                    &mailbox,
                    100,
                    None,
                    &|| stop_thread.load(Ordering::Relaxed),
                    &mut |report| {
                        let imported = report.initial.imported
                            + report
                                .updates
                                .iter()
                                .map(|update| update.imported)
                                .sum::<usize>();
                        let _ = tx_progress.send(SyncEvent::Progress(format!(
                            "监视中：{} 个事件，导入 {} 封",
                            report.events, imported
                        )));
                    },
                )
                .map_err(|error| error.to_string())?;
                Ok(format!(
                    "监视已停止：{} 个事件，{} 次超时",
                    report.events, report.timeouts
                ))
            })();
            let _ = tx.send(SyncEvent::Finished(result));
        });
        cx.notify();
    }

    fn sync_context(&self) -> Result<SyncContext, String> {
        let store = self.store.as_ref().ok_or("邮件库未打开")?;
        let mailbox = self.mailbox.as_ref().ok_or("没有可同步的账户")?;
        let account_id = mailbox.account.id;
        let folder_id = mailbox.folder_id.ok_or("请选择一个文件夹")?;
        let folder = mailbox
            .folders
            .iter()
            .find(|folder| folder.id == folder_id)
            .ok_or("找不到当前文件夹")?;
        let imap = store
            .get_imap_settings(account_id)
            .map_err(|error| error.to_string())?
            .ok_or("请先在账户设置中填写 IMAP 服务器")?;
        if imap.host.is_empty() {
            return Err("请先在账户设置中填写 IMAP 服务器".to_owned());
        }
        let password = self
            .secrets
            .get(account_id)
            .map_err(|error| format!("读取钥匙串失败：{error}"))?
            .filter(|password| !password.is_empty())
            .ok_or("请先在账户设置中保存邮箱密码")?;
        let mailbox_name = if folder.role == "inbox" {
            "INBOX".to_owned()
        } else {
            folder.name.clone()
        };
        Ok(SyncContext {
            account_id,
            folder_id,
            settings: imap,
            password,
            mailbox: mailbox_name,
        })
    }

    pub(crate) fn drain_background(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        let mut reload = false;
        let mut events = Vec::new();
        if let Some(task) = self.sync_task.as_ref() {
            loop {
                match task.rx.try_recv() {
                    Ok(event) => {
                        let was_finished = matches!(event, SyncEvent::Finished(_));
                        events.push(event);
                        if was_finished {
                            break;
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        if !events
                            .iter()
                            .any(|event| matches!(event, SyncEvent::Finished(_)))
                        {
                            events.push(SyncEvent::Finished(Err("后台任务意外结束".to_owned())));
                        }
                        break;
                    }
                }
            }
        }
        let mut finished = false;
        for event in events {
            match event {
                SyncEvent::Progress(status) => {
                    self.status = status.into();
                    changed = true;
                    reload = true;
                }
                SyncEvent::Finished(result) => {
                    finished = true;
                    changed = true;
                    match result {
                        Ok(status) => {
                            self.status = status.into();
                            if let Some(mailbox) = self.mailbox.as_ref() {
                                let folder = mailbox.folder_id;
                                let selected = mailbox.selected;
                                self.load(folder, selected);
                            }
                        }
                        Err(error) => self.status = format!("同步失败：{error}").into(),
                    }
                }
            }
        }
        if finished {
            self.sync_task = None;
        } else if reload && let Some(mailbox) = self.mailbox.as_ref() {
            let folder = mailbox.folder_id;
            let selected = mailbox.selected;
            self.load(folder, selected);
        }

        let mut send_result = None;
        if let Some(task) = self.send_task.as_ref() {
            match task.rx.try_recv() {
                Ok(result) => send_result = Some(result),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    send_result = Some(Err("发送任务意外结束".to_owned()));
                }
            }
        }
        if let Some(result) = send_result {
            changed = true;
            self.send_task = None;
            if let Some(compose) = self.compose.as_mut() {
                compose.sending = false;
            }
            match result {
                Ok(status) => {
                    self.compose = None;
                    self.view = Page::Mailbox;
                    let folder = self.mailbox.as_ref().and_then(|mailbox| mailbox.folder_id);
                    let selected = self.mailbox.as_ref().and_then(|mailbox| mailbox.selected);
                    self.reload_after_mutation(folder, selected, cx);
                    self.status = status.into();
                }
                Err(error) => self.status = format!("发送失败：{error}").into(),
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub(crate) fn start_background_pump(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                if this
                    .update(cx, |this, cx| this.drain_background(cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn open_compose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_compose_prefill(ComposePrefill::default(), window, cx);
    }

    pub(crate) fn open_compose_prefill(
        &mut self,
        prefill: ComposePrefill,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let form = ComposeForm::new(window, cx, prefill);
        let focus = form.to.read(cx).focus_handle(cx).clone();
        self.compose = Some(form);
        self.view = Page::Compose;
        self.status = "写信：纯文本邮件，发送前请确认收件人".into();
        window.focus(&focus, cx);
        cx.notify();
    }

    pub(crate) fn close_compose(&mut self, cx: &mut Context<Self>) {
        self.compose = None;
        self.view = Page::Mailbox;
        self.status = "已关闭写信窗口".into();
        cx.notify();
    }

    pub(crate) fn reply_to_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(read) = self
            .mailbox
            .as_ref()
            .and_then(|mailbox| mailbox.read.as_ref())
        else {
            return;
        };
        let subject = read.subject.clone();
        let body = format!(
            "\n\n\n--- 原始邮件 ---\n发件人：{} <{}>\n日期：{}\n\n{}",
            read.from, read.from_email, read.date, read.body
        );
        let prefill = ComposePrefill {
            to: read.from_email.clone(),
            cc: String::new(),
            subject: if subject.to_lowercase().starts_with("re:") {
                subject
            } else {
                format!("Re: {subject}")
            },
            body,
        };
        self.open_compose_prefill(prefill, window, cx);
    }

    pub(crate) fn forward_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(read) = self
            .mailbox
            .as_ref()
            .and_then(|mailbox| mailbox.read.as_ref())
        else {
            return;
        };
        let subject = read.subject.clone();
        let body = format!(
            "\n\n\n--- 转发邮件 ---\n发件人：{} <{}>\n收件人：{}\n日期：{}\n主题：{}\n\n{}",
            read.from, read.from_email, read.to, read.date, read.subject, read.body
        );
        let prefill = ComposePrefill {
            to: String::new(),
            cc: String::new(),
            subject: if subject.to_lowercase().starts_with("fwd:") {
                subject
            } else {
                format!("Fwd: {subject}")
            },
            body,
        };
        self.open_compose_prefill(prefill, window, cx);
    }

    pub(crate) fn send_compose(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.compose.as_ref() else {
            return;
        };
        if form.sending {
            return;
        }
        let to = input_value(&form.to, cx);
        let cc = input_value(&form.cc, cx);
        let subject = input_value(&form.subject, cx);
        let body = textarea_value(&form.body, cx);

        let result = (|| -> Result<PreparedSend, String> {
            let store = self.store.as_ref().ok_or("邮件库未打开")?;
            let mailbox = self.mailbox.as_ref().ok_or("没有账户")?;
            let account_id = mailbox.account.id;
            let smtp = store
                .get_smtp_settings(account_id)
                .map_err(|error| error.to_string())?
                .ok_or("请先在账户设置中填写 SMTP 服务器")?;
            if smtp.host.is_empty() {
                return Err("请先在账户设置中填写 SMTP 服务器".to_owned());
            }
            let security = security_from_label(&smtp.security)
                .ok_or_else(|| format!("未知的 SMTP 加密方式：{}", smtp.security))?;
            if security == Security::Plaintext && !is_loopback_host(&smtp.host) {
                return Err("SMTP 明文连接只允许本机回环地址".to_owned());
            }
            let to_addresses = split_addresses(&to);
            let cc_addresses = split_addresses(&cc);
            if to_addresses.is_empty() {
                return Err("请输入至少一个收件人".to_owned());
            }
            let recipients: Vec<String> = to_addresses
                .iter()
                .chain(cc_addresses.iter())
                .map(|address| bare_address(address))
                .collect();
            if recipients.is_empty() || recipients.iter().any(String::is_empty) {
                return Err("收件人地址不能为空".to_owned());
            }
            let password = if smtp.username.is_empty() {
                String::new()
            } else {
                self.secrets
                    .get(account_id)
                    .map_err(|error| format!("读取钥匙串失败：{error}"))?
                    .filter(|password| !password.is_empty())
                    .ok_or("SMTP 需要密码，请先在账户设置中保存密码")?
            };
            let envelope_from = mailbox.account.address.clone();
            let from = if mailbox.account.display_name.trim().is_empty() {
                envelope_from.clone()
            } else {
                format!(
                    "{} <{}>",
                    mailbox.account.display_name, mailbox.account.address
                )
            };
            let outgoing = OutgoingMessage {
                from: from.clone(),
                to: to_addresses,
                cc: cc_addresses,
                subject: if subject.trim().is_empty() {
                    "（无主题）".to_owned()
                } else {
                    subject
                },
                date: Some(now_rfc2822()),
                message_id: Some(new_message_id()),
                body_text: body,
                body_html: None,
                attachments: Vec::new(),
            };
            let raw = build_message(&outgoing).map_err(|error| error.to_string())?;
            Ok(PreparedSend {
                account_id,
                smtp,
                security,
                password,
                envelope_from,
                recipients,
                raw,
            })
        })();

        let prepared = match result {
            Ok(value) => value,
            Err(error) => {
                self.status = error.into();
                cx.notify();
                return;
            }
        };
        let (tx, rx) = mpsc::channel();
        let (db_path, eml_dir) = (self.db_path.clone(), self.eml_dir.clone());
        if let Some(form) = self.compose.as_mut() {
            form.sending = true;
        }
        self.send_task = Some(SendTaskHandle { rx });
        self.status = "正在通过 SMTP 发送…".into();
        thread::spawn(move || {
            let result = (|| -> Result<String, String> {
                let store = Store::open(&db_path, &eml_dir)
                    .map_err(|error| format!("打开邮件库失败：{error}"))?;
                send_and_save(
                    &store,
                    prepared.account_id,
                    &prepared.smtp,
                    prepared.security,
                    &prepared.password,
                    &prepared.envelope_from,
                    &prepared.recipients,
                    &prepared.raw,
                )
                .map_err(|error| error.to_string())?;
                Ok("邮件已发送，并保存到已发送文件夹".to_owned())
            })();
            let _ = tx.send(result);
        });
        cx.notify();
    }

    pub(crate) fn save_compose_draft(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.compose.as_ref() else {
            return;
        };
        let to = input_value(&form.to, cx);
        let cc = input_value(&form.cc, cx);
        let subject = input_value(&form.subject, cx);
        let body = textarea_value(&form.body, cx);
        let result = (|| -> Result<(), String> {
            let store = self.store.as_ref().ok_or("邮件库未打开")?;
            let mailbox = self.mailbox.as_ref().ok_or("没有账户")?;
            let account_id = mailbox.account.id;
            let drafts = store
                .ensure_folder(account_id, "Drafts", "drafts")
                .map_err(|error| error.to_string())?;
            let envelope_from = mailbox.account.address.clone();
            let from = if mailbox.account.display_name.trim().is_empty() {
                envelope_from.clone()
            } else {
                format!(
                    "{} <{}>",
                    mailbox.account.display_name, mailbox.account.address
                )
            };
            let outgoing = OutgoingMessage {
                from,
                to: split_addresses(&to),
                cc: split_addresses(&cc),
                subject,
                date: Some(now_rfc2822()),
                message_id: Some(new_message_id()),
                body_text: body,
                body_html: None,
                attachments: Vec::new(),
            };
            let raw = build_message(&outgoing).map_err(|error| error.to_string())?;
            let id = store
                .import_eml(account_id, drafts, &raw)
                .map_err(|error| error.to_string())?;
            let message = store
                .get_message(id)
                .map_err(|error| error.to_string())?
                .ok_or("草稿写入后找不到记录")?;
            let mut flags = message.flags;
            if !has_flag(&flags, "\\Seen") {
                flags.push("\\Seen".to_owned());
            }
            store
                .set_flags(id, &flags)
                .map_err(|error| error.to_string())?;
            Ok(())
        })();
        match result {
            Ok(()) => {
                self.compose = None;
                self.view = Page::Mailbox;
                let folder = self.mailbox.as_ref().and_then(|mailbox| mailbox.folder_id);
                let selected = self.mailbox.as_ref().and_then(|mailbox| mailbox.selected);
                self.reload_after_mutation(folder, selected, cx);
                self.status = "草稿已保存到草稿箱".into();
            }
            Err(error) => self.status = format!("保存草稿失败：{error}").into(),
        }
        cx.notify();
    }

    pub(crate) fn save_attachment(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(store) = self.store.as_ref() else {
            return;
        };
        let Some(read) = self
            .mailbox
            .as_ref()
            .and_then(|mailbox| mailbox.read.as_ref())
        else {
            return;
        };
        let message_id = read.id;
        let Some(message) = store.get_message(message_id).ok().flatten() else {
            return;
        };
        let raw = match store.load_eml(&message) {
            Ok(raw) => raw,
            Err(error) => {
                self.status = format!("读取附件失败：{error}").into();
                cx.notify();
                return;
            }
        };
        let parsed = match parse(&raw) {
            Ok(parsed) => parsed,
            Err(error) => {
                self.status = format!("解析附件失败：{error}").into();
                cx.notify();
                return;
            }
        };
        let Some(attachment) = parsed.attachments.get(index) else {
            return;
        };
        let name = attachment.name.clone();
        let data = attachment.data.clone();
        let dir = downloads_dir();
        let suggested = safe_file_name(&name);
        let rx = cx.prompt_for_new_path(&dir, Some(&suggested));
        self.status = format!("选择保存位置：{suggested}").into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let chosen = match rx.await {
                Ok(Ok(Some(path))) => path,
                Ok(Ok(None)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.status = "已取消保存附件".into();
                        cx.notify();
                    });
                    return;
                }
                Ok(Err(error)) => {
                    let fallback = corvid_core_security::save_attachment(&dir, &suggested, &data);
                    let _ = this.update(cx, |this, cx| {
                        this.status = match fallback {
                            Ok(path) => format!(
                                "文件选择器不可用（{error}）；附件已保存到 {}",
                                path.display()
                            ),
                            Err(save_error) => {
                                format!("无法保存附件：{error}；备用位置也失败：{save_error}")
                            }
                        }
                        .into();
                        cx.notify();
                    });
                    return;
                }
                Err(_) => {
                    let fallback = corvid_core_security::save_attachment(&dir, &suggested, &data);
                    let _ = this.update(cx, |this, cx| {
                        this.status = match fallback {
                            Ok(path) => {
                                format!("文件选择器没有返回结果；附件已保存到 {}", path.display())
                            }
                            Err(error) => format!("文件选择器没有返回结果；保存失败：{error}"),
                        }
                        .into();
                        cx.notify();
                    });
                    return;
                }
            };
            let parent = chosen.parent().unwrap_or(&dir).to_path_buf();
            let file_name = chosen
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or(&suggested)
                .to_owned();
            let result = corvid_core_security::save_attachment(&parent, &file_name, &data);
            let _ = this.update(cx, |this, cx| {
                this.status = match result {
                    Ok(path) => format!("附件已保存：{}", path.display()),
                    Err(error) => format!("保存附件失败：{error}"),
                }
                .into();
                cx.notify();
            });
        })
        .detach();
    }
}

struct PreparedSend {
    account_id: i64,
    smtp: SmtpSettings,
    security: Security,
    password: String,
    envelope_from: String,
    recipients: Vec<String>,
    raw: Vec<u8>,
}

struct SyncContext {
    account_id: i64,
    folder_id: i64,
    settings: ImapSettings,
    password: String,
    mailbox: String,
}

#[derive(Default)]
pub(crate) struct ComposePrefill {
    pub(crate) to: String,
    pub(crate) cc: String,
    pub(crate) subject: String,
    pub(crate) body: String,
}

impl SettingsForm {
    fn new(
        window: &mut Window,
        cx: &mut Context<CorvidApp>,
        account: &Account,
        imap: Option<&ImapSettings>,
        smtp: Option<&SmtpSettings>,
    ) -> Self {
        let imap_security = imap
            .and_then(|settings| security_from_label(&settings.security))
            .unwrap_or(Security::ImplicitTls);
        let smtp_security = smtp
            .and_then(|settings| security_from_label(&settings.security))
            .unwrap_or(Security::ImplicitTls);
        let imap_host = imap
            .map(|settings| settings.host.clone())
            .unwrap_or_default();
        let smtp_host = smtp
            .map(|settings| settings.host.clone())
            .unwrap_or_default();
        let imap_port = imap
            .map(|settings| settings.port.to_string())
            .unwrap_or_else(|| "993".to_owned());
        let smtp_port = smtp
            .map(|settings| settings.port.to_string())
            .unwrap_or_else(|| "465".to_owned());
        let imap_user = imap
            .map(|settings| settings.username.clone())
            .filter(|user| !user.is_empty())
            .unwrap_or_else(|| account.address.clone());
        let smtp_user = smtp
            .map(|settings| settings.username.clone())
            .unwrap_or_else(|| account.address.clone());
        Self {
            email: text_input(window, cx, &account.address, "name@example.com"),
            display_name: text_input(window, cx, &account.display_name, "显示名"),
            imap_host: text_input(window, cx, &imap_host, "imap.example.com"),
            imap_port: text_input(window, cx, &imap_port, "993"),
            imap_user: text_input(window, cx, &imap_user, "登录用户名（默认邮箱）"),
            smtp_host: text_input(window, cx, &smtp_host, "smtp.example.com（可留空）"),
            smtp_port: text_input(window, cx, &smtp_port, "465"),
            smtp_user: text_input(window, cx, &smtp_user, "SMTP 用户名（留空 = 不认证）"),
            password: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("留空则保留已保存的密码")
            }),
            imap_security,
            smtp_security,
        }
    }
}

impl ComposeForm {
    fn new(window: &mut Window, cx: &mut Context<CorvidApp>, prefill: ComposePrefill) -> Self {
        Self {
            to: text_input(window, cx, &prefill.to, "name@example.com"),
            cc: text_input(window, cx, &prefill.cc, "抄送（可选）"),
            subject: text_input(window, cx, &prefill.subject, "邮件主题"),
            body: cx.new(|cx| {
                TextareaState::new(window, cx)
                    .default_value(prefill.body)
                    .placeholder("写点什么…")
                    .auto_grow(10, 22)
            }),
            sending: false,
        }
    }
}

fn text_input(
    window: &mut Window,
    cx: &mut Context<CorvidApp>,
    value: &str,
    placeholder: &'static str,
) -> Entity<InputState> {
    let value = value.to_owned();
    cx.new(|cx| {
        InputState::new(window, cx)
            .default_value(value)
            .placeholder(placeholder)
    })
}

fn input_value(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_owned()
}

fn textarea_value(textarea: &Entity<TextareaState>, cx: &App) -> String {
    textarea.read(cx).value().to_string()
}

pub(crate) fn security_label(security: Security) -> &'static str {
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

fn parse_port(value: &str) -> Option<u16> {
    value.trim().parse::<u16>().ok().filter(|port| *port > 0)
}

pub(crate) fn is_loopback_host(host: &str) -> bool {
    matches!(
        host.trim().to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1" | "[::1]"
    )
}

fn split_addresses(input: &str) -> Vec<String> {
    input
        .split([',', ';'])
        .map(str::trim)
        .filter(|address| !address.is_empty())
        .map(str::to_owned)
        .collect()
}

fn bare_address(address: &str) -> String {
    let address = address.trim();
    if let (Some(start), Some(end)) = (address.find('<'), address.rfind('>'))
        && start < end
    {
        address[start + 1..end].trim().to_owned()
    } else {
        address.to_owned()
    }
}

fn now_rfc2822() -> String {
    jiff::Zoned::now()
        .strftime("%a, %d %b %Y %H:%M:%S %z")
        .to_string()
}

fn new_message_id() -> String {
    format!(
        "<{}.{}@corvid.local>",
        jiff::Timestamp::now().as_second(),
        std::process::id()
    )
}

pub(crate) fn downloads_dir() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

impl CorvidApp {
    pub(crate) fn render_settings_page(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let mut page = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(p.canvas))
            .font_family(font_family())
            .text_sm()
            .text_color(rgb(p.text));
        let Some(form) = self.settings.as_ref() else {
            return page.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child("账户设置不可用"),
            );
        };

        let back = action_button(
            "settings-back",
            "← 返回",
            false,
            p,
            cx.listener(|this, _, _, cx| this.close_settings(cx)),
        );
        let save_top = primary_button(
            "settings-save-top",
            "保存设置",
            p,
            cx.listener(|this, _, window, cx| this.save_settings(window, cx)),
        );
        page = page
            .child(
                div()
                    .h(px(64.))
                    .flex_shrink_0()
                    .px(px(20.))
                    .flex()
                    .items_center()
                    .gap_4()
                    .bg(rgb(p.panel))
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .child(back)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .child("账户设置"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child("密码只写入系统钥匙串，不进入 SQLite"),
                            ),
                    )
                    .child(div().flex_1())
                    .child(save_top),
            )
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .scrollbar_width(px(8.))
                    .px(px(24.))
                    .py(px(24.))
                    .child(
                        div().w_full().flex().justify_center().child(
                            div()
                                .w_full()
                                .max_w(px(680.))
                                .flex()
                                .flex_col()
                                .gap_5()
                                .child(section_title(p, "账户"))
                                .child(
                                    div()
                                        .flex()
                                        .gap_3()
                                        .child(form_field(
                                            p,
                                            "邮箱地址",
                                            Input::new(&form.email).aria_label("邮箱地址"),
                                        ))
                                        .child(form_field(
                                            p,
                                            "显示名",
                                            Input::new(&form.display_name).aria_label("显示名"),
                                        )),
                                )
                                .child(divider(p))
                                .child(section_title(p, "密码"))
                                .child(form_field(
                                    p,
                                    "邮箱密码 / 应用专用密码",
                                    Input::new(&form.password).aria_label("邮箱密码"),
                                ))
                                .child(
                                    div()
                                        .rounded_lg()
                                        .bg(rgb(p.panel_alt))
                                        .border_1()
                                        .border_color(rgb(p.border))
                                        .p(px(12.))
                                        .text_xs()
                                        .line_height(rems(1.5))
                                        .text_color(rgb(p.muted))
                                        .child(
                                            "密码写入系统钥匙串；留空则保留已保存的密码。\
                                                TLS 证书校验始终开启，明文只允许 localhost。\
                                               OAuth2 账户尚未在 GPUI 壳中接入。",
                                        ),
                                )
                                .child(divider(p))
                                .child(section_title(p, "收信服务器（IMAP）"))
                                .child(
                                    div()
                                        .flex()
                                        .gap_3()
                                        .child(div().flex_1().min_w_0().child(form_field(
                                            p,
                                            "服务器",
                                            Input::new(&form.imap_host).aria_label("IMAP 服务器"),
                                        )))
                                        .child(div().w(px(120.)).child(form_field(
                                            p,
                                            "端口",
                                            Input::new(&form.imap_port).aria_label("IMAP 端口"),
                                        ))),
                                )
                                .child(self.security_pills("imap", form.imap_security, true, p, cx))
                                .child(form_field(
                                    p,
                                    "用户名",
                                    Input::new(&form.imap_user).aria_label("IMAP 用户名"),
                                ))
                                .child(divider(p))
                                .child(section_title(p, "发信服务器（SMTP）"))
                                .child(
                                    div()
                                        .flex()
                                        .gap_3()
                                        .child(div().flex_1().min_w_0().child(form_field(
                                            p,
                                            "服务器（留空 = 不发送）",
                                            Input::new(&form.smtp_host).aria_label("SMTP 服务器"),
                                        )))
                                        .child(div().w(px(120.)).child(form_field(
                                            p,
                                            "端口",
                                            Input::new(&form.smtp_port).aria_label("SMTP 端口"),
                                        ))),
                                )
                                .child(self.security_pills(
                                    "smtp",
                                    form.smtp_security,
                                    false,
                                    p,
                                    cx,
                                ))
                                .child(form_field(
                                    p,
                                    "用户名（留空 = 不认证）",
                                    Input::new(&form.smtp_user).aria_label("SMTP 用户名"),
                                ))
                                .child(divider(p))
                                .child(
                                    div()
                                        .flex()
                                        .justify_end()
                                        .gap_2()
                                        .child(action_button(
                                            "settings-cancel",
                                            "取消",
                                            false,
                                            p,
                                            cx.listener(|this, _, _, cx| this.close_settings(cx)),
                                        ))
                                        .child(primary_button(
                                            "settings-save",
                                            "保存设置",
                                            p,
                                            cx.listener(|this, _, window, cx| {
                                                this.save_settings(window, cx)
                                            }),
                                        )),
                                )
                                .child(div().h(px(16.))),
                        ),
                    ),
            )
            .child(self.status_bar(p));
        page
    }

    fn security_pills(
        &self,
        prefix: &'static str,
        current: Security,
        imap: bool,
        p: Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div().flex().items_center().gap_2().child(
            div()
                .w(px(76.))
                .text_xs()
                .text_color(rgb(p.muted))
                .child("加密方式"),
        );
        for (security, label) in [
            (Security::ImplicitTls, "TLS"),
            (Security::StartTls, "STARTTLS"),
            (Security::Plaintext, "明文"),
        ] {
            let selected = security == current;
            let id = format!("{prefix}-security-{label}");
            row = row.child(
                div()
                    .id(id)
                    .h(px(30.))
                    .px(px(12.))
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(if selected { p.accent } else { p.border }))
                    .bg(rgb(if selected { p.accent } else { p.panel }))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_xs()
                    .text_color(if selected {
                        rgb(0xffffff)
                    } else {
                        rgb(p.muted)
                    })
                    .hover(move |style| {
                        if selected {
                            style
                        } else {
                            style.bg(rgb(p.hover))
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(form) = this.settings.as_mut() {
                            if imap {
                                form.imap_security = security;
                            } else {
                                form.smtp_security = security;
                            }
                        }
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        if current == Security::Plaintext {
            row = row.child(
                div()
                    .text_xs()
                    .text_color(rgb(p.danger))
                    .child("仅允许 localhost"),
            );
        }
        row
    }

    pub(crate) fn render_compose_page(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let mut page = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(p.canvas))
            .font_family(font_family())
            .text_sm()
            .text_color(rgb(p.text));
        let Some(form) = self.compose.as_ref() else {
            return page.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child("写信窗口不可用"),
            );
        };
        let sending = form.sending;
        page = page
            .child(
                div()
                    .h(px(64.))
                    .flex_shrink_0()
                    .px(px(20.))
                    .flex()
                    .items_center()
                    .gap_4()
                    .bg(rgb(p.panel))
                    .border_b_1()
                    .border_color(rgb(p.border))
                    .child(action_button(
                        "compose-back",
                        "← 返回",
                        false,
                        p,
                        cx.listener(|this, _, _, cx| this.close_compose(cx)),
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::BOLD)
                                    .child("写邮件"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(p.muted))
                                    .child("纯文本 · SMTP 发送 · 不加载远程内容"),
                            ),
                    )
                    .child(div().flex_1())
                    .child(action_button(
                        "compose-draft",
                        "存草稿",
                        false,
                        p,
                        cx.listener(|this, _, _, cx| this.save_compose_draft(cx)),
                    ))
                    .child(if sending {
                        div()
                            .id("compose-sending")
                            .h(px(36.))
                            .px(px(16.))
                            .rounded_lg()
                            .bg(rgb(p.panel_alt))
                            .flex()
                            .items_center()
                            .text_sm()
                            .text_color(rgb(p.muted))
                            .child("正在发送…")
                    } else {
                        div()
                            .id("compose-send")
                            .h(px(36.))
                            .px(px(18.))
                            .rounded_lg()
                            .bg(rgb(p.accent))
                            .flex()
                            .items_center()
                            .gap_2()
                            .cursor_pointer()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xffffff))
                            .hover(move |style| style.bg(rgb(p.accent_hover)))
                            .on_click(cx.listener(|this, _, _, cx| this.send_compose(cx)))
                            .child("发送")
                    }),
            )
            .child(
                div()
                    .id("compose-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .scrollbar_width(px(8.))
                    .px(px(24.))
                    .py(px(24.))
                    .child(
                        div().w_full().flex().justify_center().child(
                            div()
                                .w_full()
                                .max_w(px(820.))
                                .flex()
                                .flex_col()
                                .gap_4()
                                .child(
                                    div()
                                        .rounded_xl()
                                        .bg(rgb(p.panel))
                                        .border_1()
                                        .border_color(rgb(p.border))
                                        .p(px(18.))
                                        .flex()
                                        .flex_col()
                                        .gap_3()
                                        .child(form_field(
                                            p,
                                            "收件人",
                                            Input::new(&form.to).aria_label("收件人"),
                                        ))
                                        .child(form_field(
                                            p,
                                            "抄送",
                                            Input::new(&form.cc).aria_label("抄送"),
                                        ))
                                        .child(form_field(
                                            p,
                                            "主题",
                                            Input::new(&form.subject).aria_label("主题"),
                                        ))
                                        .child(form_field(
                                            p,
                                            "正文",
                                            Textarea::new(&form.body)
                                                .h(px(340.))
                                                .aria_label("正文"),
                                        )),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(p.muted))
                                        .child("收件人可用逗号或分号分隔。发送成功后会在已发送文件夹保存一份副本；\
                                                附件发送将在后续版本接入。"),
                                )
                                .child(div().h(px(24.))),
                        ),
                    ),
            )
            .child(self.status_bar(p));
        page
    }
}

fn section_title(p: Palette, title: &'static str) -> Div {
    div()
        .text_sm()
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(p.text))
        .child(title)
}

fn divider(p: Palette) -> Div {
    div().h(px(1.)).w_full().bg(rgb(p.border))
}

fn form_field(p: Palette, label: &'static str, child: impl IntoElement) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_1()
        .child(div().text_xs().text_color(rgb(p.muted)).child(label))
        .child(child)
}

fn primary_button(
    id: &'static str,
    label: &'static str,
    p: Palette,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(36.))
        .px(px(16.))
        .rounded_lg()
        .bg(rgb(p.accent))
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .cursor_pointer()
        .text_sm()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0xffffff))
        .hover(move |style| style.bg(rgb(p.accent_hover)))
        .on_click(on_click)
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::{
        bare_address, is_loopback_host, parse_port, security_from_label, security_label,
        split_addresses,
    };
    use corvid_core_mail::Security;

    #[test]
    fn security_labels_round_trip() {
        for security in [
            Security::Plaintext,
            Security::StartTls,
            Security::ImplicitTls,
        ] {
            assert_eq!(
                security_from_label(security_label(security)),
                Some(security)
            );
        }
        assert_eq!(security_from_label("unknown"), None);
        assert_eq!(parse_port(" 993 "), Some(993));
        assert_eq!(parse_port("0"), None);
        assert_eq!(parse_port("not-a-port"), None);
    }

    #[test]
    fn addresses_are_split_and_unwrapped() {
        assert!(is_loopback_host("localhost"));
        assert!(is_loopback_host("127.0.0.1"));
        assert!(!is_loopback_host("example.test"));
        assert_eq!(
            split_addresses("Alice <alice@example.test>; bob@example.test"),
            vec![
                "Alice <alice@example.test>".to_owned(),
                "bob@example.test".to_owned()
            ]
        );
        assert_eq!(
            bare_address("Alice <alice@example.test>"),
            "alice@example.test"
        );
        assert_eq!(bare_address("bob@example.test"), "bob@example.test");
    }
}
