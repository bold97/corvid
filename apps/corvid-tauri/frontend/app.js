/* Corvid web UI. Presentation only: all mailbox data and mutations arrive through Tauri commands. */

const ICONS = {
  search: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.6-3.6"/></svg>',
  compose: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 20h4L18.5 9.5a2.1 2.1 0 0 0-3-3L5 17v3Z"/><path d="m13.5 6.5 3 3"/></svg>',
  inbox: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 5h16v14H4z"/><path d="M4 13h4l2 3h4l2-3h4"/></svg>',
  sent: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="m21 3-7.5 18-3.6-7.9L2 9.5 21 3Z"/><path d="m9.9 13.1 4.6-4.6"/></svg>',
  drafts: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M6 3h8l4 4v14H6z"/><path d="M14 3v5h5"/><path d="M9 13h6M9 17h4"/></svg>',
  trash: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16M9 7V4h6v3M7 7l1 14h8l1-14"/><path d="M10 11v6M14 11v6"/></svg>',
  archive: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3 5h18v4H3zM5 9v11h14V9"/><path d="M9 13h6"/></svg>',
  folder: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h7l2 2h9v11H3z"/></svg>',
  junk: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3 2 21h20L12 3Z"/><path d="M12 9v5M12 17.5v.1"/></svg>',
  star: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="m12 3 2.7 5.7 6.3.8-4.6 4.3 1.2 6.2-5.6-3-5.6 3 1.2-6.2L3 9.5l6.3-.8L12 3Z"/></svg>',
  refresh: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M20 11a8 8 0 1 0-2 5.3"/><path d="M20 4v7h-7"/></svg>',
  sync: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 12a8 8 0 0 1 14-5"/><path d="M18 4v4h-4"/><path d="M20 12a8 8 0 0 1-14 5"/><path d="M6 20v-4h4"/></svg>',
  trashSmall: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16M9 7V4h6v3M7 7l1 14h8l1-14"/></svg>',
  mark: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18v12H3z"/><path d="m3 7 9 7 9-7"/></svg>',
  move: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 7h7l2 3h9v9H3z"/><path d="M12 13h5m0 0-2-2m2 2-2 2"/></svg>',
  back: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="m15 5-7 7 7 7"/></svg>',
  reply: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M9 7 3 12l6 5"/><path d="M4 12h9a6 6 0 0 1 6 6v1"/></svg>',
  replyAll: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m8 7-6 5 6 5"/><path d="m14 7-6 5 6 5"/><path d="M9 12h7a5 5 0 0 1 5 5v1"/></svg>',
  forward: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m15 7 6 5-6 5"/><path d="M20 12h-9a6 6 0 0 0-6 6v1"/></svg>',
  paperclip: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m20 11-8.5 8.5a5 5 0 0 1-7-7L14 3a3.5 3.5 0 0 1 5 5l-9.5 9.5a2 2 0 0 1-3-3L15 6"/></svg>',
  sun: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/></svg>',
  moon: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M20 14.5A8 8 0 0 1 9.5 4 8.2 8.2 0 1 0 20 14.5Z"/></svg>',
  chevron: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="m6 9 6 6 6-6"/></svg>',
};

const ROLE_ICONS = {
  inbox: "inbox",
  sent: "sent",
  drafts: "drafts",
  trash: "trash",
  archive: "archive",
  junk: "junk",
};

