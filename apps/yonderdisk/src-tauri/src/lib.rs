//! 彼盘 / YonderDisk. The window shares listen, connect, and unmount with the CLIs.

mod addr;
mod config;
mod host;
mod notices;
mod run;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use serde::Serialize;
use tauri::{AppHandle, Manager, State, WindowEvent};
use tracing::Subscriber;
use tracing_subscriber::layer::Layer;
use tracing_subscriber::prelude::*;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::EnvFilter;

use crate::run::Inner;

pub struct App {
    inner: Arc<Inner>,
}

static PROCESS: OnceLock<Arc<Inner>> = OnceLock::new();
static CLOSING: AtomicBool = AtomicBool::new(false);

pub fn webview_present() -> bool {
    host::webview_present()
}

pub fn install_webview() -> bool {
    host::install_webview()
}

pub fn run() {
    let inner = Arc::new(Inner::new());
    let _ = PROCESS.set(Arc::clone(&inner));
    let layer = UiLayer {
        inner: Arc::clone(&inner),
    };
    let filter = if std::env::var_os("RUST_LOG").is_some() {
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"))
    } else {
        EnvFilter::new("diskmap_server=debug,diskmap_client=debug,yonderdisk=debug")
    };
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(layer)
        .try_init();

    tauri::Builder::default()
        .manage(App { inner })
        .invoke_handler(tauri::generate_handler![
            load_config,
            save_config,
            about,
            host_status,
            recheck_host,
            list_volumes,
            addresses,
            generate_token,
            copy_text,
            open_url,
            elevate,
            log_history,
            clear_logs,
            session,
            start_listen,
            stop_listen,
            connect_peer,
            disconnect_peer,
        ])
        .setup(|app| {
            let state = app.state::<App>();
            state.inner.set_handle(app.handle().clone());
            install_ctrl_handler();
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if CLOSING.swap(true, Ordering::SeqCst) {
                    return;
                }
                api.prevent_close();
                let window = window.clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(inner) = PROCESS.get() {
                        run::stop_listen(inner).await;
                        run::stop_provide(inner).await;
                    }
                    let _ = window.destroy();
                });
            }
        })
        .run(tauri::generate_context!())
        .expect("彼盘窗口没有起来");
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct About {
    name: &'static str,
    english: &'static str,
    version: &'static str,
    summary: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HostStatus {
    winfsp_installed: bool,
    winfsp_version: Option<String>,
    elevated: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Session {
    display: run::DisplayView,
    provide: run::ProvideView,
}

#[tauri::command]
fn load_config(state: State<App>) -> config::Config {
    let config = config::load();
    state.inner.verbose.store(config.verbose, Ordering::Relaxed);
    config
}

#[tauri::command]
fn save_config(state: State<App>, config: config::Config) -> Result<(), String> {
    state.inner.verbose.store(config.verbose, Ordering::Relaxed);
    config::save(&config)
}

#[tauri::command]
fn about() -> About {
    About {
        name: "彼盘",
        english: "YonderDisk",
        version: env!("CARGO_PKG_VERSION"),
        summary: "把另一台电脑的磁盘显示成本机的本地磁盘。",
    }
}

#[tauri::command]
fn host_status(state: State<App>) -> HostStatus {
    status(&state.inner)
}

#[tauri::command]
fn recheck_host(state: State<App>) -> HostStatus {
    state.inner.winfsp_blocked.store(false, Ordering::Relaxed);
    status(&state.inner)
}

fn status(inner: &Inner) -> HostStatus {
    let probe = diskmap_server::probe_winfsp();
    let blocked = inner.winfsp_blocked.load(Ordering::Relaxed);
    HostStatus {
        winfsp_installed: probe.installed && !blocked,
        winfsp_version: if probe.installed && !blocked {
            probe.version.or_else(|| Some("已检测到".into()))
        } else {
            None
        },
        elevated: diskmap_server::is_elevated(),
    }
}

#[tauri::command]
fn list_volumes() -> Vec<run::VolumeInfo> {
    run::volumes()
}

#[tauri::command]
fn addresses(state: State<App>, port: u16) -> run::AddressBook {
    run::addresses(Arc::clone(&state.inner), port)
}

#[tauri::command]
fn generate_token() -> Result<String, String> {
    host::generate_token()
}

#[tauri::command]
fn copy_text(text: String) -> Result<(), String> {
    host::copy_text(&text)
}

#[tauri::command]
fn open_url(url: String) -> Result<(), String> {
    host::open_url(&url)
}

#[tauri::command]
fn elevate(app: AppHandle) -> Result<(), String> {
    host::elevate_self()?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn log_history(state: State<App>) -> Vec<run::LogEntry> {
    state.inner.log_history()
}

#[tauri::command]
fn clear_logs(state: State<App>) {
    state.inner.clear_logs();
}

#[tauri::command]
fn session(state: State<App>) -> Session {
    Session {
        display: state
            .inner
            .display
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone(),
        provide: state
            .inner
            .provide
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone(),
    }
}

#[tauri::command]
async fn start_listen(state: State<'_, App>, request: run::ListenRequest) -> Result<(), String> {
    run::start_listen(Arc::clone(&state.inner), request).await
}

#[tauri::command]
async fn stop_listen(state: State<'_, App>) -> Result<(), String> {
    run::stop_listen(&state.inner).await;
    Ok(())
}

#[tauri::command]
async fn connect_peer(state: State<'_, App>, request: run::ConnectRequest) -> Result<(), String> {
    run::connect_peer(Arc::clone(&state.inner), request).await
}

#[tauri::command]
async fn disconnect_peer(state: State<'_, App>) -> Result<(), String> {
    run::stop_provide(&state.inner).await;
    Ok(())
}

fn install_ctrl_handler() {
    use windows::Win32::System::Console::SetConsoleCtrlHandler;
    unsafe {
        let _ = SetConsoleCtrlHandler(Some(on_ctrl), true);
    }
}

unsafe extern "system" fn on_ctrl(ctrl: u32) -> windows::core::BOOL {
    if let Some(inner) = PROCESS.get() {
        run::signal_jobs(inner);
        if matches!(ctrl, 0 | 1 | 2 | 5 | 6) {
            diskmap_server::unmount_now();
        }
    }
    windows::core::BOOL(1)
}

struct UiLayer {
    inner: Arc<Inner>,
}

impl<S> Layer<S> for UiLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        if *event.metadata().level() != tracing::Level::DEBUG {
            return;
        }
        if !self.inner.verbose.load(Ordering::Relaxed) {
            return;
        }
        let target = event.metadata().target();
        if !target.starts_with("diskmap") {
            return;
        }
        let mut message = String::new();
        event.record(&mut Visit(&mut message));
        if message.is_empty() || message.to_ascii_lowercase().contains("token") {
            return;
        }
        let source = if target.contains("client") {
            "共享"
        } else {
            "监听"
        };
        self.inner.push_log(source, message, false);
    }
}

struct Visit<'a>(&'a mut String);

impl tracing::field::Visit for Visit<'_> {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.0.push_str(value);
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" || self.0.len() > 240 {
            return;
        }
        if !self.0.is_empty() {
            self.0.push(' ');
        }
        let _ = std::fmt::Write::write_fmt(self.0, format_args!("{value:?}"));
    }
}
