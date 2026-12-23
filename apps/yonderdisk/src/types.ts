export type Role = "display" | "provide";
export type Page = "overview" | "logs" | "settings";
export type ListenMode = "both" | "tcp" | "quic";
export type MountMode = "tree" | "per-volume";
export type TransportName = "tcp" | "quic";

export interface Config {
  remember: boolean;
  role: Role | null;
  port: number;
  token: string;
  host: string;
  listen: ListenMode;
  mountMode: MountMode;
  letter: string;
  readOnly: boolean;
  rpcTimeoutSecs: number;
  chunkKib: number;
  maxFileGib: number;
  maxSessionGib: number;
  transport: TransportName;
  certHash: string;
  verbose: boolean;
  elevateOnce: boolean;
}

export interface HostStatus {
  winfspInstalled: boolean;
  winfspVersion: string | null;
  elevated: boolean;
}

export interface MountedRow {
  remoteLetter: string;
  label: string;
  fsType: string;
  kind: string;
  readOnly: boolean;
}

export interface DisplayView {
  phase: "idle" | "listening" | "mounted";
  port: number;
  tcp: boolean;
  udp: boolean;
  fingerprint: string | null;
  peer: string | null;
  transport: string | null;
  letters: string[];
  volumes: MountedRow[];
  mode: MountMode;
  readOnly: boolean;
  notice: string | null;
  noticeKind: string | null;
}

export interface ProvideView {
  phase: "idle" | "connected";
  peer: string | null;
  transport: string | null;
  readOnly: boolean;
  notice: string | null;
}

export interface VolumeInfo {
  letter: string;
  label: string;
  fsType: string;
  kind: string;
  readOnly: boolean;
}

export interface AddressBook {
  publicAddrs: string[];
  lanAddrs: string[];
  router: "hidden" | "pending" | "empty" | "ready";
  routerAddr: string | null;
}

export interface LogEntry {
  id: number;
  at: string;
  source: string;
  message: string;
  failure: boolean;
}

export interface About {
  name: string;
  english: string;
  version: string;
  summary: string;
}

export interface Session {
  display: DisplayView;
  provide: ProvideView;
}

export interface ListenRequest {
  port: number;
  token: string;
  listen: ListenMode;
  mountMode: MountMode;
  letter: string;
  readOnly: boolean;
  rpcTimeoutSecs: number;
}

export interface ConnectRequest {
  host: string;
  token: string;
  transport: TransportName;
  certHash: string;
  readOnly: boolean;
  chunkKib: number;
  maxFileGib: number;
  maxSessionGib: number;
}

export function defaultConfig(): Config {
  return {
    remember: true,
    role: null,
    port: 18765,
    token: "",
    host: "",
    listen: "both",
    mountMode: "per-volume",
    letter: "",
    readOnly: false,
    rpcTimeoutSecs: 120,
    chunkKib: 1024,
    maxFileGib: 8,
    maxSessionGib: 64,
    transport: "tcp",
    certHash: "",
    verbose: false,
    elevateOnce: false,
  };
}

export function idleDisplay(): DisplayView {
  return {
    phase: "idle",
    port: 18765,
    tcp: true,
    udp: true,
    fingerprint: null,
    peer: null,
    transport: null,
    letters: [],
    volumes: [],
    mode: "per-volume",
    readOnly: false,
    notice: null,
    noticeKind: null,
  };
}

export function idleProvide(): ProvideView {
  return {
    phase: "idle",
    peer: null,
    transport: null,
    readOnly: false,
    notice: null,
  };
}
