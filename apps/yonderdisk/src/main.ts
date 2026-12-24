import * as api from "./api";
import {
  defaultConfig,
  idleDisplay,
  idleProvide,
  type AddressBook,
  type Config,
  type DisplayView,
  type HostStatus,
  type LogEntry,
  type MountedRow,
  type Page,
  type ProvideView,
  type Role,
  type VolumeInfo,
} from "./types";

const WINFSP = "https://winfsp.dev/rel/";

const state = {
  config: defaultConfig(),
  role: null as Role | null,
  page: "overview" as Page,
  host: { winfspInstalled: false, winfspVersion: null, elevated: false } as HostStatus,
  display: idleDisplay(),
  provide: idleProvide(),
  volumes: [] as VolumeInfo[],
  addresses: {
    publicAddrs: [],
    lanAddrs: [],
    router: "hidden",
    routerAddr: null,
  } as AddressBook,
  logs: [] as LogEntry[],
  unread: 0,
  aboutOpen: false,
  secretShown: false,
  advancedOpen: false,
  busy: false,
  formError: null as string | null,
  copied: "",
  about: {
    name: "彼盘",
    english: "YonderDisk",
    version: "0.1.0",
    summary: "把另一台电脑的磁盘显示成本机的本地磁盘。",
  },
};

let saveTimer = 0;

