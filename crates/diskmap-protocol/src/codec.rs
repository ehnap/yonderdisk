//! Binary codec for protocol version 1.
//!
//! See the crate docs for the frame layout. Tokens are never written by
//! [`std::fmt::Debug`] on [`Request`].

use std::fmt;

use thiserror::Error;

use crate::{CAP_WRITE, MAX_CHUNK, MAX_PAYLOAD, PROTOCOL_VERSION};

pub const OPCODE_HELLO: u16 = 1;
pub const OPCODE_LIST_VOLUMES: u16 = 2;
pub const OPCODE_LIST: u16 = 3;
pub const OPCODE_STAT: u16 = 4;
pub const OPCODE_READ: u16 = 5;
pub const OPCODE_WRITE: u16 = 6;
pub const OPCODE_CREATE: u16 = 7;
pub const OPCODE_DELETE: u16 = 8;
pub const OPCODE_RENAME: u16 = 9;
pub const OPCODE_SET_SIZE: u16 = 10;
pub const OPCODE_COMMIT: u16 = 11;
pub const OPCODE_ABORT: u16 = 12;
pub const OPCODE_BEGIN_WRITE: u16 = 13;
pub const OPCODE_PING: u16 = 14;
pub const OPCODE_FLUSH: u16 = 15;

const MAX_TOKEN: usize = 256;
const MAX_ID: usize = 64;
const MAX_PATH: usize = 4096;
const MAX_NAME: usize = 255;
const MAX_LABEL: usize = 128;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProtoError {
    #[error("frame exceeds {MAX_PAYLOAD} bytes")]
    FrameTooLarge,
    #[error("truncated frame")]
    Truncated,
    #[error("string or blob exceeds its limit or is not UTF-8")]
    BadString,
    #[error("unknown opcode")]
    BadOp,
    #[error("unknown status")]
    BadStatus,
    #[error("malformed body")]
    BadBody,
    #[error("trailing bytes after the body")]
    Trailing,
}

/// Status carried in a response. `Ok` is the only code with a body.
#[repr(u16)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusCode {
    Ok = 0,
    NotFound = 1,
    ParentNotFound = 2,
    AccessDenied = 3,
    AlreadyExists = 4,
    NotADirectory = 5,
    IsADirectory = 6,
    NotEmpty = 7,
    InvalidPath = 8,
    Reparse = 9,
    ReadOnly = 10,
    TooLarge = 11,
    Quota = 12,
    Io = 13,
    BadToken = 14,
    BadVersion = 15,
    Unsupported = 16,
    Busy = 17,
}

impl StatusCode {
    pub fn from_u16(value: u16) -> Result<Self, ProtoError> {
        Ok(match value {
            0 => Self::Ok,
            1 => Self::NotFound,
            2 => Self::ParentNotFound,
            3 => Self::AccessDenied,
            4 => Self::AlreadyExists,
            5 => Self::NotADirectory,
            6 => Self::IsADirectory,
            7 => Self::NotEmpty,
            8 => Self::InvalidPath,
            9 => Self::Reparse,
            10 => Self::ReadOnly,
            11 => Self::TooLarge,
            12 => Self::Quota,
            13 => Self::Io,
            14 => Self::BadToken,
            15 => Self::BadVersion,
            16 => Self::Unsupported,
            17 => Self::Busy,
            _ => return Err(ProtoError::BadStatus),
        })
    }

    pub fn as_u16(self) -> u16 {
        self as u16
    }
}

impl fmt::Display for StatusCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VolumeKind {
    Unknown = 0,
    Fixed = 1,
    Removable = 2,
    Cdrom = 3,
    Ram = 4,
}

