import {
  defaultConfig,
  idleDisplay,
  idleProvide,
  type AddressBook,
  type Config,
  type ConnectRequest,
  type DisplayView,
  type HostStatus,
  type ListenRequest,
  type LogEntry,
  type ProvideView,
  type Session,
  type VolumeInfo,
} from "./types";

type Handler = (payload: unknown) => void;
const handlers = new Map<string, Set<Handler>>();

const sampleVolumes: VolumeInfo[] = [
  { letter: "C:", label: "Windows", fsType: "NTFS", kind: "固定", readOnly: false },
  { letter: "D:", label: "Data", fsType: "NTFS", kind: "固定", readOnly: false },
];

const world = {
  config: defaultConfig(),
  host: { winfspInstalled: true, winfspVersion: "2.1", elevated: true } as HostStatus,
  display: idleDisplay(),
  provide: idleProvide(),
  volumes: sampleVolumes,
  logs: [] as LogEntry[],
  nextLog: 1,
  page: "" as string,
};

function clock(): string {
  const now = new Date();
  const pad = (n: number) => String(n).padStart(2, "0");
  return `${pad(now.getHours())}:${pad(now.getMinutes())}:${pad(now.getSeconds())}`;
}

function log(source: string, message: string, failure = false) {
  const entry = {
    id: world.nextLog++,
    at: clock(),
    source,
    message,
    failure,
  };
  world.logs.push(entry);
  emit("log", entry);
}

function emit(event: string, payload: unknown) {
  handlers.get(event)?.forEach((handler) => handler(payload));
}

function applyHash() {
  const name = location.hash.replace("#", "");
  world.page = name;
  world.config.token = "preview-secret-value";
  world.config.host = "192.168.1.20:18765";
  if (name === "role" || name === "") {
    world.config.role = null;
    world.config.token = "";
    return;
  }
  if (name === "provide" || name === "empty" || name === "connected") {
    world.config.role = "provide";
  } else {
    world.config.role = "display";
  }
  world.host = { winfspInstalled: true, winfspVersion: "2.1", elevated: true };
  if (name === "winfsp") {
    world.host = { winfspInstalled: false, winfspVersion: null, elevated: false };
  }
  if (name === "admin") {
    world.host = { winfspInstalled: true, winfspVersion: "2.1", elevated: false };
  }
  if (name === "empty") world.volumes = [];
  if (name === "wait" || name === "token") {
    world.display = {
      ...idleDisplay(),
      phase: "listening",
      port: 18765,
      tcp: true,
      udp: true,
      fingerprint: "ab".repeat(32),
      notice: name === "token" ? "共享密钥不一致。这条连接已拒绝，窗口继续等待。" : null,
      noticeKind: name === "token" ? "token" : null,
    };
  }
  if (name === "mounted") {
    world.display = {
      ...idleDisplay(),
      phase: "mounted",
      letters: ["Z:"],
      mode: "tree",
      peer: "192.168.1.8:51234",
      transport: "TCP",
      readOnly: false,
      volumes: [
        { remoteLetter: "C", label: "Windows", fsType: "NTFS", kind: "固定", readOnly: false },
        { remoteLetter: "D", label: "Data", fsType: "NTFS", kind: "固定", readOnly: false },
      ],
    };
  }
  if (name === "connected") {
    world.provide = {
      phase: "connected",
      peer: "192.168.1.20:18765",
      transport: "TCP",
      readOnly: false,
      notice: null,
    };
  }
  if (name === "logs" || name === "mounted") {
    log("监听", "开始监听 18765");
    log("连接", "共享密钥不一致。这条连接已拒绝，窗口继续等待。", true);
    log("挂载", "已挂载 Z:");
  }
}

applyHash();

export function initialPage(): "overview" | "logs" | "settings" | null {
  if (world.page === "logs") return "logs";
  if (world.page === "settings") return "settings";
  return null;
}

export function on(event: string, handler: Handler): () => void {
  const set = handlers.get(event) ?? new Set();
  set.add(handler);
  handlers.set(event, set);
  return () => set.delete(handler);
}

export function loadConfig(): Config {
  return structuredClone(world.config);
}

export function saveConfig(config: Config) {
  world.config = structuredClone(config);
}

export function hostStatus(): HostStatus {
  return { ...world.host };
}

export function recheckHost(): HostStatus {
  if (world.page === "winfsp") {
    world.host = { winfspInstalled: true, winfspVersion: "2.1", elevated: world.host.elevated };
    world.page = "ready";
  }
  return hostStatus();
}

export function listVolumes(): VolumeInfo[] {
  return structuredClone(world.volumes);
}

export function addresses(port: number): AddressBook {
  const lan = [`192.168.1.20:${port}`];
  return {
    publicAddrs: [],
    lanAddrs: lan,
    router: "ready",
    routerAddr: "203.0.113.8",
  };
}

export function session(): Session {
  return {
    display: structuredClone(world.display),
    provide: structuredClone(world.provide),
  };
}

export function logHistory(): LogEntry[] {
  return structuredClone(world.logs);
}

export function clearLogs() {
  world.logs = [];
}

export function generateToken(): string {
  const bytes = new Uint8Array(32);
  crypto.getRandomValues(bytes);
  return btoa(String.fromCharCode(...bytes)).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
}

export async function copyText(text: string) {
  await navigator.clipboard.writeText(text);
}

export function openUrl(url: string) {
  window.open(url, "_blank", "noopener");
}

export function elevate() {
  world.host = { ...world.host, elevated: true };
}

export async function startListen(request: ListenRequest) {
  if (!request.token) throw new Error("共享密钥需要 1–256 字节，不能包含空字符。");
  world.display = {
    ...world.display,
    phase: "listening",
    port: request.port,
    mode: request.mountMode,
    readOnly: request.readOnly,
    tcp: request.listen !== "quic",
    udp: request.listen !== "tcp",
    fingerprint: request.listen === "tcp" ? null : "cd".repeat(32),
    notice: null,
    noticeKind: null,
    peer: null,
    letters: [],
    volumes: [],
  };
  emit("display", world.display);
  log("监听", `开始监听 ${request.port}`);
}

export async function stopListen() {
  const was = world.display.phase;
  world.display = {
    ...idleDisplay(),
    port: world.display.port,
    mode: world.display.mode,
    readOnly: world.display.readOnly,
  };
  emit("display", world.display);
  log(was === "mounted" ? "挂载" : "监听", was === "mounted" ? "已停止并卸载" : "已停止");
}

export async function connectPeer(request: ConnectRequest) {
  if (!request.host.includes(":")) throw new Error("请填写对方地址，例如 192.168.1.20:18765");
  if (!request.token) throw new Error("共享密钥需要 1–256 字节，不能包含空字符。");
  world.provide = {
    phase: "connected",
    peer: request.host,
    transport: request.transport === "quic" ? "QUIC" : "TCP",
    readOnly: request.readOnly,
    notice: null,
  };
  emit("provide", world.provide);
  log("共享", `已连接 ${request.host}`);
}

export async function disconnectPeer() {
  world.provide = idleProvide();
  emit("provide", world.provide);
  log("连接", "已断开");
}
