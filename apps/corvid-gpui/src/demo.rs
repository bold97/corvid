//! Synthetic demo mailbox for the GPUI shell.
//!
//! These messages are Corvid's own test copy. They are imported through the same MIME parser,
//! SQLite store, and sanitizer as real mail, so the demo exercises the real data path. Nothing
//! here comes from another client.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use corvid_core_store::Store;
use jiff::{Timestamp, tz::TimeZone};

pub struct DemoAttachment {
    name: &'static str,
    content_type: &'static str,
    data: Vec<u8>,
}

pub struct DemoSeed {
    role: &'static str,
    hours_ago: i64,
    from_name: &'static str,
    from_email: &'static str,
    subject: &'static str,
    body: &'static str,
    seen: bool,
    flagged: bool,
    attachments: Vec<DemoAttachment>,
}

fn attachment(name: &'static str, content_type: &'static str, data: &str) -> DemoAttachment {
    DemoAttachment {
        name,
        content_type,
        data: data.as_bytes().to_vec(),
    }
}

fn pdf() -> Vec<u8> {
    BASE64
        .decode(
            "JVBERi0xLjQKMSAwIG9iago8PC9UeXBlIC9DYXRhbG9nIC9QYWdlcyAyIDAgUj4+CmVuZG9iagoyIDAg\
             b2JqCjw8L1R5cGUgL1BhZ2VzIC9LaWRzIFtdIC9Db3VudCAwPj4KZW5kb2JqCnRyYWlsZXIKPDwv\
             Um9vdCAxIDAgUj4+Cg==",
        )
        .expect("the inline demo PDF is valid base64")
}

