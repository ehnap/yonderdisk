//! 彼盘显示磁盘。`diskmap-server` 和彼盘窗口都调用 [`serve`]。
//! 盘符由 [`mount`] 分配。

mod cert;
mod fs;
mod mount;
mod quic;
mod rpc;
mod session;

pub use mount::{install_console_handler, install_shutdown, is_elevated, unmount_now};
pub use session::{
    probe_winfsp, serve, validate_token, ListenMode, MountMode, MountedVolume, ServerEvent,
    ServerOptions, StopReason, WinfspProbe,
};
