//! 彼盘协议，版本 1。
//!
//! One connection carries every call. That connection is either TCP or a
//! single QUIC bidirectional stream. Each frame is a little-endian
//! `u32` payload length followed by the payload. The payload is:
//!
//! ```text
//! u32 request_id
//! u16 opcode
//! u16 status          (0 on requests)
//! body                (empty when status != Ok)
//! ```
//!
//! Strings are `u32` byte length + UTF-8. File operations carry a `volume_id`
//! and a relative path. The relative path uses `/` and never contains a drive
//! letter, a UNC prefix, or an absolute path. `list_volumes` additionally
//! returns a one-character drive letter used only as the folder name on the
//! mount (for example `X:\C`). That letter is not a path and is never joined
//! into a remote path.
//!
//! 显示磁盘（`diskmap-server`）监听。提供磁盘（`diskmap-client`）连上来，
//! 在 `hello` 里带上共享密钥和传输上限。显示磁盘先核对密钥再挂载。
//! 之后的文件调用仍由显示磁盘发出。
//!
//! There is no default token. Callers compare tokens with [`token_eq`].

#![forbid(unsafe_code)]

mod codec;
mod path;
mod time;

pub use codec::{
    decode_request_frame, decode_response_frame, encode_request_frame, encode_response_frame,
    token_eq, DecodedResponse, DirEntry, FileMeta, HelloAck, ProtoError, Request, ResponseBody,
    StatusCode, VolumeDesc, VolumeKind, WriteMode, OPCODE_ABORT, OPCODE_BEGIN_WRITE, OPCODE_COMMIT,
    OPCODE_CREATE, OPCODE_DELETE, OPCODE_FLUSH, OPCODE_HELLO, OPCODE_LIST, OPCODE_LIST_VOLUMES,
    OPCODE_PING, OPCODE_READ, OPCODE_RENAME, OPCODE_SET_SIZE, OPCODE_STAT, OPCODE_WRITE,
};
pub use path::{is_within, path_key, resolve, validate_rel_path, PathError, PathReject, Resolved};
pub use time::{system_time_to_filetime, FILETIME_UNIX_EPOCH};

/// Protocol version exchanged in `hello`.
pub const PROTOCOL_VERSION: u16 = 1;

/// 彼盘默认的 TCP 和 QUIC/UDP 端口。
pub const DEFAULT_PORT: u16 = 18765;

pub const MIN_CHUNK: u32 = 64 * 1024;
pub const MAX_CHUNK: u32 = 4 * 1024 * 1024;
pub const DEFAULT_CHUNK: u32 = 1024 * 1024;

/// Default cap for a single file (8 GiB).
pub const DEFAULT_MAX_FILE: u64 = 8 << 30;

/// Default cap for bytes transferred on one session (64 GiB).
pub const DEFAULT_MAX_SESSION: u64 = 64 << 30;

/// Largest payload accepted on the wire (directory listings and chunks).
pub const MAX_PAYLOAD: usize = 16 * 1024 * 1024;

/// `hello` flag: the client accepts create, write, delete, and rename.
pub const CAP_WRITE: u32 = 1;