pub fn seeds() -> Vec<DemoSeed> {
    vec![
        DemoSeed {
            role: "inbox",
            hours_ago: 1,
            from_name: "产品设计组",
            from_email: "design@example.test",
            subject: "设计评审邀请：邮件客户端三栏界面",
            body: "各位同事：\n\n本周五下午 15:00 在 3 号会议室评审新版邮件客户端界面。本次重点是三栏布局、列表密度和阅读区的信息层级。\n\n请提前查看附件中的交互稿，并在评审前把意见直接回复到本邮件。\n\n议程：\n1. 列表与阅读区的工作流\n2. 浅色与深色主题\n3. 键盘操作和无障碍\n4. 下一阶段的功能拆分\n\n谢谢，\n产品设计组",
            seen: false,
            flagged: true,
            attachments: vec![
                DemoAttachment {
                    name: "交互稿-v2.pdf",
                    content_type: "application/pdf",
                    data: pdf(),
                },
                attachment(
                    "评审清单.txt",
                    "text/plain",
                    "1. 三栏布局\n2. 信息密度\n3. 主题切换\n4. 键盘路径\n",
                ),
            ],
        },
        DemoSeed {
            role: "inbox",
            hours_ago: 3,
            from_name: "GitHub",
            from_email: "notifications@github.com",
            subject: "[bold97/corvid] CI run failed for main",
            body: "Two jobs failed in the latest run of CI on main.\n\n- fmt, clippy, test (ubuntu-latest)\n- ubuntu-latest (matrix)\n\nOpen the workflow run for the full logs. This is a synthetic demo message.",
            seen: false,
            flagged: false,
            attachments: vec![],
        },
        DemoSeed {
            role: "inbox",
            hours_ago: 5,
            from_name: "财务共享中心",
            from_email: "finance@example.test",
            subject: "2027 年度费用预算填报提醒",
            body: "各位同事：\n\n请于 12 月 20 日前完成 2027 年度费用预算填报。预算表模板和填报说明见附件。\n\n如有疑问，请联系财务共享中心。\n\n财务共享中心",
            seen: false,
            flagged: false,
            attachments: vec![attachment(
                "预算模板.csv",
                "text/csv",
                "部门,科目,年度预算,备注\n产品,软件订阅,12000,按季度分摊\n",
            )],
        },
        DemoSeed {
            role: "inbox",
            hours_ago: 26,
            from_name: "Corvid 团队",
            from_email: "hello@corvid.example",
            subject: "欢迎使用 Corvid 预发布版",
            body: "你好：\n\n欢迎使用 Corvid 预发布版。\n\n这一版已经接入本地邮件库、全文搜索、已读和旗标状态，以及 GPUI 原生界面。Tauri 与 egui 两个前端共用同一套 Rust 邮件核心。\n\n如果你发现界面或交互问题，欢迎直接回复这封邮件。",
            seen: true,
            flagged: true,
            attachments: vec![],
        },
        DemoSeed {
            role: "inbox",
            hours_ago: 32,
            from_name: "项目办公室",
            from_email: "pm@example.test",
            subject: "项目周报（第 50 周）",
            body: "本周完成：\n\n- IMAP 同步与 QRESYNC 回归测试\n- Tauri 前端构建与发布流程\n- GPUI 界面原型\n\n下周计划：\n\n- 写信与 SMTP 发送\n- 附件保存\n- 账户设置\n\n项目办公室",
            seen: true,
            flagged: false,
            attachments: vec![],
        },
        DemoSeed {
            role: "inbox",
            hours_ago: 50,
            from_name: "安全中心",
            from_email: "security@example.test",
            subject: "新的登录设备提醒",
            body: "你的账户在一台新设备上登录。\n\n设备：Linux 桌面\n时间：今天 08:14\n位置：本地\n\n如果这不是你本人操作，请立即修改密码。",
            seen: true,
            flagged: false,
            attachments: vec![],
        },
        DemoSeed {
            role: "inbox",
            hours_ago: 74,
            from_name: "日历",
            from_email: "calendar@example.test",
            subject: "明天 10:00：GPUI 前端评审",
            body: "会议：GPUI 前端评审\n时间：明天 10:00–11:00\n地点：线上\n\n会议链接已更新，请在日历中确认。",
            seen: true,
            flagged: false,
            attachments: vec![],
        },
        DemoSeed {
            role: "inbox",
            hours_ago: 200,
            from_name: "运维通知",
            from_email: "ops@example.test",
            subject: "邮件服务维护窗口",
            body: "本周日凌晨 02:00–04:00 进行维护，期间 IMAP 连接可能短暂中断。\n\n请提前保存正在编辑的草稿。",
            seen: true,
            flagged: false,
            attachments: vec![],
        },
        DemoSeed {
            role: "sent",
            hours_ago: 2,
            from_name: "Demo",
            from_email: "demo@example.test",
            subject: "Re: 设计评审邀请：邮件客户端三栏界面",
            body: "收到，我会提前看完交互稿。\n\n关于列表密度，我建议默认显示两行摘要，并保留紧凑模式。\n\nDemo",
            seen: true,
            flagged: false,
            attachments: vec![],
        },
        DemoSeed {
            role: "sent",
            hours_ago: 27,
            from_name: "Demo",
            from_email: "demo@example.test",
            subject: "Re: 项目周报（第 50 周）",
            body: "周报已阅。GPUI 原型本周可以进入联调。\n\nDemo",
            seen: true,
            flagged: false,
            attachments: vec![],
        },
        DemoSeed {
            role: "drafts",
            hours_ago: 6,
            from_name: "Demo",
            from_email: "demo@example.test",
            subject: "草稿：附件保存与下载",
            body: "附件保存需要先做文件名清洗和大小限制，再接入系统保存对话框。\n\n（草稿，尚未发送）",
            seen: true,
            flagged: false,
            attachments: vec![],
        },
        DemoSeed {
            role: "trash",
            hours_ago: 120,
            from_name: "订阅服务",
            from_email: "news@example.test",
            subject: "本周产品更新",
            body: "这是一封已删除的合成演示邮件。",
            seen: true,
            flagged: false,
            attachments: vec![],
        },
        DemoSeed {
            role: "archive",
            hours_ago: 300,
            from_name: "Alice",
            from_email: "alice@example.test",
            subject: "Archived: release checklist",
            body: "The release checklist is attached for reference.\n\n- build all targets\n- verify SHA256SUMS.txt\n- publish after legal review\n",
            seen: true,
            flagged: false,
            attachments: vec![attachment(
                "checklist.txt",
                "text/plain",
                "build\nverify\nsign\npublish\n",
            )],
        },
        DemoSeed {
            role: "archive",
            hours_ago: 400,
            from_name: "Bob",
            from_email: "bob@example.test",
            subject: "Archived: mail lab notes",
            body: "Mailpit and GreenMail run locally with docker compose. Keep plaintext credentials on loopback only.",
            seen: true,
            flagged: false,
            attachments: vec![],
        },
    ]
}

