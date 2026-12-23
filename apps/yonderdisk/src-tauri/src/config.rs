//! Local config. Elevation relaunches the same exe, so the form has to be on disk first.

use std::fs;
use std::path::PathBuf;

use diskmap_protocol::DEFAULT_PORT;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub remember: bool,
    pub role: Option<String>,
    pub port: u16,
    pub token: String,
    pub host: String,
    pub listen: String,
    pub mount_mode: String,
    pub letter: String,
    pub read_only: bool,
    pub rpc_timeout_secs: u64,
    pub chunk_kib: u32,
    pub max_file_gib: u64,
    pub max_session_gib: u64,
    pub transport: String,
    pub cert_hash: String,
    pub verbose: bool,
    pub elevate_once: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            remember: true,
            role: None,
            port: DEFAULT_PORT,
            token: String::new(),
            host: String::new(),
            listen: "both".into(),
            mount_mode: "per-volume".into(),
            letter: String::new(),
            read_only: false,
            rpc_timeout_secs: 120,
            chunk_kib: 1024,
            max_file_gib: 8,
            max_session_gib: 64,
            transport: "tcp".into(),
            cert_hash: String::new(),
            verbose: false,
            elevate_once: false,
        }
    }
}

pub fn path() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join("YonderDisk").join("config.json")
}

pub fn load() -> Config {
    let path = path();
    let mut config = fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    sanitize(&mut config);
    if config.elevate_once {
        config.elevate_once = false;
        let _ = save(&config);
        return config;
    }
    if !config.remember {
        hide_secrets(&mut config);
    }
    config
}

pub fn save(config: &Config) -> Result<(), String> {
    let mut stored = config.clone();
    sanitize(&mut stored);
    if !stored.remember && !stored.elevate_once {
        hide_secrets(&mut stored);
    }
    let path = path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("无法写入本机配置：{err}"))?;
    }
    let bytes = serde_json::to_vec_pretty(&stored).map_err(|err| err.to_string())?;
    fs::write(path, bytes).map_err(|err| format!("无法写入本机配置：{err}"))
}

fn hide_secrets(config: &mut Config) {
    config.role = None;
    config.token.clear();
    config.host.clear();
    config.port = DEFAULT_PORT;
}

fn sanitize(config: &mut Config) {
    if config.port == 0 {
        config.port = DEFAULT_PORT;
    }
    if !matches!(config.listen.as_str(), "both" | "tcp" | "quic") {
        config.listen = "both".into();
    }
    if !matches!(config.mount_mode.as_str(), "tree" | "per-volume") {
        config.mount_mode = "per-volume".into();
    }
    if !matches!(config.transport.as_str(), "tcp" | "quic") {
        config.transport = "tcp".into();
    }
    if config
        .role
        .as_deref()
        .is_some_and(|role| role != "display" && role != "provide")
    {
        config.role = None;
    }
    if config.rpc_timeout_secs == 0 {
        config.rpc_timeout_secs = 120;
    }
    if !(64..=4096).contains(&config.chunk_kib) {
        config.chunk_kib = 1024;
    }
    if config.max_file_gib == 0 {
        config.max_file_gib = 8;
    }
    if config.max_session_gib == 0 {
        config.max_session_gib = 64;
    }
    config.letter = config
        .letter
        .chars()
        .find(|ch| ch.is_ascii_alphabetic())
        .map(|ch| ch.to_ascii_uppercase().to_string())
        .unwrap_or_default();
    config.cert_hash = config.cert_hash.trim().to_string();
}
