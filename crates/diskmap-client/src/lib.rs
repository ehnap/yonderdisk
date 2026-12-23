//! 彼盘提供磁盘。
//!
//! 这一侧运行在磁盘所在的电脑上。它连到正在监听的显示磁盘，提供卷信息和文件字节。
//! 线路上的路径先由 `diskmap-protocol` 检查，再进入 Win32 调用。

mod net;
mod quic;
mod store;
mod volumes;

pub use net::{connect_and_serve, connect_and_serve_notifying, Transport};
pub use quic::parse_cert_hash;
pub use store::{Limits, Store, Volume};
pub use volumes::{enumerate_volumes, format_bytes, local_ipv4};