fn encoded_word(value: &str) -> String {
    if value.is_ascii() {
        value.to_owned()
    } else {
        format!("=?UTF-8?B?{}?=", BASE64.encode(value.as_bytes()))
    }
}

fn rfc3339_ago(hours_ago: i64) -> String {
    let seconds = Timestamp::now().as_second() - hours_ago.saturating_mul(3600);
    Timestamp::from_second(seconds)
        .unwrap_or_else(|_| Timestamp::now())
        .to_zoned(TimeZone::system())
        .strftime("%a, %d %b %Y %H:%M:%S %z")
        .to_string()
}

fn build_message(seed: &DemoSeed) -> Vec<u8> {
    let mut text = String::new();
    text.push_str(&format!(
        "From: {} <{}>\nTo: demo@example.test\nDate: {}\nSubject: {}\nMessage-ID: <corvid-demo-{}@example.test>\nMIME-Version: 1.0\n",
        encoded_word(seed.from_name),
        seed.from_email,
        rfc3339_ago(seed.hours_ago),
        encoded_word(seed.subject),
        seed.hours_ago,
    ));

    if seed.attachments.is_empty() {
        text.push_str(
            "Content-Type: text/plain; charset=UTF-8\nContent-Transfer-Encoding: 8bit\n\n",
        );
        text.push_str(seed.body);
        text.push('\n');
        return text.into_bytes();
    }

    let boundary = format!("corvid-demo-{}", seed.hours_ago);
    text.push_str(&format!(
        "Content-Type: multipart/mixed; boundary=\"{boundary}\"\n\n"
    ));
    text.push_str(&format!(
        "--{boundary}\nContent-Type: text/plain; charset=UTF-8\nContent-Transfer-Encoding: 8bit\n\n"
    ));
    text.push_str(seed.body);
    text.push('\n');
    for attachment in &seed.attachments {
        text.push_str(&format!(
            "--{boundary}\nContent-Type: {}; name=\"{}\"\nContent-Disposition: attachment; filename=\"{}\"\nContent-Transfer-Encoding: base64\n\n",
            attachment.content_type, attachment.name, attachment.name
        ));
        let encoded = BASE64.encode(&attachment.data);
        for chunk in encoded.as_bytes().chunks(76) {
            text.push_str(&String::from_utf8_lossy(chunk));
            text.push('\n');
        }
    }
    text.push_str(&format!("--{boundary}--\n"));
    text.into_bytes()
}

/// Import the synthetic demo mailbox. Returns `true` when the store was empty and seeding ran.
pub fn seed_if_empty(store: &Store) -> Result<bool, String> {
    if !store
        .list_accounts()
        .map_err(|error| error.to_string())?
        .is_empty()
    {
        return Ok(false);
    }

    let account = store
        .add_account("demo@example.test", "Demo")
        .map_err(|error| error.to_string())?;
    let mut folders = std::collections::HashMap::new();
    for (name, role) in [
        ("Inbox", "inbox"),
        ("Drafts", "drafts"),
        ("Sent", "sent"),
        ("Trash", "trash"),
        ("Archive", "archive"),
    ] {
        let folder = store
            .ensure_folder(account, name, role)
            .map_err(|error| error.to_string())?;
        folders.insert(role, folder);
    }

    for seed in seeds() {
        let folder = folders
            .get(seed.role)
            .copied()
            .ok_or_else(|| format!("demo folder {} is missing", seed.role))?;
        let raw = build_message(&seed);
        let id = store
            .import_eml(account, folder, &raw)
            .map_err(|error| error.to_string())?;
        let mut flags = Vec::new();
        if seed.seen {
            flags.push("\\Seen".to_owned());
        }
        if seed.flagged {
            flags.push("\\Flagged".to_owned());
        }
        if !flags.is_empty() {
            store
                .set_flags(id, &flags)
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(true)
}