impl VolumeKind {
    fn from_u8(value: u8) -> Result<Self, ProtoError> {
        Ok(match value {
            0 => Self::Unknown,
            1 => Self::Fixed,
            2 => Self::Removable,
            3 => Self::Cdrom,
            4 => Self::Ram,
            _ => return Err(ProtoError::BadBody),
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Fixed => "fixed",
            Self::Removable => "removable",
            Self::Cdrom => "cdrom",
            Self::Ram => "ramdisk",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteMode {
    Overwrite = 1,
    Modify = 2,
}

impl WriteMode {
    fn from_u8(value: u8) -> Result<Self, ProtoError> {
        match value {
            1 => Ok(Self::Overwrite),
            2 => Ok(Self::Modify),
            _ => Err(ProtoError::BadBody),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMeta {
    pub size: u64,
    pub is_dir: bool,
    pub read_only: bool,
    pub ctime: u64,
    pub atime: u64,
    pub mtime: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub meta: FileMeta,
}

/// Volume metadata. `letter` is a display label for the mount folder, not a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeDesc {
    pub id: String,
    pub letter: char,
    pub label: String,
    pub fs_type: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub kind: VolumeKind,
    pub read_only: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelloAck {
    pub version: u16,
    pub flags: u32,
    pub chunk_size: u32,
    pub max_file_bytes: u64,
    pub max_session_bytes: u64,
}

impl HelloAck {
    pub fn allows_write(&self) -> bool {
        self.flags & CAP_WRITE != 0
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum Request {
    Hello {
        version: u16,
        token: String,
        flags: u32,
        chunk_size: u32,
        max_file_bytes: u64,
        max_session_bytes: u64,
    },
    ListVolumes,
    List {
        volume_id: String,
        path: String,
    },
    Stat {
        volume_id: String,
        path: String,
    },
    Read {
        volume_id: String,
        path: String,
        offset: u64,
        len: u32,
    },
    Write {
        volume_id: String,
        path: String,
        offset: u64,
        data: Vec<u8>,
    },
    Create {
        volume_id: String,
        path: String,
        directory: bool,
    },
    BeginWrite {
        volume_id: String,
        path: String,
        mode: WriteMode,
    },
    Delete {
        volume_id: String,
        path: String,
    },
    Rename {
        volume_id: String,
        path: String,
        new_volume_id: String,
        new_path: String,
        replace: bool,
    },
    SetSize {
        volume_id: String,
        path: String,
        size: u64,
    },
    Commit {
        volume_id: String,
        path: String,
    },
    Abort {
        volume_id: String,
        path: String,
    },
    Flush {
        volume_id: String,
        path: String,
    },
    Ping,
}

impl Request {
    pub fn opcode(&self) -> u16 {
        match self {
            Self::Hello { .. } => OPCODE_HELLO,
            Self::ListVolumes => OPCODE_LIST_VOLUMES,
            Self::List { .. } => OPCODE_LIST,
            Self::Stat { .. } => OPCODE_STAT,
            Self::Read { .. } => OPCODE_READ,
            Self::Write { .. } => OPCODE_WRITE,
            Self::Create { .. } => OPCODE_CREATE,
            Self::Delete { .. } => OPCODE_DELETE,
            Self::Rename { .. } => OPCODE_RENAME,
            Self::SetSize { .. } => OPCODE_SET_SIZE,
            Self::Commit { .. } => OPCODE_COMMIT,
            Self::Abort { .. } => OPCODE_ABORT,
            Self::BeginWrite { .. } => OPCODE_BEGIN_WRITE,
            Self::Ping => OPCODE_PING,
            Self::Flush { .. } => OPCODE_FLUSH,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "hello",
            Self::ListVolumes => "list_volumes",
            Self::List { .. } => "list",
            Self::Stat { .. } => "stat",
            Self::Read { .. } => "read",
            Self::Write { .. } => "write",
            Self::Create { .. } => "create",
            Self::Delete { .. } => "delete",
            Self::Rename { .. } => "rename",
            Self::SetSize { .. } => "set_size",
            Self::Commit { .. } => "commit",
            Self::Abort { .. } => "abort",
            Self::BeginWrite { .. } => "begin_write",
            Self::Ping => "ping",
            Self::Flush { .. } => "flush",
        }
    }
}

impl fmt::Debug for Request {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Hello { version, .. } => write!(f, "Hello {{ version: {version}, token: <redacted> }}"),
            Self::Write {
                volume_id,
                path,
                offset,
                data,
            } => write!(
                f,
                "Write {{ volume_id: {volume_id}, path: {path}, offset: {offset}, len: {} }}",
                data.len()
            ),
            Self::ListVolumes => write!(f, "ListVolumes"),
            Self::Ping => write!(f, "Ping"),
            Self::List { volume_id, path } => {
                write!(f, "List {{ volume_id: {volume_id}, path: {path} }}")
            }
            Self::Stat { volume_id, path } => {
                write!(f, "Stat {{ volume_id: {volume_id}, path: {path} }}")
            }
            Self::Read {
                volume_id,
                path,
                offset,
                len,
            } => write!(
                f,
                "Read {{ volume_id: {volume_id}, path: {path}, offset: {offset}, len: {len} }}"
            ),
            Self::Create {
                volume_id,
                path,
                directory,
            } => write!(
                f,
                "Create {{ volume_id: {volume_id}, path: {path}, directory: {directory} }}"
            ),
            Self::BeginWrite {
                volume_id,
                path,
                mode,
            } => write!(
                f,
                "BeginWrite {{ volume_id: {volume_id}, path: {path}, mode: {mode:?} }}"
            ),
            Self::Delete { volume_id, path } => {
                write!(f, "Delete {{ volume_id: {volume_id}, path: {path} }}")
            }
            Self::Rename {
                volume_id,
                path,
                new_volume_id,
                new_path,
                replace,
            } => write!(
                f,
                "Rename {{ volume_id: {volume_id}, path: {path}, new_volume_id: {new_volume_id}, new_path: {new_path}, replace: {replace} }}"
            ),
            Self::SetSize {
                volume_id,
                path,
                size,
            } => write!(
                f,
                "SetSize {{ volume_id: {volume_id}, path: {path}, size: {size} }}"
            ),
            Self::Commit { volume_id, path } => {
                write!(f, "Commit {{ volume_id: {volume_id}, path: {path} }}")
            }
            Self::Abort { volume_id, path } => {
                write!(f, "Abort {{ volume_id: {volume_id}, path: {path} }}")
            }
            Self::Flush { volume_id, path } => {
                write!(f, "Flush {{ volume_id: {volume_id}, path: {path} }}")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResponseBody {
    Empty,
    Hello(HelloAck),
    Volumes(Vec<VolumeDesc>),
    Entries(Vec<DirEntry>),
    Meta(FileMeta),
    Data(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedResponse {
    pub id: u32,
    pub op: u16,
    pub status: StatusCode,
    pub body: ResponseBody,
}

struct W {
    buf: Vec<u8>,
}

impl W {
    fn new() -> Self {
        Self { buf: Vec::new() }
    }
    fn u8(&mut self, value: u8) {
        self.buf.push(value);
    }
    fn u16(&mut self, value: u16) {
        self.buf.extend_from_slice(&value.to_le_bytes());
    }
    fn u32(&mut self, value: u32) {
        self.buf.extend_from_slice(&value.to_le_bytes());
    }
    fn u64(&mut self, value: u64) {
        self.buf.extend_from_slice(&value.to_le_bytes());
    }
    fn str(&mut self, value: &str) {
        self.u32(value.len() as u32);
        self.buf.extend_from_slice(value.as_bytes());
    }
    fn bytes(&mut self, value: &[u8]) {
        self.u32(value.len() as u32);
        self.buf.extend_from_slice(value);
    }
    fn meta(&mut self, meta: &FileMeta) {
        self.u64(meta.size);
        self.u8(u8::from(meta.is_dir));
        self.u8(u8::from(meta.read_only));
        self.u64(meta.ctime);
        self.u64(meta.atime);
        self.u64(meta.mtime);
    }
}

struct R<'a> {
    buf: &'a [u8],
    i: usize,
}

impl<'a> R<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, i: 0 }
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], ProtoError> {
        let end = self.i.checked_add(n).ok_or(ProtoError::Truncated)?;
        if end > self.buf.len() {
            return Err(ProtoError::Truncated);
        }
        let slice = &self.buf[self.i..end];
        self.i = end;
        Ok(slice)
    }
    fn u8(&mut self) -> Result<u8, ProtoError> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, ProtoError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, ProtoError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn u64(&mut self) -> Result<u64, ProtoError> {
        let b = self.take(8)?;
        Ok(u64::from_le_bytes(b.try_into().unwrap()))
    }
    fn str(&mut self, max: usize) -> Result<String, ProtoError> {
        let len = self.u32()? as usize;
        if len > max {
            return Err(ProtoError::BadString);
        }
        let bytes = self.take(len)?;
        let text = std::str::from_utf8(bytes).map_err(|_| ProtoError::BadString)?;
        Ok(text.to_owned())
    }
    fn bytes(&mut self, max: usize) -> Result<Vec<u8>, ProtoError> {
        let len = self.u32()? as usize;
        if len > max {
            return Err(ProtoError::BadString);
        }
        Ok(self.take(len)?.to_vec())
    }
    fn meta(&mut self) -> Result<FileMeta, ProtoError> {
        Ok(FileMeta {
            size: self.u64()?,
            is_dir: parse_bool(self.u8()?)?,
            read_only: parse_bool(self.u8()?)?,
            ctime: self.u64()?,
            atime: self.u64()?,
            mtime: self.u64()?,
        })
    }
    fn finish(self) -> Result<(), ProtoError> {
        if self.i != self.buf.len() {
            Err(ProtoError::Trailing)
        } else {
            Ok(())
        }
    }
}

fn parse_bool(value: u8) -> Result<bool, ProtoError> {
    match value {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(ProtoError::BadBody),
    }
}

fn frame(payload: Vec<u8>) -> Result<Vec<u8>, ProtoError> {
    if payload.len() > MAX_PAYLOAD {
        return Err(ProtoError::FrameTooLarge);
    }
    let mut out = Vec::with_capacity(4 + payload.len());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&payload);
    Ok(out)
}

fn header(id: u32, op: u16, status: u16) -> W {
    let mut w = W::new();
    w.u32(id);
    w.u16(op);
    w.u16(status);
    w
}

/// Encode a request as a complete frame, including the length prefix.
pub fn encode_request_frame(id: u32, req: &Request) -> Result<Vec<u8>, ProtoError> {
    let mut w = header(id, req.opcode(), 0);
    match req {
        Request::Hello {
            version,
            token,
            flags,
            chunk_size,
            max_file_bytes,
            max_session_bytes,
        } => {
            if *version != PROTOCOL_VERSION || token.len() > MAX_TOKEN || token.is_empty() {
                return Err(ProtoError::BadBody);
            }
            w.u16(*version);
            w.str(token);
            w.u32(*flags);
            w.u32(*chunk_size);
            w.u64(*max_file_bytes);
            w.u64(*max_session_bytes);
        }
        Request::ListVolumes | Request::Ping => {}
        Request::List { volume_id, path } | Request::Stat { volume_id, path } => {
            w.str(volume_id);
            w.str(path);
        }
        Request::Read {
            volume_id,
            path,
            offset,
            len,
        } => {
            w.str(volume_id);
            w.str(path);
            w.u64(*offset);
            w.u32(*len);
        }
        Request::Write {
            volume_id,
            path,
            offset,
            data,
        } => {
            if data.len() > MAX_CHUNK as usize {
                return Err(ProtoError::FrameTooLarge);
            }
            w.str(volume_id);
            w.str(path);
            w.u64(*offset);
            w.bytes(data);
        }
        Request::Create {
            volume_id,
            path,
            directory,
        } => {
            w.str(volume_id);
            w.str(path);
            w.u8(u8::from(*directory));
        }
        Request::BeginWrite {
            volume_id,
            path,
            mode,
        } => {
            w.str(volume_id);
            w.str(path);
            w.u8(*mode as u8);
        }
        Request::Delete { volume_id, path }
        | Request::Commit { volume_id, path }
        | Request::Abort { volume_id, path }
        | Request::Flush { volume_id, path } => {
            w.str(volume_id);
            w.str(path);
        }
        Request::Rename {
            volume_id,
            path,
            new_volume_id,
            new_path,
            replace,
        } => {
            w.str(volume_id);
            w.str(path);
            w.str(new_volume_id);
            w.str(new_path);
            w.u8(u8::from(*replace));
        }
        Request::SetSize {
            volume_id,
            path,
            size,
        } => {
            w.str(volume_id);
            w.str(path);
            w.u64(*size);
        }
    }
    frame(w.buf)
}

/// Encode a response. Non-ok statuses have an empty body.
pub fn encode_response_frame(
    id: u32,
    op: u16,
    status: StatusCode,
    body: &ResponseBody,
) -> Result<Vec<u8>, ProtoError> {
    let mut w = header(id, op, status.as_u16());
    if status == StatusCode::Ok {
        match body {
            ResponseBody::Empty => {}
            ResponseBody::Hello(ack) => {
                w.u16(ack.version);
                w.u32(ack.flags);
                w.u32(ack.chunk_size);
                w.u64(ack.max_file_bytes);
                w.u64(ack.max_session_bytes);
            }
            ResponseBody::Volumes(volumes) => {
                w.u32(volumes.len() as u32);
                for volume in volumes {
                    w.str(&volume.id);
                    let mut letter = [0u16; 1];
                    volume.letter.encode_utf16(&mut letter);
                    w.u16(letter[0]);
                    w.str(&volume.label);
                    w.str(&volume.fs_type);
                    w.u64(volume.total_bytes);
                    w.u64(volume.free_bytes);
                    w.u8(volume.kind as u8);
                    w.u8(u8::from(volume.read_only));
                }
            }
            ResponseBody::Entries(entries) => {
                w.u32(entries.len() as u32);
                for entry in entries {
                    w.str(&entry.name);
                    w.meta(&entry.meta);
                }
            }
            ResponseBody::Meta(meta) => w.meta(meta),
            ResponseBody::Data(data) => {
                if data.len() > MAX_CHUNK as usize {
                    return Err(ProtoError::FrameTooLarge);
                }
                w.bytes(data);
            }
        }
    }
    frame(w.buf)
}

fn split_frame(frame: &[u8]) -> Result<(u32, u16, u16, &[u8]), ProtoError> {
    if frame.len() < 4 {
        return Err(ProtoError::Truncated);
    }
    let len = u32::from_le_bytes(frame[0..4].try_into().unwrap()) as usize;
    if len > MAX_PAYLOAD {
        return Err(ProtoError::FrameTooLarge);
    }
    if frame.len() != 4 + len {
        return Err(ProtoError::Truncated);
    }
    let payload = &frame[4..];
    if payload.len() < 8 {
        return Err(ProtoError::Truncated);
    }
    let id = u32::from_le_bytes(payload[0..4].try_into().unwrap());
    let op = u16::from_le_bytes(payload[4..6].try_into().unwrap());
    let status = u16::from_le_bytes(payload[6..8].try_into().unwrap());
    Ok((id, op, status, &payload[8..]))
}

pub fn decode_request_frame(frame: &[u8]) -> Result<(u32, Request), ProtoError> {
    let (id, op, status, body) = split_frame(frame)?;
    if status != 0 {
        return Err(ProtoError::BadBody);
    }
    let mut r = R::new(body);
    let req = match op {
        OPCODE_HELLO => {
            let version = r.u16()?;
            let token = r.str(MAX_TOKEN)?;
            if version != PROTOCOL_VERSION || token.is_empty() {
                return Err(ProtoError::BadBody);
            }
            Request::Hello {
                version,
                token,
                flags: r.u32()?,
                chunk_size: r.u32()?,
                max_file_bytes: r.u64()?,
                max_session_bytes: r.u64()?,
            }
        }
        OPCODE_LIST_VOLUMES => Request::ListVolumes,
        OPCODE_PING => Request::Ping,
        OPCODE_LIST => Request::List {
            volume_id: r.str(MAX_ID)?,
            path: r.str(MAX_PATH)?,
        },
        OPCODE_STAT => Request::Stat {
            volume_id: r.str(MAX_ID)?,
            path: r.str(MAX_PATH)?,
        },
        OPCODE_READ => Request::Read {
            volume_id: r.str(MAX_ID)?,
            path: r.str(MAX_PATH)?,
            offset: r.u64()?,
            len: r.u32()?,
        },
        OPCODE_WRITE => Request::Write {
            volume_id: r.str(MAX_ID)?,
            path: r.str(MAX_PATH)?,
            offset: r.u64()?,
            data: r.bytes(MAX_CHUNK as usize)?,
        },
        OPCODE_CREATE => Request::Create {
            volume_id: r.str(MAX_ID)?,
            path: r.str(MAX_PATH)?,
            directory: parse_bool(r.u8()?)?,
        },
        OPCODE_BEGIN_WRITE => Request::BeginWrite {
            volume_id: r.str(MAX_ID)?,
            path: r.str(MAX_PATH)?,
            mode: WriteMode::from_u8(r.u8()?)?,
        },
        OPCODE_DELETE => Request::Delete {
            volume_id: r.str(MAX_ID)?,
            path: r.str(MAX_PATH)?,
        },
        OPCODE_RENAME => Request::Rename {
            volume_id: r.str(MAX_ID)?,
            path: r.str(MAX_PATH)?,
            new_volume_id: r.str(MAX_ID)?,
            new_path: r.str(MAX_PATH)?,
            replace: parse_bool(r.u8()?)?,
        },
        OPCODE_SET_SIZE => Request::SetSize {
            volume_id: r.str(MAX_ID)?,
            path: r.str(MAX_PATH)?,
            size: r.u64()?,
        },
        OPCODE_COMMIT => Request::Commit {
            volume_id: r.str(MAX_ID)?,
            path: r.str(MAX_PATH)?,
        },
        OPCODE_ABORT => Request::Abort {
            volume_id: r.str(MAX_ID)?,
            path: r.str(MAX_PATH)?,
        },
        OPCODE_FLUSH => Request::Flush {
            volume_id: r.str(MAX_ID)?,
            path: r.str(MAX_PATH)?,
        },
        _ => return Err(ProtoError::BadOp),
    };
    r.finish()?;
    Ok((id, req))
}

pub fn decode_response_frame(frame: &[u8]) -> Result<DecodedResponse, ProtoError> {
    let (id, op, status_raw, body) = split_frame(frame)?;
    let status = StatusCode::from_u16(status_raw)?;
    if status != StatusCode::Ok {
        if !body.is_empty() {
            return Err(ProtoError::Trailing);
        }
        return Ok(DecodedResponse {
            id,
            op,
            status,
            body: ResponseBody::Empty,
        });
    }
    let mut r = R::new(body);
    let decoded = match op {
        OPCODE_HELLO => ResponseBody::Hello(HelloAck {
            version: r.u16()?,
            flags: r.u32()?,
            chunk_size: r.u32()?,
            max_file_bytes: r.u64()?,
            max_session_bytes: r.u64()?,
        }),
        OPCODE_LIST_VOLUMES => {
            let count = r.u32()? as usize;
            if count > 64 {
                return Err(ProtoError::BadBody);
            }
            let mut volumes = Vec::with_capacity(count);
            for _ in 0..count {
                let id = r.str(MAX_ID)?;
                let letter = char::from_u32(r.u16()? as u32).ok_or(ProtoError::BadBody)?;
                volumes.push(VolumeDesc {
                    id,
                    letter,
                    label: r.str(MAX_LABEL)?,
                    fs_type: r.str(MAX_LABEL)?,
                    total_bytes: r.u64()?,
                    free_bytes: r.u64()?,
                    kind: VolumeKind::from_u8(r.u8()?)?,
                    read_only: parse_bool(r.u8()?)?,
                });
            }
            ResponseBody::Volumes(volumes)
        }
        OPCODE_LIST => {
            let count = r.u32()? as usize;
            if count > 200_000 {
                return Err(ProtoError::BadBody);
            }
            let mut entries = Vec::with_capacity(count);
            for _ in 0..count {
                entries.push(DirEntry {
                    name: r.str(MAX_NAME)?,
                    meta: r.meta()?,
                });
            }
            ResponseBody::Entries(entries)
        }
        OPCODE_STAT | OPCODE_WRITE | OPCODE_CREATE | OPCODE_SET_SIZE | OPCODE_COMMIT
        | OPCODE_BEGIN_WRITE => ResponseBody::Meta(r.meta()?),
        OPCODE_READ => ResponseBody::Data(r.bytes(MAX_CHUNK as usize)?),
        OPCODE_DELETE | OPCODE_RENAME | OPCODE_ABORT | OPCODE_PING | OPCODE_FLUSH => {
            ResponseBody::Empty
        }
        _ => return Err(ProtoError::BadOp),
    };
    r.finish()?;
    Ok(DecodedResponse {
        id,
        op,
        status,
        body: decoded,
    })
}

/// Compare shared secrets without stopping at the first differing byte.
pub fn token_eq(left: &str, right: &str) -> bool {
    let a = left.as_bytes();
    let b = right.as_bytes();
    let mut diff = a.len() ^ b.len();
    let n = a.len().max(b.len());
    for i in 0..n {
        let x = if i < a.len() { a[i] } else { 0 };
        let y = if i < b.len() { b[i] } else { 0 };
        diff |= (x ^ y) as usize;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(req: Request, body: ResponseBody) {
        let frame = encode_request_frame(7, &req).unwrap();
        let (id, decoded) = decode_request_frame(&frame).unwrap();
        assert_eq!(id, 7);
        assert_eq!(decoded, req);

        let op = req.opcode();
        let response = encode_response_frame(7, op, StatusCode::Ok, &body).unwrap();
        let decoded = decode_response_frame(&response).unwrap();
        assert_eq!(decoded.id, 7);
        assert_eq!(decoded.op, op);
        assert_eq!(decoded.status, StatusCode::Ok);
        assert_eq!(decoded.body, body);
    }

    fn sample_meta() -> FileMeta {
        FileMeta {
            size: 12,
            is_dir: false,
            read_only: false,
            ctime: 1,
            atime: 2,
            mtime: 3,
        }
    }

    #[test]
    fn request_response_roundtrip() {
        roundtrip(
            Request::Hello {
                version: PROTOCOL_VERSION,
                token: "s3cret".into(),
                flags: CAP_WRITE,
                chunk_size: 1024 * 1024,
                max_file_bytes: 8 << 30,
                max_session_bytes: 64 << 30,
            },
            ResponseBody::Hello(HelloAck {
                version: PROTOCOL_VERSION,
                flags: CAP_WRITE,
                chunk_size: 1024 * 1024,
                max_file_bytes: 8 << 30,
                max_session_bytes: 64 << 30,
            }),
        );
        roundtrip(
            Request::ListVolumes,
            ResponseBody::Volumes(vec![VolumeDesc {
                id: "s00ab".into(),
                letter: 'C',
                label: "OS".into(),
                fs_type: "NTFS".into(),
                total_bytes: 100,
                free_bytes: 40,
                kind: VolumeKind::Fixed,
                read_only: false,
            }]),
        );
        roundtrip(
            Request::List {
                volume_id: "s00ab".into(),
                path: "Windows".into(),
            },
            ResponseBody::Entries(vec![DirEntry {
                name: "notepad.exe".into(),
                meta: sample_meta(),
            }]),
        );
        roundtrip(
            Request::Stat {
                volume_id: "s00ab".into(),
                path: "".into(),
            },
            ResponseBody::Meta(sample_meta()),
        );
        roundtrip(
            Request::Read {
                volume_id: "s00ab".into(),
                path: "a.bin".into(),
                offset: 4,
                len: 2,
            },
            ResponseBody::Data(vec![0xff, 0x00, 0xfe]),
        );
        roundtrip(
            Request::Write {
                volume_id: "s00ab".into(),
                path: "a.bin".into(),
                offset: 0,
                data: b"not-utf8-\xff".to_vec(),
            },
            ResponseBody::Meta(sample_meta()),
        );
        roundtrip(
            Request::Create {
                volume_id: "s00ab".into(),
                path: "dir".into(),
                directory: true,
            },
            ResponseBody::Meta(FileMeta {
                is_dir: true,
                size: 0,
                ..sample_meta()
            }),
        );
        roundtrip(
            Request::BeginWrite {
                volume_id: "s00ab".into(),
                path: "a.bin".into(),
                mode: WriteMode::Modify,
            },
            ResponseBody::Meta(sample_meta()),
        );
        roundtrip(
            Request::Delete {
                volume_id: "s00ab".into(),
                path: "a.bin".into(),
            },
            ResponseBody::Empty,
        );
        roundtrip(
            Request::Rename {
                volume_id: "s00ab".into(),
                path: "a".into(),
                new_volume_id: "s00ab".into(),
                new_path: "b".into(),
                replace: true,
            },
            ResponseBody::Empty,
        );
        roundtrip(
            Request::SetSize {
                volume_id: "s00ab".into(),
                path: "a.bin".into(),
                size: 99,
            },
            ResponseBody::Meta(sample_meta()),
        );
        roundtrip(
            Request::Commit {
                volume_id: "s00ab".into(),
                path: "a.bin".into(),
            },
            ResponseBody::Meta(sample_meta()),
        );
        roundtrip(
            Request::Abort {
                volume_id: "s00ab".into(),
                path: "a.bin".into(),
            },
            ResponseBody::Empty,
        );
        roundtrip(
            Request::Flush {
                volume_id: "s00ab".into(),
                path: "a.bin".into(),
            },
            ResponseBody::Empty,
        );
        roundtrip(Request::Ping, ResponseBody::Empty);
    }

    #[test]
    fn error_status_has_no_body() {
        let frame =
            encode_response_frame(3, OPCODE_HELLO, StatusCode::BadToken, &ResponseBody::Empty)
                .unwrap();
        let decoded = decode_response_frame(&frame).unwrap();
        assert_eq!(decoded.status, StatusCode::BadToken);
        assert_eq!(decoded.body, ResponseBody::Empty);
    }

    #[test]
    fn truncated_and_oversize_strings_fail() {
        let mut frame = encode_request_frame(
            1,
            &Request::Stat {
                volume_id: "v".into(),
                path: "a".into(),
            },
        )
        .unwrap();
        frame.pop();
        assert_eq!(decode_request_frame(&frame), Err(ProtoError::Truncated));

        let mut huge = Vec::new();
        huge.extend_from_slice(&20u32.to_le_bytes());
        huge.extend_from_slice(&1u32.to_le_bytes());
        huge.extend_from_slice(&OPCODE_STAT.to_le_bytes());
        huge.extend_from_slice(&0u16.to_le_bytes());
        huge.extend_from_slice(&1000u32.to_le_bytes());
        huge.extend_from_slice(&[b'a'; 16]);
        assert!(matches!(
            decode_request_frame(&huge),
            Err(ProtoError::BadString | ProtoError::Truncated)
        ));
    }

    #[test]
    fn debug_redacts_token() {
        let text = format!(
            "{:?}",
            Request::Hello {
                version: 1,
                token: "super-secret".into(),
                flags: 0,
                chunk_size: 1024 * 1024,
                max_file_bytes: 8,
                max_session_bytes: 8,
            }
        );
        assert!(!text.contains("super-secret"));
        assert!(text.contains("redacted"));
    }

    #[test]
    fn token_compare_checks_full_length() {
        assert!(token_eq("abc", "abc"));
        assert!(!token_eq("abc", "abd"));
        assert!(!token_eq("abc", "abcd"));
        assert!(!token_eq("", "a"));
        assert!(token_eq("", ""));
    }
}
