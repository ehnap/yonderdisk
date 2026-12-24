import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import * as preview from "./preview";
import type {
  About,
  AddressBook,
  Config,
  ConnectRequest,
  DisplayView,
  HostStatus,
  ListenRequest,
  LogEntry,
  ProvideView,
  Session,
  VolumeInfo,
} from "./types";

export function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function onEvent<T>(name: string, handler: (payload: T) => void): Promise<() => void> {
  if (!inTauri()) return preview.on(name, (payload) => handler(payload as T));
  const unlisten = await listen<T>(name, (event) => handler(event.payload));
  return unlisten;
}

export function loadConfig(): Promise<Config> {
  return inTauri() ? invoke("load_config") : Promise.resolve(preview.loadConfig());
}

export function saveConfig(config: Config): Promise<void> {
  return inTauri() ? invoke("save_config", { config }) : Promise.resolve(preview.saveConfig(config));
}

export function about(): Promise<About> {
  return inTauri()
    ? invoke("about")
    : Promise.resolve({
        name: "彼盘",
        english: "YonderDisk",
        version: "0.1.1",
        summary: "把另一台电脑的磁盘显示成本机的本地磁盘。",
      });
}

export function hostStatus(): Promise<HostStatus> {
  return inTauri() ? invoke("host_status") : Promise.resolve(preview.hostStatus());
}

export function recheckHost(): Promise<HostStatus> {
  return inTauri() ? invoke("recheck_host") : Promise.resolve(preview.recheckHost());
}

export function listVolumes(): Promise<VolumeInfo[]> {
  return inTauri() ? invoke("list_volumes") : Promise.resolve(preview.listVolumes());
}

export function addresses(port: number): Promise<AddressBook> {
  return inTauri() ? invoke("addresses", { port }) : Promise.resolve(preview.addresses(port));
}

export function session(): Promise<Session> {
  return inTauri() ? invoke("session") : Promise.resolve(preview.session());
}

export function logHistory(): Promise<LogEntry[]> {
  return inTauri() ? invoke("log_history") : Promise.resolve(preview.logHistory());
}

export function clearLogs(): Promise<void> {
  return inTauri() ? invoke("clear_logs") : Promise.resolve(preview.clearLogs());
}

export function generateToken(): Promise<string> {
  return inTauri() ? invoke("generate_token") : Promise.resolve(preview.generateToken());
}

export function copyText(text: string): Promise<void> {
  return inTauri() ? invoke("copy_text", { text }) : preview.copyText(text);
}

export function openUrl(url: string): Promise<void> {
  return inTauri() ? invoke("open_url", { url }) : Promise.resolve(preview.openUrl(url));
}

export function elevate(): Promise<void> {
  return inTauri() ? invoke("elevate") : Promise.resolve(preview.elevate());
}

export function startListen(request: ListenRequest): Promise<void> {
  return inTauri() ? invoke("start_listen", { request }) : preview.startListen(request);
}

export function stopListen(): Promise<void> {
  return inTauri() ? invoke("stop_listen") : preview.stopListen();
}

export function connectPeer(request: ConnectRequest): Promise<void> {
  return inTauri() ? invoke("connect_peer", { request }) : preview.connectPeer(request);
}

export function disconnectPeer(): Promise<void> {
  return inTauri() ? invoke("disconnect_peer") : preview.disconnectPeer();
}

export function previewPage() {
  return inTauri() ? null : preview.initialPage();
}
