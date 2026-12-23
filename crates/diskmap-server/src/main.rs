//! `diskmap-server`：彼盘的显示磁盘。在要把对方磁盘挂出来的那台电脑上运行。

use std::net::SocketAddr;
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, ValueEnum};
use diskmap_protocol::DEFAULT_PORT;
use diskmap_server::{
    install_console_handler, install_shutdown, serve, validate_token, ListenMode, MountMode,
    ServerOptions,
};
use tokio::sync::{mpsc, watch};
use tracing_subscriber::EnvFilter;

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, ValueEnum)]
enum Listen {
    Tcp,
    Quic,
    #[default]
    Both,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, ValueEnum)]
enum Mount {
    /// One free drive letter. Each remote volume is a folder (`X:\C`, `X:\D`).
    Tree,
    /// One drive letter per remote volume, allocated from Z: downward.
    #[value(alias = "per_volume")]
    PerVolume,
}

#[derive(Parser, Debug)]
#[command(
    name = "diskmap-server",
    about = "彼盘显示磁盘：把提供磁盘那一侧的盘挂成本机 WinFsp 本地磁盘"
)]
struct Args {
    /// Listen address. Default port is 18765.
    #[arg(long, default_value_t = SocketAddr::from(([0, 0, 0, 0], DEFAULT_PORT)))]
    bind: SocketAddr,
    /// `both` (default), `tcp`, or `quic`. `both` uses this port for TCP and UDP.
    #[arg(long, value_enum, default_value = "both")]
    listen: Listen,
    /// Shared secret. Required; there is no default. Must match the client.
    #[arg(long)]
    token: String,
    /// Drive letter to use. Tree mode uses this letter. Per-volume mode treats it as the highest letter to allocate.
    #[arg(long, value_parser = parse_letter)]
    letter: Option<char>,
    /// `tree` (default) or `per-volume`.
    #[arg(long, value_enum, default_value = "tree")]
    mode: Mount,
    /// Mount read-only even if the client allows writes.
    #[arg(long)]
    read_only: bool,
    /// Log each filesystem call at debug level. `RUST_LOG` overrides this.
    #[arg(long)]
    verbose: bool,
    /// Seconds to wait for one RPC before failing the filesystem operation.
    #[arg(long, default_value_t = 120)]
    rpc_timeout_secs: u64,
}

fn main() -> ExitCode {
    let args = Args::parse();
    init_tracing(args.verbose);
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(1)
        }
    }
}

fn run(args: Args) -> Result<(), String> {
    validate_token(&args.token)?;
    if args.rpc_timeout_secs == 0 {
        return Err("--rpc-timeout-secs must be at least 1".into());
    }
    let options = ServerOptions {
        bind: args.bind,
        listen: match args.listen {
            Listen::Tcp => ListenMode::Tcp,
            Listen::Quic => ListenMode::Quic,
            Listen::Both => ListenMode::Both,
        },
        token: args.token,
        letter: args.letter,
        mode: match args.mode {
            Mount::Tree => MountMode::Tree,
            Mount::PerVolume => MountMode::PerVolume,
        },
        read_only: args.read_only,
        rpc_timeout: Duration::from_secs(args.rpc_timeout_secs),
        echo: true,
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start the runtime: {err}"))?;
    runtime.block_on(async move {
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        install_shutdown(shutdown_tx);
        install_console_handler();
        let (events, _ignored) = mpsc::unbounded_channel();
        serve(options, shutdown_rx, events).await
    })
}

fn parse_letter(text: &str) -> Result<char, String> {
    let mut chars = text.chars();
    match (chars.next(), chars.next()) {
        (Some(letter), None) if letter.is_ascii_alphabetic() => Ok(letter.to_ascii_uppercase()),
        _ => Err("drive letter must be a single character A-Z".into()),
    }
}

fn init_tracing(verbose: bool) {
    let filter = if std::env::var_os("RUST_LOG").is_some() {
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"))
    } else if verbose {
        EnvFilter::new("diskmap_server=debug,info")
    } else {
        EnvFilter::new("diskmap_server=info,info")
    };
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}
