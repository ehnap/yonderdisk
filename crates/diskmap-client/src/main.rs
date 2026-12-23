//! `diskmap-client`：彼盘的提供磁盘。在磁盘所在的那台电脑上运行。

use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Parser, ValueEnum};
use diskmap_client::{connect_and_serve, format_bytes, parse_cert_hash, Limits, Store, Transport};
use diskmap_protocol::{DEFAULT_CHUNK, DEFAULT_MAX_FILE, DEFAULT_MAX_SESSION};
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "diskmap-client",
    about = "彼盘提供磁盘：把本机磁盘提供给局域网里的显示磁盘"
)]
struct Args {
    /// `diskmap-server` address, including the port (`192.168.1.20:18765`).
    #[arg(long)]
    host: SocketAddr,
    /// Shared secret. Required; there is no default.
    #[arg(long)]
    token: String,
    /// Reject create, write, delete, and rename.
    #[arg(long)]
    read_only: bool,
    /// Log each RPC at debug level. `RUST_LOG` overrides this.
    #[arg(long)]
    verbose: bool,
    /// Maximum read/write payload. 64KiB..=4MiB, default 1MiB.
    #[arg(long, default_value_t = DEFAULT_CHUNK)]
    chunk_size: u32,
    /// Per-file size cap. Default 8GiB.
    #[arg(long, default_value_t = DEFAULT_MAX_FILE)]
    max_file_bytes: u64,
    /// Per-connection read+write byte cap. Default 64GiB.
    #[arg(long, default_value_t = DEFAULT_MAX_SESSION)]
    max_session_bytes: u64,
    /// `tcp` (default) or `quic`. QUIC uses UDP on the server's listen port.
    #[arg(long, value_enum, default_value = "tcp")]
    transport: TransportKind,
    /// SHA-256 of the server QUIC certificate, 64 hex characters. Omit to accept the ephemeral certificate and rely on `--token`.
    #[arg(long)]
    cert_hash: Option<String>,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, ValueEnum)]
enum TransportKind {
    #[default]
    Tcp,
    Quic,
}

fn main() -> ExitCode {
    let args = Args::parse();
    init_tracing(args.verbose);
    match real_main(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(1)
        }
    }
}

fn real_main(args: Args) -> Result<(), String> {
    validate_token(&args.token)?;
    let limits = Limits::new(
        args.read_only,
        args.chunk_size,
        args.max_file_bytes,
        args.max_session_bytes,
    )?;
    let transport = match args.transport {
        TransportKind::Tcp => {
            if args.cert_hash.is_some() {
                return Err("--cert-hash is only used with --transport quic".into());
            }
            Transport::Tcp
        }
        TransportKind::Quic => Transport::Quic {
            cert_hash: args.cert_hash.as_deref().map(parse_cert_hash).transpose()?,
        },
    };
    let store = Arc::new(Store::system(limits));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|err| format!("failed to start the runtime: {err}"))?;
    runtime.block_on(async move {
        print_banner(&store, args.host, transport);
        let store_refresh = Arc::clone(&store);
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_secs(5)).await;
                store_refresh.refresh();
            }
        });
        let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
        tokio::spawn(async move {
            let _ = tokio::signal::ctrl_c().await;
            tracing::info!("Ctrl+C, shutting down");
            let _ = shutdown_tx.send(true);
        });
        connect_and_serve(args.host, transport, args.token, store, shutdown_rx).await
    })
}

fn print_banner(store: &Store, host: SocketAddr, transport: Transport) {
    println!(
        "diskmap-client connecting to {host} over {}",
        transport.name()
    );
    let volumes = store.volumes();
    if volumes.is_empty() {
        println!("No fixed or removable volumes were enumerated.");
    } else {
        println!("Enumerated volumes (fixed disks and removable drives; empty optical drives are skipped):");
        for volume in volumes {
            let label = if volume.label.is_empty() {
                "(no label)"
            } else {
                &volume.label
            };
            println!(
                "  {}:  id={}  {}  {}  {}  {} free / {}",
                volume.letter,
                volume.id,
                volume.fs_type,
                volume.kind.as_str(),
                label,
                format_bytes(volume.free_bytes),
                format_bytes(volume.total_bytes)
            );
        }
    }
    println!(
        "read-only: {}    (token is set and is not printed)",
        store.limits().read_only
    );
    println!("Hot-plug is logged every 5s. Restart diskmap-server to pick up a new drive.");
    println!("Ctrl+C closes the connection and discards uncommitted uploads.");
}

fn validate_token(token: &str) -> Result<(), String> {
    if token.is_empty() || token.len() > 256 || token.chars().any(|c| c == '\0') {
        return Err(
            "--token is required (1..=256 bytes, no NUL) and has no default. Refusing to start so disks are not exposed by accident."
                .into(),
        );
    }
    Ok(())
}

fn init_tracing(verbose: bool) {
    let filter = if std::env::var_os("RUST_LOG").is_some() {
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"))
    } else if verbose {
        EnvFilter::new("diskmap_client=debug,info")
    } else {
        EnvFilter::new("diskmap_client=info,info")
    };
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}