function esc(text: string): string {
  return text
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function mark(): string {
  return `<span class="mark" aria-hidden="true"><svg viewBox="0 0 32 32" width="26" height="26"><ellipse cx="20.5" cy="14.2" rx="7.2" ry="2.7" fill="#A84E16"/><path d="M13.3 7.2v7c0 1.5 3.2 2.7 7.2 2.7s7.2-1.2 7.2-2.7v-7" fill="#A84E16"/><ellipse cx="20.5" cy="7.2" rx="7.2" ry="2.7" fill="#A84E16"/><ellipse cx="20.5" cy="13.4" rx="6.2" ry="2.3" fill="#E8B07A"/><path d="M14.3 7.4v6c0 1.27 2.78 2.3 6.2 2.3s6.2-1.03 6.2-2.3v-6" fill="#E8B07A"/><ellipse cx="20.5" cy="7.4" rx="6.2" ry="2.3" fill="#FFDCB8"/><ellipse cx="12.2" cy="24.2" rx="9.2" ry="3.4" fill="#A84E16"/><path d="M3 14.6v9.6c0 1.88 4.12 3.4 9.2 3.4s9.2-1.52 9.2-3.4v-9.6" fill="#A84E16"/><ellipse cx="12.2" cy="14.6" rx="9.2" ry="3.4" fill="#A84E16"/><ellipse cx="12.2" cy="23.2" rx="8.2" ry="3" fill="#FFF6E8"/><path d="M4 14.8v8.4c0 1.66 3.67 3 8.2 3s8.2-1.34 8.2-3v-8.4" fill="#FFF6E8"/><ellipse cx="12.2" cy="14.8" rx="8.2" ry="3" fill="#FFF6E8"/><ellipse cx="12.2" cy="14.8" rx="2.4" ry="1" fill="#B05418"/></svg></span>`;
}

function roleName(role: Role | null): string {
  if (role === "display") return "显示磁盘";
  if (role === "provide") return "提供磁盘";
  return "";
}

function sessionBusy(): boolean {
  return state.display.phase !== "idle" || state.provide.phase === "connected" || state.busy;
}

function message(error: unknown): string {
  if (typeof error === "string") return error;
  if (error instanceof Error) return error.message;
  return "没有完成。";
}

function queueSave() {
  window.clearTimeout(saveTimer);
  saveTimer = window.setTimeout(() => {
    void api.saveConfig(state.config);
  }, 200);
}

function firewall(port: number, listen: Config["listen"]): string {
  if (listen === "tcp") return `请在防火墙里放行入站 TCP ${port}。不自动添加规则。`;
  if (listen === "quic") return `请在防火墙里放行入站 UDP ${port}。不自动添加规则。`;
  return `请在防火墙里放行入站 TCP ${port}；开了 QUIC 再放行 UDP ${port}。不自动添加规则。`;
}

function livePort(): number {
  return state.display.phase === "idle" ? state.config.port : state.display.port;
}

function liveToken(): string {
  return state.config.token;
}

function defaultAddress(): string | null {
  return state.addresses.lanAddrs[0] ?? null;
}

function connectionText(): string {
  const lines = ["彼盘 / YonderDisk"];
  const address = defaultAddress();
  if (address) lines.push(`地址：${address}`);
  lines.push(`端口：${livePort()}`);
  if (liveToken()) lines.push(`共享密钥：${liveToken()}`);
  if (state.display.fingerprint) lines.push(`证书指纹：${state.display.fingerprint}`);
  return lines.join("\n");
}

function defer(active: boolean): string {
  return active ? `<span class="defer">停止后生效</span>` : "";
}

function choice(name: string, value: string, checked: boolean, title: string, hint: string): string {
  return `<label class="choice"><input type="radio" name="${name}" value="${value}" data-field="${name}" ${checked ? "checked" : ""}><span><strong>${title}</strong>${hint ? `<span class="hint">${hint}</span>` : ""}</span></label>`;
}

function letters(): string {
  const options = [`<option value="" ${state.config.letter === "" ? "selected" : ""}>自动</option>`];
  for (let code = 65; code <= 90; code += 1) {
    const letter = String.fromCharCode(code);
    options.push(`<option value="${letter}" ${state.config.letter === letter ? "selected" : ""}>${letter}</option>`);
  }
  return options.join("");
}

function textBtn(act: string, label: string, disabled = false): string {
  const shown = state.copied === act ? "已复制" : label;
  return `<button type="button" class="text-btn" data-act="${act}" ${disabled ? "disabled" : ""}>${shown}</button>`;
}

function primary(label: string, act: string, disabled = false): string {
  return `<button type="button" class="primary" data-act="${act}" ${disabled || state.busy ? "disabled" : ""}>${esc(label)}</button>`;
}

function ghost(label: string): string {
  return `<button type="button" class="ghost" disabled>${esc(label)}</button>`;
}

function stat(label: string, value: string, note: string, noteClass = ""): string {
  return `<article class="card stat"><div class="stat-label">${label}</div><div class="stat-value">${value}</div><div class="stat-note ${noteClass}">${note}</div></article>`;
}

function displayCards(): string {
  const installed = !winfspMissing();
  const version = installed ? state.host.winfspVersion ?? "已检测到" : "需要安装";
  const elevated = state.host.elevated;
  const listening = state.display.phase !== "idle";
  const portValue = listening
    ? `${state.display.phase === "listening" ? `<span class="dot"></span>` : ""}${state.display.port}`
    : "未监听";
  const protocol = !listening
    ? state.config.listen === "tcp"
      ? "TCP"
      : state.config.listen === "quic"
        ? "UDP"
        : "TCP 和 UDP"
    : state.display.tcp && state.display.udp
      ? "TCP 和 UDP"
      : state.display.tcp
        ? "TCP"
        : "UDP";
  const diskValue = state.display.phase === "mounted" && state.display.letters.length
    ? esc(state.display.letters.join("、"))
    : "—";
  const diskNote = state.display.phase === "mounted"
    ? `${state.display.volumes.length} 个卷`
    : "未挂载";
  return `<section class="stats">
    ${stat("WinFsp", installed ? "已安装" : "未安装", esc(version), installed ? "" : "warn")}
    ${stat("权限", elevated ? "管理员" : "当前用户", elevated ? "可以挂载" : "需要提升", elevated ? "good" : "warn")}
    ${stat("监听", portValue, protocol)}
    ${stat("磁盘", diskValue, diskNote, state.display.phase === "mounted" ? "good" : "")}
  </section>`;
}

function provideCards(): string {
  const connected = state.provide.phase === "connected";
  const readOnly = connected ? state.provide.readOnly : state.config.readOnly;
  const transport = connected
    ? state.provide.transport ?? "TCP"
    : state.config.transport === "quic"
      ? "QUIC"
      : "TCP";
  const port = state.config.host.split(":").at(-1) || String(state.config.port);
  return `<section class="stats">
    ${stat("共享卷", String(state.volumes.length), "固定盘和 U 盘")}
    ${stat("连接", connected ? "已连接" : "未连接", connected ? esc(state.provide.peer ?? "—") : "—", connected ? "good" : "")}
    ${stat("传输", transport, esc(port))}
    ${stat("写入", readOnly ? "只读" : "允许", readOnly ? "对方不能改文件" : "可以写入")}
  </section>`;
}

function winfspMissing(): boolean {
  return !state.host.winfspInstalled || state.display.noticeKind === "winfsp";
}

function displayWell(): string {
  if (winfspMissing()) {
    return `<section class="well"><h2>这台电脑还没有 WinFsp</h2><p>只有这边需要。提供磁盘的那台不用装。</p><div class="actions">${primary("打开 WinFsp 2.1 下载页", "open-winfsp")}${textBtn("recheck", "重新检查")}</div></section>`;
  }
  if (!state.host.elevated) {
    return `<section class="well"><h2>需要管理员才能挂成本地盘</h2><p>提升之后会回到这一页，地址、端口和密钥还在。</p></section>`;
  }
  return "";
}

function displayHeaderButton(): string {
  if (winfspMissing()) return ghost("开始监听");
  if (!state.host.elevated) return primary("以管理员身份重新打开", "elevate");
  if (state.display.phase === "listening") return primary("停止", "stop");
  if (state.display.phase === "mounted") return primary("停止并卸载", "stop");
  return primary("开始监听", "start");
}

function mountForm(active: boolean): string {
  const tree = state.config.mountMode === "tree";
  return `<div class="field"><span class="field-label">挂载方式</span>${defer(active)}
    <div class="choices">
      ${choice("mountMode", "per-volume", !tree, "每个卷一个盘符", "从 Z 往前分配。卷标 YonderDisk-C、YonderDisk-D。")}
      ${choice("mountMode", "tree", tree, "一个盘符", "对方的 C、D 变成这个盘里的文件夹。卷标 YonderDisk。")}
    </div></div>
    <label class="field"><span class="field-label">盘符</span>${defer(active)}
      <select data-field="letter">${letters()}</select>
      <span class="hint">${tree ? "自动从 Z 往前找空闲盘符，也可以指定一个。" : "这个字母是分配的起点。"}</span>
    </label>
    <div class="field"><span class="field-label">写入</span>${defer(active)}
      <div class="choices">
        ${choice("readOnly", "false", !state.config.readOnly, "允许写入", "")}
        ${choice("readOnly", "true", state.config.readOnly, "只读", "")}
      </div>
    </div>`;
}

function noticeBlock(text: string | null): string {
  if (!text) return "";
  return `<p class="bad">${esc(text)}</p>`;
}

function displayLeft(): string {
  const phase = state.display.phase;
  const notice = state.display.notice;
  if (phase === "listening") {
    const title = notice && state.display.noticeKind !== "token" && state.display.noticeKind !== "udp" && state.display.noticeKind !== "version"
      ? esc(notice)
      : "正在等待提供磁盘的那台电脑";
    const extra = title === "正在等待提供磁盘的那台电脑" ? noticeBlock(notice) : "";
    return `<section class="card pane"><h2>${title}</h2><p class="hint">端口 ${state.display.port}</p>${extra}</section>`;
  }
  if (phase === "mounted") return mountedList();
  const blocked = winfspMissing();
  const showNotice = notice && state.display.noticeKind !== "winfsp" && !blocked ? noticeBlock(notice) : "";
  return `<section class="card pane"><h2>挂载</h2>${showNotice}${state.formError ? noticeBlock(state.formError) : ""}${mountForm(false)}</section>`;
}

function mountedList(): string {
  const readOnly = state.display.readOnly;
  const tag = readOnly ? `<span class="tag">只读</span>` : "";
  if (state.display.mode === "per-volume") {
    const rows = state.display.volumes.map((volume, index) => {
      const letter = state.display.letters[index] ?? `${volume.remoteLetter}:`;
      const rowTag = volume.readOnly ? `<span class="tag">只读</span>` : "";
      return `<li><span class="drive">${esc(letter)}</span><span>YonderDisk-${esc(volume.remoteLetter)}</span>${rowTag}</li>`;
    }).join("");
    return `<section class="card pane"><h2>已经挂上的盘</h2><ul class="rows">${rows}</ul><p class="hint">新插上的 U 盘不会自动出现，需要停止再开始。</p></section>`;
  }
  const letter = state.display.letters[0] ?? "—";
  const rows = state.display.volumes.map((volume) => volumeLine(volume)).join("");
  return `<section class="card pane"><h2 class="inline"><span class="drive">${esc(letter)}</span><span>本地磁盘</span>${tag}</h2><ul class="rows">${rows}</ul><p class="hint">新插上的 U 盘不会自动出现，需要停止再开始。</p></section>`;
}

function volumeLine(volume: MountedRow): string {
  const parts = [volume.remoteLetter, volume.fsType, volume.kind];
  if (volume.label) parts.push(volume.label);
  return `<li>${esc(parts.join("  "))}</li>`;
}

function addressRows(): string {
  const rows = state.addresses.lanAddrs.map((addr) => addrRow("局域网", addr));
  if (!rows.length) return `<p class="hint">没有找到可以给对方用的地址。</p>`;
  return rows.join("");
}

function addrRow(label: string, addr: string): string {
  return `<div class="addr"><span class="tag">${label}</span><span class="addr-value">${esc(addr)}</span>${textBtn(`copy-addr:${addr}`, "复制")}</div>`;
}

function secretField(active: boolean, canGenerate: boolean): string {
  const type = state.secretShown ? "text" : "password";
  const hint = canGenerate
    ? "由这一边生成，发给提供磁盘的那台电脑。和命令行的 --token 是同一个。"
    : "填显示磁盘那边的共享密钥。和命令行的 --token 是同一个。";
  const regen = canGenerate ? textBtn("regen", "重新生成", active) : "";
  const placeholder = canGenerate ? "" : ` placeholder="从显示磁盘那边复制过来"`;
  return `<label class="field"><span class="field-label">共享密钥</span>${defer(active)}
    <input type="${type}" data-field="token" value="${esc(active ? liveToken() : state.config.token)}" autocomplete="off" spellcheck="false"${placeholder} ${active ? "readonly" : ""}>
    <span class="secret-actions">${textBtn("toggle-secret", state.secretShown ? "隐藏" : "显示")}${textBtn("copy-token", "复制")}${regen}</span>
    <span class="hint">${hint}</span>
  </label>`;
}

function displayRight(): string {
  const active = state.display.phase !== "idle";
  const fingerprint = state.display.udp && state.display.fingerprint
    ? `<div class="addr"><span class="tag">证书指纹</span><span class="addr-value">${esc(state.display.fingerprint)}</span>${textBtn("copy-fp", "复制")}</div><p class="hint">进程每次重启都换新的。</p>`
    : "";
  if (state.display.phase === "mounted") {
    return `<section class="card pane share"><h2>对方地址</h2><p>${esc(state.display.peer ?? "—")}</p>${secretField(true, true)}${fingerprint}<div class="actions">${textBtn("copy-info", "复制连接信息")}</div><p class="hint">${esc(firewall(livePort(), state.display.udp && state.display.tcp ? "both" : state.display.udp ? "quic" : "tcp"))}</p></section>`;
  }
  return `<section class="card pane share"><h2>发给对方</h2>${addressRows()}
    <label class="field"><span class="field-label">端口</span>${defer(active)}
      <input type="number" min="1" max="65535" data-field="port" value="${state.config.port}">
    </label>
    ${secretField(active, true)}
    ${fingerprint}
    <div class="actions">${textBtn("copy-info", "复制连接信息")}</div>
    <p class="hint">${esc(firewall(livePort(), active ? (state.display.tcp && state.display.udp ? "both" : state.display.tcp ? "tcp" : "quic") : state.config.listen))}</p>
  </section>`;
}

function recentLogs(): string {
  if (!state.logs.length) {
    return `<section><div class="recent-head"><h2 class="block-title">最近</h2>${textBtn("goto-logs", "全部日志")}</div><p class="hint">还没有记录</p></section>`;
  }
  const rows = state.logs.slice(0, 3).map(logRow).join("");
  return `<section><div class="recent-head"><h2 class="block-title">最近</h2>${textBtn("goto-logs", "全部日志")}</div><div>${rows}</div></section>`;
}

function logRow(entry: LogEntry): string {
  return `<div class="log-row"><span class="log-time">${esc(entry.at)}</span><span class="tag">${esc(entry.source)}</span><span class="${entry.failure ? "bad" : ""}">${esc(entry.message)}</span></div>`;
}

function displayOverview(): string {
  return `<div class="overview">
    <header class="page-head"><div><h1>显示磁盘</h1><p class="lede">对方连上之后，资源管理器里会多出本地磁盘。</p></div>${displayHeaderButton()}</header>
    ${displayCards()}
    ${displayWell()}
    <div class="columns">${displayLeft()}${displayRight()}</div>
    ${recentLogs()}
  </div>`;
}

function provideOverview(): string {
  const connected = state.provide.phase === "connected";
  const button = primary(
    connected ? "断开" : state.busy ? "正在连接" : "连接",
    connected ? "disconnect" : "connect",
    state.busy || (!connected && state.volumes.length === 0),
  );
  const volumes = state.volumes.length
    ? `<ul class="rows">${state.volumes.map((volume) => `<li><span class="drive">${esc(volume.letter)}</span><span>${esc([volume.label, volume.fsType, volume.kind].filter(Boolean).join("  "))}</span></li>`).join("")}</ul>`
    : `<p>没有可共享的固定盘或 U 盘</p>`;
  const quic = state.config.transport === "quic";
  return `<div class="overview">
    <header class="page-head"><div><h1>提供磁盘</h1><p class="lede">连上之后，对方可以浏览下面这些盘。这台电脑不用安装 WinFsp。</p></div>${button}</header>
    ${provideCards()}
    <section class="card pane"><h2>将要共享的卷</h2>${volumes}</section>
    <section class="card pane">
      ${noticeBlock(state.provide.notice)}
      ${state.formError ? noticeBlock(state.formError) : ""}
      <label class="field"><span class="field-label">对方地址</span>${defer(connected)}
        <input type="text" data-field="host" value="${esc(state.config.host)}" placeholder="192.168.1.20:18765" spellcheck="false">
      </label>
      ${secretField(connected, false)}
      <div class="field"><span class="field-label">传输</span>${defer(connected)}
        <div class="choices">
          ${choice("transport", "tcp", !quic, "TCP", "")}
          ${choice("transport", "quic", quic, "QUIC", "")}
        </div>
      </div>
      ${quic ? `<label class="field"><span class="field-label">证书指纹</span>${defer(connected)}<input type="text" data-field="certHash" value="${esc(state.config.certHash)}" placeholder="可以留空" spellcheck="false"><span class="hint">这是命令行的 --cert-hash，用来核对显示磁盘那边的 QUIC 证书。留空则只校验共享密钥。</span></label>` : ""}
      <div class="field"><span class="field-label">写入</span>${defer(connected)}
        <div class="choices">
          ${choice("readOnly", "false", !state.config.readOnly, "允许写入", "")}
          ${choice("readOnly", "true", state.config.readOnly, "只读", "对方不能改文件")}
        </div>
      </div>
    </section>
    ${recentLogs()}
  </div>`;
}

function logsPage(): string {
  const tools = `<div class="log-tools">${textBtn("copy-logs", "复制")}${textBtn("clear-logs", "清空")}</div>`;
  const body = state.logs.length
    ? state.logs.map(logRow).join("")
    : `<div class="empty">还没有记录</div>`;
  return `<div class="logs"><header class="log-head"><h1>日志</h1>${tools}</header>${body}</div>`;
}

function settingsPage(): string {
  const active = sessionBusy();
  const display = state.role === "display";
  const listen = `<div class="field"><span class="field-label">协议</span>${defer(active)}
    <div class="choices">
      ${choice("listen", "both", state.config.listen === "both", "TCP 和 QUIC", "")}
      ${choice("listen", "tcp", state.config.listen === "tcp", "仅 TCP", "")}
      ${choice("listen", "quic", state.config.listen === "quic", "仅 QUIC", "")}
    </div></div>
    <label class="field"><span class="field-label">端口</span>${defer(active)}
      <input type="number" min="1" max="65535" data-field="port" value="${state.config.port}">
    </label>
    <label class="field"><span class="field-label">单次操作超时</span><span class="hint">秒，至少 1</span>
      <input type="number" min="1" data-field="rpcTimeoutSecs" value="${state.config.rpcTimeoutSecs}">
    </label>
    <p class="hint">${esc(firewall(state.config.port, state.config.listen))} ${textBtn("copy-port", "复制端口")}</p>`;
  const advanced = state.advancedOpen
    ? `<div>
        <label class="field"><span class="field-label">单次读写块</span><span class="hint">KiB，64–4096，默认 1024</span>
          <input type="number" min="64" max="4096" data-field="chunkKib" value="${state.config.chunkKib}">
        </label>
        <label class="field"><span class="field-label">单文件上限</span><span class="hint">GiB，默认 8</span>
          <input type="number" min="1" data-field="maxFileGib" value="${state.config.maxFileGib}">
        </label>
        <label class="field"><span class="field-label">一次连接的流量上限</span><span class="hint">GiB，默认 64</span>
          <input type="number" min="1" data-field="maxSessionGib" value="${state.config.maxSessionGib}">
        </label>
      </div>`
    : "";
  const provide = `<div>${textBtn("toggle-advanced", state.advancedOpen ? "收起高级" : "高级")}${advanced}</div>`;
  return `<div class="settings"><h1>设置</h1>
    ${display ? listen : provide}
    <label class="check"><input type="checkbox" data-field="verbose" ${state.config.verbose ? "checked" : ""}><span>详细日志</span></label>
    <label class="check"><input type="checkbox" data-field="remember" ${state.config.remember ? "checked" : ""}><span>记住角色、地址、端口和密钥<span class="hint">这些只写在本机，密钥只发给另一台彼盘。</span></span></label>
    <div class="actions">${textBtn("about", "关于")}</div>
  </div>`;
}

function shell(body: string): string {
  const role = roleName(state.role);
  const unread = state.unread > 0 ? `<span class="badge">${state.unread}</span>` : "";
  const locked = state.display.phase !== "idle" || state.provide.phase === "connected";
  return `<div class="shell"><aside class="sidebar">
      <div class="brand">${mark()}<div><div class="brand-name">彼盘</div><div class="brand-role">${role}</div></div></div>
      <nav class="nav">
        <button type="button" data-act="nav-overview" ${state.page === "overview" ? `aria-current="page"` : ""}>概览</button>
        <button type="button" data-act="nav-logs" ${state.page === "logs" ? `aria-current="page"` : ""}>日志${unread}</button>
        <button type="button" data-act="nav-settings" ${state.page === "settings" ? `aria-current="page"` : ""}>设置</button>
      </nav>
      <div class="side-foot"><div class="foot-role">${role}</div>${textBtn("switch-role", "切换角色", locked)}${locked ? `<div class="hint">先停止</div>` : ""}</div>
    </aside><main class="content">${body}</main></div>${aboutDialog()}`;
}

function rolePage(): string {
  return `<div class="role-page"><div class="brand">${mark()}<div><div class="brand-name">彼盘</div><div class="brand-role">YonderDisk</div></div></div>
    <div class="role-center"><h1>这台电脑是哪一边？</h1><p class="lede">两台电脑各开一次，各选一边。共享密钥由显示磁盘那边生成，提供磁盘这边填进去。</p>
      <div class="role-grid">
        <button type="button" class="role-card" data-act="role-provide"><h2>提供磁盘</h2><p>磁盘在这台电脑上。</p><ul><li>不用安装 WinFsp</li><li>不用管理员</li><li>连上之后，对方可以浏览列出的盘</li></ul></button>
        <button type="button" class="role-card" data-act="role-display"><h2>显示磁盘</h2><p>磁盘要出现在这台电脑上。</p><ul><li>需要安装 WinFsp 2.1</li><li>需要管理员</li><li>对方的盘会显示为本地磁盘</li></ul></button>
      </div>
    </div></div>${aboutDialog()}`;
}

function aboutDialog(): string {
  if (!state.aboutOpen) return "";
  const about = state.about;
  return `<div class="scrim" data-act="close-about"><section class="card dialog" data-act="noop"><h2>关于</h2><p class="drive">${esc(about.name)}</p><p class="en">${esc(about.english)}</p><p>版本 ${esc(about.version)}</p><p>${esc(about.summary)}</p><p class="hint">WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos</p><div class="actions">${textBtn("open-winfsp", "WinFsp")}${textBtn("close-about", "关闭")}</div></section></div>`;
}

function view(): string {
  if (!state.role) return rolePage();
  const body = state.page === "logs"
    ? logsPage()
    : state.page === "settings"
      ? settingsPage()
      : state.role === "display"
        ? displayOverview()
        : provideOverview();
  return shell(body);
}

function render() {
  const root = document.querySelector("#app");
  if (!root) return;
  const pane = root.querySelector(".content");
  const scroll = pane instanceof HTMLElement ? pane.scrollTop : 0;
  const active = document.activeElement;
  const field = active instanceof HTMLElement ? active.dataset.field ?? "" : "";
  const start = active instanceof HTMLInputElement ? active.selectionStart : null;
  root.innerHTML = view();
  const nextPane = root.querySelector(".content");
  if (nextPane instanceof HTMLElement) nextPane.scrollTop = scroll;
  if (!field) return;
  const next = root.querySelector(`[data-field="${CSS.escape(field)}"]`);
  if (next instanceof HTMLInputElement && next.type !== "radio" && next.type !== "checkbox") {
    next.focus({ preventScroll: true });
    if (next.type === "number") return;
    if (start != null) next.setSelectionRange(start, start);
  }
}

async function refreshAddresses() {
  if (state.role !== "display") return;
  state.addresses = await api.addresses(livePort());
}

async function copy(text: string, id: string) {
  await api.copyText(text);
  state.copied = id;
  render();
  window.setTimeout(() => {
    if (state.copied === id) {
      state.copied = "";
      render();
    }
  }, 1200);
}

function applyField(field: string, value: string, live = false) {
  const config = state.config;
  if (value.trim() === "" && field !== "token" && field !== "host" && field !== "certHash" && field !== "letter") return;
  if (field === "port") {
    const port = Number(value);
    if (live) {
      if (!Number.isInteger(port) || port < 1 || port > 65535) return;
      config.port = port;
    } else {
      config.port = clamp(value, 1, 65535, config.port);
    }
  } else if (field === "token") config.token = value;
  else if (field === "host") config.host = value;
  else if (field === "certHash") config.certHash = value;
  else if (field === "letter") config.letter = value;
  else if (field === "mountMode" && (value === "tree" || value === "per-volume")) config.mountMode = value;
  else if (field === "readOnly") config.readOnly = value === "true";
  else if (field === "listen" && (value === "both" || value === "tcp" || value === "quic")) config.listen = value;
  else if (field === "transport" && (value === "tcp" || value === "quic")) config.transport = value;
  else if (field === "rpcTimeoutSecs") config.rpcTimeoutSecs = clamp(value, 1, 86400, config.rpcTimeoutSecs);
  else if (field === "chunkKib") config.chunkKib = clamp(value, 64, 4096, config.chunkKib);
  else if (field === "maxFileGib") config.maxFileGib = clamp(value, 1, 1024, config.maxFileGib);
  else if (field === "maxSessionGib") config.maxSessionGib = clamp(value, 1, 4096, config.maxSessionGib);
  else if (field === "verbose") config.verbose = value === "true";
  else if (field === "remember") config.remember = value === "true";
  else return;
  state.formError = null;
  queueSave();
  if (live && field === "port") return;
  const redraw = field === "port" || field === "mountMode" || field === "letter" || field === "readOnly"
    || field === "listen" || field === "transport" || field === "verbose" || field === "remember";
  if (field === "port" && state.display.phase === "idle") {
    void refreshAddresses().then(render);
    return;
  }
  if (redraw) render();
}

function clamp(value: string, min: number, max: number, fallback: number): number {
  const number = Number(value);
  if (!Number.isFinite(number)) return fallback;
  return Math.min(max, Math.max(min, Math.trunc(number)));
}

async function choose(role: Role) {
  state.role = role;
  state.page = "overview";
  state.config.role = role;
  state.formError = null;
  if (role === "display" && !state.config.token) state.config.token = await api.generateToken();
  await api.saveConfig(state.config);
  if (role === "display") await refreshAddresses();
  if (role === "provide") state.volumes = await api.listVolumes();
  render();
}

async function start() {
  state.busy = true;
  state.formError = null;
  render();
  try {
    await api.startListen({
      port: state.config.port,
      token: state.config.token,
      listen: state.config.listen,
      mountMode: state.config.mountMode,
      letter: state.config.letter,
      readOnly: state.config.readOnly,
      rpcTimeoutSecs: state.config.rpcTimeoutSecs,
    });
    await refreshAddresses();
  } catch (error) {
    state.formError = message(error);
  } finally {
    state.busy = false;
    render();
  }
}

async function connect() {
  state.busy = true;
  state.formError = null;
  render();
  try {
    await api.connectPeer({
      host: state.config.host.trim(),
      token: state.config.token,
      transport: state.config.transport,
      certHash: state.config.transport === "quic" ? state.config.certHash.trim() : "",
      readOnly: state.config.readOnly,
      chunkKib: state.config.chunkKib,
      maxFileGib: state.config.maxFileGib,
      maxSessionGib: state.config.maxSessionGib,
    });
  } catch (error) {
    state.formError = message(error);
    state.busy = false;
    render();
  }
}

async function elevate() {
  state.config.role = "display";
  state.config.elevateOnce = true;
  await api.saveConfig(state.config);
  state.config.elevateOnce = false;
  try {
    await api.elevate();
    state.host = await api.hostStatus();
  } catch (error) {
    state.config.elevateOnce = false;
    await api.saveConfig(state.config);
    state.formError = message(error);
    render();
  }
}

async function handle(act: string, node: HTMLElement) {
  if (act === "noop") return;
  if (act === "role-display") return choose("display");
  if (act === "role-provide") return choose("provide");
  if (act === "nav-overview") {
    state.page = "overview";
    if (state.role === "provide") state.volumes = await api.listVolumes();
    render();
    return;
  }
  if (act === "nav-logs" || act === "goto-logs") {
    state.page = "logs";
    state.unread = 0;
    render();
    return;
  }
  if (act === "nav-settings") {
    state.page = "settings";
    render();
    return;
  }
  if (act === "switch-role") {
    if (state.display.phase !== "idle" || state.provide.phase === "connected") return;
    state.role = null;
    state.config.role = null;
    state.page = "overview";
    queueSave();
    render();
    return;
  }
  if (act === "start") return start();
  if (act === "stop") {
    state.busy = true;
    render();
    await api.stopListen();
    state.busy = false;
    render();
    return;
  }
  if (act === "connect") return connect();
  if (act === "disconnect") {
    state.busy = true;
    render();
    await api.disconnectPeer();
    state.busy = false;
    render();
    return;
  }
  if (act === "elevate") return elevate();
  if (act === "open-winfsp") return api.openUrl(WINFSP);
  if (act === "recheck") {
    state.host = await api.recheckHost();
    state.display.notice = null;
    state.display.noticeKind = null;
    render();
    return;
  }
  if (act === "toggle-secret") {
    state.secretShown = !state.secretShown;
    render();
    return;
  }
  if (act === "regen") {
    if (state.role !== "display") return;
    state.config.token = await api.generateToken();
    queueSave();
    render();
    return;
  }
  if (act === "copy-token") return copy(liveToken(), act);
  if (act === "copy-info") return copy(connectionText(), act);
  if (act === "copy-fp") return copy(state.display.fingerprint ?? "", act);
  if (act === "copy-port") return copy(String(state.config.port), act);
  if (act.startsWith("copy-addr:")) return copy(act.slice("copy-addr:".length), act);
  if (act === "copy-logs") {
    const text = state.logs.map((entry) => `${entry.at}  ${entry.source}  ${entry.message}`).join("\n");
    return copy(text, act);
  }
  if (act === "clear-logs") {
    await api.clearLogs();
    state.logs = [];
    state.unread = 0;
    render();
    return;
  }
  if (act === "toggle-advanced") {
    state.advancedOpen = !state.advancedOpen;
    render();
    return;
  }
  if (act === "about") {
    state.aboutOpen = true;
    render();
    return;
  }
  if (act === "close-about") {
    state.aboutOpen = false;
    render();
  }
  void node;
}

document.body.addEventListener("click", (event) => {
  const node = (event.target as HTMLElement | null)?.closest<HTMLElement>("[data-act]");
  if (!node) return;
  void handle(node.dataset.act ?? "", node);
});

document.body.addEventListener("change", (event) => {
  const target = event.target;
  if (!(target instanceof HTMLInputElement || target instanceof HTMLSelectElement)) return;
  const field = target.dataset.field;
  if (!field) return;
  const value = target instanceof HTMLInputElement && (target.type === "checkbox" || target.type === "radio")
    ? target.type === "checkbox" ? String(target.checked) : target.value
    : target.value;
  applyField(field, value);
});

document.body.addEventListener("input", (event) => {
  const target = event.target;
  if (!(target instanceof HTMLInputElement)) return;
  if (target.type === "radio" || target.type === "checkbox" || !target.dataset.field) return;
  applyField(target.dataset.field, target.value, true);
});

document.addEventListener("keydown", (event) => {
  if (event.key === "Escape" && state.aboutOpen) {
    state.aboutOpen = false;
    render();
  }
});

function onLog(entry: LogEntry) {
  state.logs.unshift(entry);
  if (state.logs.length > 400) state.logs.length = 400;
  if (entry.failure && state.page !== "logs") state.unread += 1;
  render();
}

async function boot() {
  await api.onEvent<DisplayView>("display", (view) => {
    state.display = view;
    state.busy = false;
    render();
  });
  await api.onEvent<ProvideView>("provide", (view) => {
    state.provide = view;
    state.busy = false;
    render();
  });
  await api.onEvent<LogEntry>("log", onLog);
  await api.onEvent<{ addr: string | null }>("router", (update) => {
    state.addresses.router = update.addr ? "ready" : "empty";
    state.addresses.routerAddr = update.addr;
    render();
  });
  state.config = await api.loadConfig();
  state.host = await api.hostStatus();
  const current = await api.session();
  state.display = current.display;
  state.provide = current.provide;
  state.about = await api.about();
  state.logs = (await api.logHistory()).reverse();
  state.role = state.config.role;
  const page = api.previewPage();
  if (page) state.page = page;
  if (state.role === "display" && !state.config.token) {
    state.config.token = await api.generateToken();
    await api.saveConfig(state.config);
  }
  if (state.role === "display") await refreshAddresses();
  if (state.role === "provide") state.volumes = await api.listVolumes();
  render();
}

void boot();