const $ = (selector) => document.querySelector(selector);
const esc = (value) =>
  String(value ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;")
    .replaceAll("'", "&#39;");

function icon(name) {
  return ICONS[name] || ICONS.folder;
}

function at(daysAgo, hour, minute) {
  const date = new Date();
  date.setDate(date.getDate() - daysAgo);
  date.setHours(hour, minute, 0, 0);
  return date.toISOString();
}

const MOCK = {
  accounts: [
    {
      id: 1,
      address: "demo@example.test",
      display_name: "Demo",
      initial: "D",
    },
  ],
  folders: [
    { id: 1, account_id: 1, name: "收件箱", role: "inbox", unread: 4, total: 9 },
    { id: 2, account_id: 1, name: "已发送", role: "sent", unread: 0, total: 12 },
    { id: 3, account_id: 1, name: "草稿箱", role: "drafts", unread: 0, total: 1 },
    { id: 4, account_id: 1, name: "垃圾箱", role: "trash", unread: 0, total: 2 },
    { id: 5, account_id: 1, name: "存档", role: "archive", unread: 0, total: 18 },
  ],
  messages: [
    {
      id: 101,
      folder_id: 1,
      sender: "产品设计组",
      sender_email: "design@example.test",
      subject: "设计评审邀请：邮件客户端三栏界面",
      snippet: "本周五下午 15:00 在 3 号会议室评审新版邮件界面，请提前查看附件中的交互稿。",
      date: at(0, 9, 42),
      unread: true,
      flagged: true,
    },
    {
      id: 102,
      folder_id: 1,
      sender: "GitHub",
      sender_email: "notifications@github.com",
      subject: "[bold97/corvid] CI run failed for main",
      snippet: "Two jobs failed: fmt, clippy, test and ubuntu-latest. View the workflow run for logs.",
      date: at(0, 8, 18),
      unread: true,
      flagged: false,
    },
    {
      id: 103,
      folder_id: 1,
      sender: "财务共享中心",
      sender_email: "finance@example.test",
      subject: "2027 年度费用预算填报提醒",
      snippet: "请各部门于 12 月 20 日前完成预算表填报，逾期将影响下一年度额度。",
      date: at(0, 7, 55),
      unread: true,
      flagged: false,
    },
    {
      id: 104,
      folder_id: 1,
      sender: "Corvid 团队",
      sender_email: "hello@corvid.example",
      subject: "欢迎使用 Corvid 预发布版",
      snippet: "这一版接入了本地邮件库、搜索和主题切换。欢迎试用并反馈界面细节。",
      date: at(1, 17, 30),
      unread: false,
      flagged: true,
    },
    {
      id: 105,
      folder_id: 1,
      sender: "项目办公室",
      sender_email: "pm@example.test",
      subject: "项目周报（第 50 周）",
      snippet: "本周完成 IMAP 同步、QRESYNC 与截图矩阵；下周计划接入 Tauri 前端。",
      date: at(1, 10, 12),
      unread: false,
      flagged: false,
    },
    {
      id: 106,
      folder_id: 1,
      sender: "安全中心",
      sender_email: "security@example.test",
      subject: "新的登录设备提醒",
      snippet: "你的账户在一台新设备上登录。如果这不是你本人操作，请立即修改密码。",
      date: at(2, 14, 8),
      unread: false,
      flagged: false,
    },
    {
      id: 107,
      folder_id: 1,
      sender: "日历",
      sender_email: "calendar@example.test",
      subject: "明天 10:00：Tauri 前端评审",
      snippet: "会议链接已更新，请在日历中确认。",
      date: at(3, 9, 20),
      unread: false,
      flagged: false,
    },
    {
      id: 108,
      folder_id: 1,
      sender: "发票服务",
      sender_email: "invoice@example.test",
      subject: "电子发票已开具",
      snippet: "你申请的电子发票已开具，可在附件中下载。",
      date: at(6, 16, 45),
      unread: false,
      flagged: false,
    },
    {
      id: 109,
      folder_id: 1,
      sender: "运维通知",
      sender_email: "ops@example.test",
      subject: "邮件服务维护窗口",
      snippet: "本周日凌晨 02:00–04:00 进行维护，期间 IMAP 连接可能短暂中断。",
      date: at(9, 11, 2),
      unread: false,
      flagged: false,
    },
  ],
  reads: {
    101: {
      subject: "设计评审邀请：邮件客户端三栏界面",
      from: "产品设计组",
      from_email: "design@example.test",
      to: "demo@example.test",
      cc: "",
      body: `各位同事：

本周五下午 15:00 在 3 号会议室评审新版邮件客户端界面。本次重点是三栏布局、列表密度和阅读区的信息层级。

请提前查看附件中的交互稿，并在评审前把意见直接回复到本邮件。

议程：
1. 列表与阅读区的工作流
2. 浅色与深色主题
3. 键盘操作和无障碍
4. 下一阶段的功能拆分

谢谢，
产品设计组`,
      links: ["https://example.test/design-review"],
      attachments: [
        { name: "交互稿-v2.pdf", content_type: "application/pdf", size: 612352 },
        { name: "界面截图.png", content_type: "image/png", size: 248819 },
      ],
    },
    102: {
      subject: "[bold97/corvid] CI run failed for main",
      from: "GitHub",
      from_email: "notifications@github.com",
      to: "demo@example.test",
      cc: "",
      body: `Two jobs failed in the latest run of CI on main.

- fmt, clippy, test (ubuntu-latest)
- ubuntu-latest (matrix)

Open the workflow run for the full logs. This is a synthetic demo message.`,
      links: ["https://github.com/bold97/corvid/actions"],
      attachments: [],
    },
    103: {
      subject: "2027 年度费用预算填报提醒",
      from: "财务共享中心",
      from_email: "finance@example.test",
      to: "demo@example.test",
      cc: "部门负责人",
      body: `各位同事：

请于 12 月 20 日前完成 2027 年度费用预算填报。预算表模板和填报说明见附件。

如有疑问，请联系财务共享中心。

财务共享中心`,
      links: [],
      attachments: [{ name: "预算模板.xlsx", content_type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", size: 19456 }],
    },
    104: {
      subject: "欢迎使用 Corvid 预发布版",
      from: "Corvid 团队",
      from_email: "hello@corvid.example",
      to: "demo@example.test",
      cc: "",
      body: `你好：

欢迎使用 Corvid 预发布版。

这一版已经接入本地邮件库、全文搜索、已读/旗标状态和主题切换。Tauri 前端正在逐步接入 IMAP 同步、写信和附件能力。

如果你发现界面或交互问题，欢迎直接回复这封邮件。`,
      links: ["https://github.com/bold97/corvid"],
      attachments: [],
    },
  },
};

function mockRead(id) {
  const message = MOCK.messages.find((item) => item.id === id);
  const read = MOCK.reads[id] || {
    subject: message?.subject || "(无主题)",
    from: message?.sender || "",
    from_email: message?.sender_email || "",
    to: "demo@example.test",
    cc: "",
    body: message?.snippet || "这封演示邮件没有正文。",
    links: [],
    attachments: [],
  };
  return {
    id,
    folder_id: message?.folder_id || 1,
    subject: read.subject,
    from: read.from,
    from_email: read.from_email,
    to: read.to,
    cc: read.cc,
    date: message?.date || "",
    body: read.body,
    links: read.links,
    attachments: read.attachments,
    unread: message?.unread ?? false,
    flagged: message?.flagged ?? false,
  };
}

async function mockCall(command, args = {}) {
  switch (command) {
    case "bootstrap":
      return {
        accounts: MOCK.accounts,
        folder_data: mockFolderData(1),
        demo_status: "演示数据",
      };
    case "account_folders":
      return mockFolderData(args.accountId || 1);
    case "folder_messages":
      return MOCK.messages.filter((message) => message.folder_id === args.folderId);
    case "search_messages": {
      const query = String(args.query || "").trim().toLowerCase();
      if (!query) return [];
      return MOCK.messages.filter((message) =>
        [message.subject, message.snippet, message.sender].some((value) =>
          String(value).toLowerCase().includes(query),
        ),
      );
    }
    case "read_message":
      return mockRead(args.id);
    case "set_seen": {
      const message = MOCK.messages.find((item) => item.id === args.id);
      if (message) message.unread = !args.seen;
      return message || null;
    }
    case "toggle_flag": {
      const message = MOCK.messages.find((item) => item.id === args.id);
      if (message) message.flagged = args.add;
      return message || null;
    }
    case "delete_message": {
      const index = MOCK.messages.findIndex((item) => item.id === args.id);
      if (index >= 0) MOCK.messages.splice(index, 1);
      return index >= 0;
    }
    case "save_draft":
      return "草稿已保存到草稿箱";
    default:
      throw new Error(`unknown command: ${command}`);
  }
}

function mockFolderData(accountId) {
  const folders = MOCK.folders.map((folder) => ({ ...folder }));
  const inbox = folders.find((folder) => folder.role === "inbox") || folders[0];
  return {
    account_id: accountId,
    folders,
    selected_folder: inbox ? inbox.id : null,
    messages: inbox
      ? MOCK.messages.filter((message) => message.folder_id === inbox.id)
      : [],
  };
}

const state = {
  accounts: [],
  accountId: null,
  folders: [],
  folderId: null,
  messages: [],
  view: "list",
  current: null,
  search: "",
  selected: new Set(),
  theme: (() => {
    try {
      return localStorage.getItem("corvid-theme") || "light";
    } catch {
      return "light";
    }
  })(),
};

function hasTauri() {
  return Boolean(window.__TAURI__?.core?.invoke);
}

async function call(command, args = {}) {
  if (hasTauri()) return window.__TAURI__.core.invoke(command, args);
  return mockCall(command, args);
}

function setStatus(text) {
  $("#status").textContent = text;
}

let toastTimer = null;
function toast(text) {
  const element = $("#toast");
  element.textContent = text;
  element.classList.remove("hidden");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => element.classList.add("hidden"), 2600);
}

function applyTheme() {
  document.body.dataset.theme = state.theme;
  $("#theme-toggle").innerHTML = icon(state.theme === "dark" ? "sun" : "moon");
  try {
    localStorage.setItem("corvid-theme", state.theme);
  } catch {
    /* private mode: keep the in-memory theme */
  }
}

function avatarInitial(value) {
  const text = String(value || "").trim();
  return text ? text[0].toUpperCase() : "?";
}

function renderAccount() {
  const account =
    state.accounts.find((item) => item.id === state.accountId) || state.accounts[0];
  const label = account?.display_name || account?.address || "未添加账户";
  $("#account-avatar").textContent = account?.initial || avatarInitial(label);
  $("#account-name").textContent = label;
  $("#account-sub").textContent = account ? "本地邮件库" : "添加账户后开始";
  $("#switch-avatar").textContent = account?.initial || avatarInitial(label);
  $("#switch-name").textContent = account?.address || "未添加账户";
}

function renderFolders() {
  const container = $("#folders");
  if (!state.folders.length) {
    container.innerHTML = `<div class="empty-state" style="height:120px">暂无文件夹</div>`;
    return;
  }
  container.innerHTML = state.folders
    .map((folder) => {
      const iconName = ROLE_ICONS[folder.role] || "folder";
      const count = folder.unread > 0 ? folder.unread : folder.total > 0 ? folder.total : "";
      return `<button class="folder ${folder.id === state.folderId ? "active" : ""}" data-folder="${folder.id}">
        <span class="folder-icon">${icon(iconName)}</span>
        <span class="folder-name">${esc(folder.name)}</span>
        <span class="folder-count">${count}</span>
      </button>`;
    })
    .join("");
}

function parseDate(value) {
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? null : date;
}

function startOfDay(date) {
  const copy = new Date(date);
  copy.setHours(0, 0, 0, 0);
  return copy;
}

function formatRowDate(value) {
  const date = parseDate(value);
  if (!date) return "";
  const today = startOfDay(new Date());
  const day = startOfDay(date);
  const diffDays = Math.round((today - day) / 86400000);
  if (diffDays === 0) {
    return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
  }
  if (diffDays === 1) return "昨天";
  if (date.getFullYear() === today.getFullYear()) {
    return `${date.getMonth() + 1}/${date.getDate()}`;
  }
  return `${date.getFullYear()}/${date.getMonth() + 1}/${date.getDate()}`;
}

function formatFullDate(value) {
  const date = parseDate(value);
  if (!date) return "";
  const pad = (number) => String(number).padStart(2, "0");
  return `${date.getFullYear()}年${date.getMonth() + 1}月${date.getDate()}日 ${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

function groupLabel(value) {
  const date = parseDate(value);
  if (!date) return "更早";
  const diffDays = Math.round((startOfDay(new Date()) - startOfDay(date)) / 86400000);
  if (diffDays <= 0) return "今天";
  if (diffDays === 1) return "昨天";
  if (diffDays < 7) return "最近 7 天";
  return "更早";
}

function groupMessages(messages) {
  const groups = [];
  const index = new Map();
  for (const message of messages) {
    const label = groupLabel(message.date);
    if (!index.has(label)) {
      index.set(label, { label, messages: [] });
      groups.push(index.get(label));
    }
    index.get(label).messages.push(message);
  }
  return groups;
}

function formatSize(bytes) {
  if (!bytes) return "0 B";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

function renderList() {
  const selectedCount = state.selected.size;
  const title = state.search ? `搜索结果` : "邮件列表";
  const grouped = groupMessages(state.messages);
  const rows = grouped
    .map(
      (group) => `<div class="group-title">${group.label}</div>${group.messages
        .map((message) => {
          const checked = state.selected.has(message.id);
          return `<div class="mail-row ${message.unread ? "unread" : ""}" data-message="${message.id}">
            <input class="row-check" type="checkbox" data-check="${message.id}" ${checked ? "checked" : ""} aria-label="选择邮件" />
            <span class="sender" title="${esc(message.sender_email)}">${esc(message.sender)}</span>
            <span class="subject-line"><span class="subject">${esc(message.subject)}</span><span class="snippet">${esc(message.snippet)}</span></span>
            <span class="mail-date">${formatRowDate(message.date)}</span>
            <button class="star-btn ${message.flagged ? "flagged" : ""}" data-star="${message.id}" title="${message.flagged ? "取消星标" : "星标"}">${icon("star")}</button>
          </div>`;
        })
        .join("")}`,
    )
    .join("");

  $("#main").innerHTML = `<section class="list-view">
    <div class="toolbar">
      <input type="checkbox" class="select-all" id="select-all" aria-label="全选" ${state.messages.length && state.messages.every((m) => state.selected.has(m.id)) ? "checked" : ""} />
      <button class="toolbar-btn" data-action="refresh" title="刷新">${icon("refresh")}刷新</button>
      <button class="toolbar-btn" data-action="sync" title="同步">${icon("sync")}同步</button>
      <span class="toolbar-sep"></span>
      <button class="toolbar-btn" data-action="delete" ${selectedCount ? "" : "disabled"}>${icon("trashSmall")}删除</button>
      <button class="toolbar-btn" data-action="mark-read" ${selectedCount ? "" : "disabled"}>${icon("mark")}标记已读</button>
      <button class="toolbar-btn" data-action="star" ${selectedCount ? "" : "disabled"}>${icon("star")}星标</button>
      <button class="toolbar-btn" data-action="move" ${selectedCount ? "" : "disabled"}>${icon("move")}移动到</button>
      <span class="toolbar-meta">${state.search ? `找到 ${state.messages.length} 封` : `共 ${state.messages.length} 封`}</span>
    </div>
    <div class="list-scroll">
      ${rows || `<div class="empty-state"><strong>${state.search ? "没有匹配的邮件" : "这个文件夹是空的"}</strong><span>${state.search ? "换个关键词试试" : "同步或导入邮件后会显示在这里"}</span></div>`}
    </div>
  </section>`;
}

function renderReader() {
  const message = state.current;
  if (!message) {
    state.view = "list";
    renderMain();
    return;
  }
  const recipients = [message.to && `收件人：${message.to}`, message.cc && `抄送：${message.cc}`]
    .filter(Boolean)
    .join("　");
  const attachments = message.attachments.length
    ? `<div class="attachment-strip">${message.attachments
        .map(
          (attachment) => `<button class="attachment-card" data-attachment="${esc(attachment.name)}" title="保存附件（下一版接入）">
            <span class="attachment-icon">${icon("paperclip")}</span>
            <span class="attachment-meta"><span class="attachment-name">${esc(attachment.name)}</span><span class="attachment-size">${formatSize(attachment.size)} · ${esc(attachment.content_type)}</span></span>
          </button>`,
        )
        .join("")}</div>`
    : "";
  const links = message.links.length
    ? `<div class="link-list"><div class="link-list-title">邮件中的链接（不会自动打开）</div>${message.links
        .map(
          (link) =>
            `<a href="${esc(link)}" target="_blank" rel="noreferrer noopener">${esc(link)}</a>`,
        )
        .join("")}</div>`
    : "";

  $("#main").innerHTML = `<section class="reader-view">
    <div class="reader-toolbar">
      <button class="toolbar-btn back-btn" data-action="back">${icon("back")}返回</button>
      <span class="toolbar-sep"></span>
      <button class="toolbar-btn" data-action="delete">${icon("trashSmall")}删除</button>
      <button class="toolbar-btn" data-action="reply">${icon("reply")}回复</button>
      <button class="toolbar-btn" data-action="reply-all">${icon("replyAll")}回复全部</button>
      <button class="toolbar-btn" data-action="forward">${icon("forward")}转发</button>
      <span class="toolbar-sep"></span>
      <button class="toolbar-btn" data-action="mark-read">${icon("mark")}${message.unread ? "标为已读" : "标为未读"}</button>
      <button class="toolbar-btn" data-action="star">${icon("star")}${message.flagged ? "取消星标" : "星标"}</button>
      <button class="toolbar-btn" data-action="move">${icon("move")}移动到</button>
    </div>
    <div class="reader-scroll">
      <div class="reader-inner">
        <div class="reader-subject">
          <h1>${esc(message.subject || "(无主题)")}</h1>
          <button class="star-btn ${message.flagged ? "flagged" : ""}" data-star="${message.id}" title="${message.flagged ? "取消星标" : "星标"}">${icon("star")}</button>
        </div>
        <div class="sender-row">
          <span class="sender-avatar">${esc(avatarInitial(message.from || message.from_email))}</span>
          <span class="sender-identity"><span class="sender-name">${esc(message.from || message.from_email)}</span><span class="sender-email">${esc(message.from_email)}</span></span>
          <span class="reader-date">${formatFullDate(message.date)}</span>
        </div>
        <div class="recipient-line">${esc(recipients)}</div>
        ${attachments}
        <div class="mail-body">${esc(message.body || "这封邮件没有正文。")}</div>
        ${links}
        <div class="reader-actions">
          <button class="primary" data-action="reply">回复</button>
          <button class="secondary" data-action="reply-all">回复全部</button>
          <button class="secondary" data-action="forward">转发</button>
        </div>
      </div>
    </div>
  </section>`;
}

function renderMain() {
  if (state.view === "reader") renderReader();
  else renderList();
  renderFolders();
  renderAccount();
}

async function bootstrap() {
  try {
    const data = await call("bootstrap");
    state.accounts = data.accounts || [];
    state.accountId = state.accounts[0]?.id ?? null;
    if (data.folder_data) applyFolderData(data.folder_data);
    setStatus(data.demo_status || "已连接本地邮件库");
    renderAccount();
    renderFolders();
    renderMain();
  } catch (error) {
    setStatus(`无法打开邮件库：${error}`);
    $("#main").innerHTML = `<div class="empty-state"><strong>无法打开邮件库</strong><span>${esc(String(error))}</span></div>`;
  }
}

function applyFolderData(data) {
  state.folders = data.folders || [];
  state.folderId = data.selected_folder ?? state.folders[0]?.id ?? null;
  state.messages = data.messages || [];
  state.selected.clear();
}

async function selectFolder(folderId) {
  try {
    state.folderId = folderId;
    state.search = "";
    $("#search-input").value = "";
    state.messages = await call("folder_messages", { folderId });
    state.view = "list";
    state.selected.clear();
    renderMain();
  } catch (error) {
    toast(`无法读取文件夹：${error}`);
  }
}

async function switchAccount() {
  if (state.accounts.length < 2) {
    toast("当前只有一个账户");
    return;
  }
  const index = state.accounts.findIndex((account) => account.id === state.accountId);
  const next = state.accounts[(index + 1) % state.accounts.length];
  try {
    const data = await call("account_folders", { accountId: next.id });
    state.accountId = next.id;
    applyFolderData(data);
    state.view = "list";
    renderMain();
    setStatus(`已切换到 ${next.address}`);
  } catch (error) {
    toast(`切换账户失败：${error}`);
  }
}

async function openMessage(id) {
  try {
    state.current = await call("read_message", { id });
    state.view = "reader";
    state.selected.clear();
    renderMain();
    if (state.current.unread) {
      const updated = await call("set_seen", { id, seen: true });
      state.current.unread = false;
      updateMessage(updated || { ...state.current, id, unread: false });
      const folder = state.folders.find((item) => item.id === state.current.folder_id);
      if (folder && folder.unread > 0) folder.unread -= 1;
      renderMain();
    }
  } catch (error) {
    toast(`无法读取邮件：${error}`);
  }
}

function updateMessage(updated) {
  if (!updated) return;
  const index = state.messages.findIndex((message) => message.id === updated.id);
  if (index >= 0) state.messages[index] = { ...state.messages[index], ...updated };
  if (state.current?.id === updated.id) state.current = { ...state.current, ...updated };
}

async function toggleStar(id, forced) {
  const message =
    state.messages.find((item) => item.id === id) ||
    (state.current?.id === id ? state.current : null);
  if (!message) return;
  const add = typeof forced === "boolean" ? forced : !message.flagged;
  try {
    const updated = await call("toggle_flag", { id, add });
    updateMessage(updated || { ...message, flagged: add });
    renderMain();
  } catch (error) {
    toast(`无法更新星标：${error}`);
  }
}

async function refreshList() {
  if (state.search) return runSearch();
  if (state.folderId == null) return;
  try {
    state.messages = await call("folder_messages", { folderId: state.folderId });
    state.selected.clear();
    renderMain();
    setStatus("已刷新");
  } catch (error) {
    toast(`刷新失败：${error}`);
  }
}

async function runSearch() {
  const query = $("#search-input").value.trim();
  state.search = query;
  if (!query) {
    await refreshList();
    return;
  }
  try {
    state.messages = await call("search_messages", {
      query,
      accountId: state.accountId,
    });
    state.view = "list";
    state.selected.clear();
    renderMain();
    setStatus(`搜索“${query}”：${state.messages.length} 封`);
  } catch (error) {
    toast(`搜索失败：${error}`);
  }
}

async function markRead(ids, seen) {
  for (const id of ids) {
    try {
      const updated = await call("set_seen", { id, seen });
      updateMessage(updated || { id, unread: !seen });
    } catch (error) {
      toast(`更新已读状态失败：${error}`);
      break;
    }
  }
  state.selected.clear();
  renderMain();
}

async function deleteMessages(ids) {
  if (!ids.length) return;
  if (!window.confirm(`删除 ${ids.length} 封邮件？`)) return;
  let deleted = 0;
  for (const id of ids) {
    try {
      if (await call("delete_message", { id })) deleted += 1;
    } catch (error) {
      toast(`删除失败：${error}`);
      break;
    }
  }
  state.messages = state.messages.filter((message) => !ids.includes(message.id));
  state.selected.clear();
  if (state.current && ids.includes(state.current.id)) {
    state.current = null;
    state.view = "list";
  }
  renderMain();
  toast(`已删除 ${deleted} 封邮件`);
}

function composeMessage({ to = "", cc = "", subject = "", body = "" } = {}) {
  $("#compose-to").value = to;
  $("#compose-cc").value = cc;
  $("#compose-subject").value = subject;
  $("#compose-body").value = body;
  $("#compose-status").textContent = "";
  $("#compose-panel").classList.remove("hidden");
  $("#compose-body").focus();
}

function replyMessage(mode) {
  const message = state.current;
  if (!message) return;
  const subject = /^(re|fwd?):/i.test(message.subject)
    ? message.subject
    : mode === "forward"
      ? `Fwd: ${message.subject}`
      : `Re: ${message.subject}`;
  if (mode === "forward") {
    composeMessage({
      subject,
      body: `\n\n---------- 转发的邮件 ----------\n发件人：${message.from} <${message.from_email}>\n日期：${formatFullDate(message.date)}\n主题：${message.subject}\n\n${message.body}`,
    });
    return;
  }
  const to = mode === "reply-all" ? [message.from_email, message.to].filter(Boolean).join(", ") : message.from_email;
  const cc = mode === "reply-all" ? message.cc : "";
  composeMessage({
    to,
    cc,
    subject,
    body: `\n\n---------- 原始邮件 ----------\n发件人：${message.from} <${message.from_email}>\n日期：${formatFullDate(message.date)}\n\n${message.body}`,
  });
}

async function saveDraft() {
  const to = $("#compose-to").value.trim();
  const cc = $("#compose-cc").value.trim();
  const subject = $("#compose-subject").value.trim();
  const body = $("#compose-body").value;
  $("#compose-status").textContent = "正在保存…";
  try {
    const result = await call("save_draft", { to, cc, subject, body });
    $("#compose-status").textContent = result;
    toast(result);
    if (state.folderId != null) {
      state.messages = await call("folder_messages", { folderId: state.folderId });
      renderMain();
    }
  } catch (error) {
    $("#compose-status").textContent = String(error);
    toast(`保存草稿失败：${error}`);
  }
}

function handleAction(action) {
  const selected = [...state.selected];
  switch (action) {
    case "refresh":
      refreshList();
      break;
    case "sync":
      toast("IMAP 同步将在 Tauri 版下一阶段接入");
      break;
    case "delete":
      if (state.view === "reader" && state.current) deleteMessages([state.current.id]);
      else deleteMessages(selected);
      break;
    case "mark-read":
      if (state.view === "reader" && state.current) {
        const seen = state.current.unread;
        markRead([state.current.id], seen).then(() => {
          state.current.unread = !seen;
          renderMain();
        });
      } else {
        markRead(selected, true);
      }
      break;
    case "star":
      if (state.view === "reader" && state.current) toggleStar(state.current.id);
      else selected.forEach((id) => toggleStar(id, true));
      break;
    case "move":
      toast("移动文件夹将在 Tauri 版下一阶段接入");
      break;
    case "back":
      state.view = "list";
      state.current = null;
      renderMain();
      break;
    case "reply":
      replyMessage("reply");
      break;
    case "reply-all":
      replyMessage("reply-all");
      break;
    case "forward":
      replyMessage("forward");
      break;
    default:
      break;
  }
}

function bindEvents() {
  document.addEventListener("click", (event) => {
    const theme = event.target.closest("#theme-toggle");
    if (theme) {
      state.theme = state.theme === "dark" ? "light" : "dark";
      applyTheme();
      return;
    }
    const folder = event.target.closest("[data-folder]");
    if (folder) {
      selectFolder(Number(folder.dataset.folder));
      return;
    }
    if (event.target.closest("#account-switch")) {
      switchAccount();
      return;
    }
    if (event.target.closest("#compose-btn")) {
      composeMessage();
      return;
    }
    if (event.target.closest("#settings-btn")) {
      toast("设置项将在账户接入后迁移到这里");
      return;
    }
    if (event.target.closest("#compose-close")) {
      $("#compose-panel").classList.add("hidden");
      return;
    }
    if (event.target.closest("#compose-draft")) {
      saveDraft();
      return;
    }
    const star = event.target.closest("[data-star]");
    if (star) {
      event.stopPropagation();
      toggleStar(Number(star.dataset.star));
      return;
    }
    const action = event.target.closest("[data-action]");
    if (action) {
      handleAction(action.dataset.action);
      return;
    }
    const row = event.target.closest("[data-message]");
    if (row) openMessage(Number(row.dataset.message));
  });

  document.addEventListener("change", (event) => {
    if (event.target.matches("#select-all")) {
      if (event.target.checked) {
        state.messages.forEach((message) => state.selected.add(message.id));
      } else {
        state.selected.clear();
      }
      renderMain();
      return;
    }
    if (event.target.matches(".row-check")) {
      const id = Number(event.target.dataset.check);
      if (event.target.checked) state.selected.add(id);
      else state.selected.delete(id);
      renderMain();
    }
  });

  $("#search-input").addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      runSearch();
    }
    if (event.key === "Escape") {
      $("#search-input").value = "";
      state.search = "";
      state.view = "list";
      refreshList();
    }
  });

  document.addEventListener("keydown", (event) => {
    if (event.defaultPrevented) return;
    const typing =
      event.target instanceof HTMLInputElement ||
      event.target instanceof HTMLTextAreaElement;
    if (typing) return;
    if (event.key === "/") {
      event.preventDefault();
      $("#search-input").focus();
    } else if (event.key === "c") {
      composeMessage();
    } else if (event.key === "Escape") {
      $("#compose-panel").classList.add("hidden");
      if (state.view === "reader") handleAction("back");
    }
  });

  $("#compose-send").addEventListener("click", () => {
    toast("SMTP 发送将在下一阶段接入；现在可以存草稿");
  });
}

applyTheme();
bindEvents();
bootstrap();
