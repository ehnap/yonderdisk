//! WinFsp filesystem. Callbacks run on WinFsp threads and block on
//! [`RpcClient::call_blocking`], which hops to Tokio instead of driving the
//! runtime on the callback thread.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::SystemTime;

use diskmap_protocol::{
    system_time_to_filetime, validate_rel_path, FileMeta, Request, ResponseBody, StatusCode,
    WriteMode,
};
use winfsp::constants::FspCleanupFlags;
use winfsp::filesystem::{
    DirBuffer, DirInfo, DirMarker, FileInfo, FileSecurity, FileSystemContext, OpenFileInfo,
    VolumeInfo, WideNameInfo,
};
use winfsp::{FspError, U16CStr};

use crate::rpc::{RpcClient, RpcError};

const FILE_DIRECTORY_FILE: u32 = 0x1;
const FILE_NON_DIRECTORY_FILE: u32 = 0x40;
const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;

const STATUS_OBJECT_NAME_NOT_FOUND: i32 = 0xC000_0034u32 as i32;
const STATUS_OBJECT_PATH_NOT_FOUND: i32 = 0xC000_003Au32 as i32;
const STATUS_OBJECT_NAME_INVALID: i32 = 0xC000_0033u32 as i32;
const STATUS_OBJECT_NAME_COLLISION: i32 = 0xC000_0035u32 as i32;
const STATUS_ACCESS_DENIED: i32 = 0xC000_0022u32 as i32;
const STATUS_END_OF_FILE: i32 = 0xC000_0011u32 as i32;
const STATUS_FILE_IS_A_DIRECTORY: i32 = 0xC000_00BAu32 as i32;
const STATUS_NOT_A_DIRECTORY: i32 = 0xC000_0103u32 as i32;
const STATUS_DIRECTORY_NOT_EMPTY: i32 = 0xC000_0101u32 as i32;
const STATUS_MEDIA_WRITE_PROTECTED: i32 = 0xC000_00A2u32 as i32;
const STATUS_NOT_SUPPORTED: i32 = 0xC000_00BBu32 as i32;
const STATUS_FILE_TOO_LARGE: i32 = 0xC000_0904u32 as i32;
const STATUS_DISK_FULL: i32 = 0xC000_007Fu32 as i32;
const STATUS_IO_TIMEOUT: i32 = 0xC000_00B5u32 as i32;
const STATUS_UNEXPECTED_IO_ERROR: i32 = 0xC000_00E9u32 as i32;
const STATUS_CONNECTION_DISCONNECTED: i32 = 0xC000_020Cu32 as i32;
const STATUS_SHARING_VIOLATION: i32 = 0xC000_0043u32 as i32;

fn nt(code: i32) -> FspError {
    FspError::NTSTATUS(code)
}

#[derive(Clone)]
pub struct VolSnap {
    pub id: String,
    pub letter: char,
    pub total: u64,
    pub free: u64,
}

pub struct DiskFs {
    rpc: RpcClient,
    /// `true`: `\` is a virtual folder and the first component is a drive letter.
    tree: bool,
    volumes: Vec<VolSnap>,
    read_only: bool,
    chunk: u32,
    max_file: u64,
    label: String,
}

impl DiskFs {
    pub fn new(
        rpc: RpcClient,
        tree: bool,
        volumes: Vec<VolSnap>,
        read_only: bool,
        chunk: u32,
        max_file: u64,
        label: String,
    ) -> Self {
        Self {
            rpc,
            tree,
            volumes,
            read_only,
            chunk,
            max_file,
            label,
        }
    }

    fn block(&self, req: Request) -> winfsp::Result<ResponseBody> {
        self.rpc.call_blocking(req).map_err(map_rpc)
    }

    fn parse(&self, name: &U16CStr) -> winfsp::Result<Node> {
        let text = String::from_utf16_lossy(name.as_slice());
        let trimmed = text.trim_matches('\\');
        if trimmed.is_empty() {
            return if self.tree {
                Ok(Node::Root)
            } else {
                Ok(Node::Remote {
                    volume_id: self.only_volume()?.id.clone(),
                    rel: String::new(),
                })
            };
        }
        let parts: Vec<&str> = trimmed
            .split(['\\', '/'])
            .filter(|part| !part.is_empty())
            .collect();
        if parts.iter().any(|part| *part == "." || *part == "..") {
            return Err(nt(STATUS_OBJECT_NAME_INVALID));
        }
        if self.tree {
            let letter = parts[0];
            if letter.chars().count() != 1 {
                return Err(nt(STATUS_OBJECT_NAME_NOT_FOUND));
            }
            let volume = self
                .volumes
                .iter()
                .find(|volume| volume.letter.to_string().eq_ignore_ascii_case(letter))
                .ok_or_else(|| nt(STATUS_OBJECT_NAME_NOT_FOUND))?;
            let rel = parts[1..].join("/");
            validate_rel_path(&rel).map_err(|_| nt(STATUS_OBJECT_NAME_INVALID))?;
            Ok(Node::Remote {
                volume_id: volume.id.clone(),
                rel,
            })
        } else {
            let rel = parts.join("/");
            validate_rel_path(&rel).map_err(|_| nt(STATUS_OBJECT_NAME_INVALID))?;
            Ok(Node::Remote {
                volume_id: self.only_volume()?.id.clone(),
                rel,
            })
        }
    }

    fn only_volume(&self) -> winfsp::Result<&VolSnap> {
        self.volumes
            .first()
            .ok_or_else(|| nt(STATUS_OBJECT_NAME_NOT_FOUND))
    }

    fn stat_node(&self, node: &Node) -> winfsp::Result<FileMeta> {
        match node {
            Node::Root => Ok(dir_meta()),
            Node::Remote { volume_id, rel } => {
                let body = self.block(Request::Stat {
                    volume_id: volume_id.clone(),
                    path: rel.clone(),
                })?;
                expect_meta(body)
            }
        }
    }

    fn ensure_session(&self, ctx: &FileCtx) -> winfsp::Result<()> {
        let _guard = lock(&ctx.arm);
        if ctx.write_armed.load(Ordering::Acquire) {
            return Ok(());
        }
        if self.read_only {
            return Err(nt(STATUS_MEDIA_WRITE_PROTECTED));
        }
        let Node::Remote { volume_id, rel } = &ctx.node else {
            return Err(nt(STATUS_ACCESS_DENIED));
        };
        let body = self.block(Request::BeginWrite {
            volume_id: volume_id.clone(),
            path: rel.clone(),
            mode: WriteMode::Modify,
        })?;
        *lock(&ctx.meta) = expect_meta(body)?;
        ctx.write_armed.store(true, Ordering::Release);
        Ok(())
    }

    fn finish(&self, ctx: &FileCtx) {
        let delete = ctx.delete_pending.swap(false, Ordering::AcqRel);
        let armed = ctx.write_armed.swap(false, Ordering::AcqRel);
        if !delete && !armed {
            return;
        }
        let Node::Remote { volume_id, rel } = &ctx.node else {
            return;
        };
        let req = if delete {
            Request::Delete {
                volume_id: volume_id.clone(),
                path: rel.clone(),
            }
        } else if ctx.failed.load(Ordering::Acquire) {
            Request::Abort {
                volume_id: volume_id.clone(),
                path: rel.clone(),
            }
        } else {
            Request::Commit {
                volume_id: volume_id.clone(),
                path: rel.clone(),
            }
        };
        if let Err(err) = self.rpc.call_blocking(req) {
            tracing::error!(error = %err, "failed to finish a file operation; the mount may be out of date until reconnect");
        }
    }

    fn fill_directory(
        &self,
        ctx: &FileCtx,
        pattern: Option<&U16CStr>,
        dir_lock: &winfsp::filesystem::DirBufferLock<'_>,
    ) -> winfsp::Result<()> {
        let entries = match &ctx.node {
            Node::Root => {
                let mut entries = vec![
                    NamedMeta {
                        name: ".".into(),
                        meta: dir_meta(),
                    },
                    NamedMeta {
                        name: "..".into(),
                        meta: dir_meta(),
                    },
                ];
                for volume in &self.volumes {
                    entries.push(NamedMeta {
                        name: volume.letter.to_string(),
                        meta: dir_meta(),
                    });
                }
                entries
            }
            Node::Remote { volume_id, rel } => {
                let body = self.block(Request::List {
                    volume_id: volume_id.clone(),
                    path: rel.clone(),
                })?;
                let ResponseBody::Entries(entries) = body else {
                    return Err(nt(STATUS_UNEXPECTED_IO_ERROR));
                };
                entries
                    .into_iter()
                    .map(|entry| NamedMeta {
                        name: entry.name,
                        meta: entry.meta,
                    })
                    .collect()
            }
        };
        for entry in entries {
            if !name_matches(pattern, &entry.name) {
                continue;
            }
            let mut dir_info = DirInfo::<255>::new();
            if dir_info.set_name(&entry.name).is_err() {
                tracing::warn!(name = %entry.name, "skipping directory entry with an overlong name");
                continue;
            }
            fill_info(dir_info.file_info_mut(), &entry.meta, fnv(&entry.name));
            if dir_lock.write(&mut dir_info).is_err() {
                break;
            }
        }
        Ok(())
    }
}

struct NamedMeta {
    name: String,
    meta: FileMeta,
}

enum Node {
    Root,
    Remote { volume_id: String, rel: String },
}

pub struct FileCtx {
    node: Node,
    is_dir: bool,
    dir_buffer: DirBuffer,
    delete_pending: AtomicBool,
    write_armed: AtomicBool,
    failed: AtomicBool,
    arm: Mutex<()>,
    meta: Mutex<FileMeta>,
}

impl FileSystemContext for DiskFs {
    type FileContext = FileCtx;

    fn get_security_by_name(
        &self,
        file_name: &U16CStr,
        _security_descriptor: Option<&mut [c_void]>,
        _reparse_point_resolver: impl FnOnce(&U16CStr) -> Option<FileSecurity>,
    ) -> winfsp::Result<FileSecurity> {
        // Reparse points are rejected by the client. Do not ask WinFsp to follow them.
        let node = self.parse(file_name)?;
        let meta = self.stat_node(&node)?;
        Ok(FileSecurity {
            reparse: false,
            sz_security_descriptor: 0,
            attributes: attributes_of(&meta),
        })
    }

    fn open(
        &self,
        file_name: &U16CStr,
        create_options: u32,
        _granted_access: u32,
        file_info: &mut OpenFileInfo,
    ) -> winfsp::Result<Self::FileContext> {
        let node = self.parse(file_name)?;
        let meta = self.stat_node(&node)?;
        check_directory_intent(create_options, meta.is_dir)?;
        publish(file_info, &meta, file_name, node_index(&node));
        Ok(FileCtx::new(node, meta, false))
    }

    fn create(
        &self,
        file_name: &U16CStr,
        create_options: u32,
        _granted_access: u32,
        file_attributes: u32,
        _security_descriptor: Option<&[c_void]>,
        _allocation_size: u64,
        _extra_buffer: Option<&[u8]>,
        _extra_buffer_is_reparse_point: bool,
        file_info: &mut OpenFileInfo,
    ) -> winfsp::Result<Self::FileContext> {
        self.ensure_mutable()?;
        let node = self.parse(file_name)?;
        let Node::Remote { volume_id, rel } = &node else {
            return Err(nt(STATUS_ACCESS_DENIED));
        };
        let directory = create_options & FILE_DIRECTORY_FILE != 0
            || file_attributes & FILE_ATTRIBUTE_DIRECTORY != 0;
        let body = self.block(Request::Create {
            volume_id: volume_id.clone(),
            path: rel.clone(),
            directory,
        })?;
        let meta = expect_meta(body)?;
        publish(file_info, &meta, file_name, node_index(&node));
        Ok(FileCtx::new(node, meta, !directory))
    }

    fn overwrite(
        &self,
        context: &Self::FileContext,
        _file_attributes: u32,
        _replace_file_attributes: bool,
        _allocation_size: u64,
        _extra_buffer: Option<&[u8]>,
        file_info: &mut FileInfo,
    ) -> winfsp::Result<()> {
        self.ensure_mutable()?;
        let Node::Remote { volume_id, rel } = &context.node else {
            return Err(nt(STATUS_ACCESS_DENIED));
        };
        let body = self.block(Request::BeginWrite {
            volume_id: volume_id.clone(),
            path: rel.clone(),
            mode: WriteMode::Overwrite,
        })?;
        let meta = expect_meta(body)?;
        *lock(&context.meta) = meta.clone();
        context.write_armed.store(true, Ordering::Release);
        context.failed.store(false, Ordering::Release);
        fill_info(file_info, &meta, node_index(&context.node));
        Ok(())
    }

    fn cleanup(&self, context: &Self::FileContext, _file_name: Option<&U16CStr>, flags: u32) {
        if FspCleanupFlags::FspCleanupDelete.is_flagged(flags) {
            context.delete_pending.store(true, Ordering::Release);
        }
        self.finish(context);
    }

    fn close(&self, context: Self::FileContext) {
        self.finish(&context);
    }

    fn read(
        &self,
        context: &Self::FileContext,
        buffer: &mut [u8],
        offset: u64,
    ) -> winfsp::Result<u32> {
        if context.is_dir {
            return Err(nt(STATUS_FILE_IS_A_DIRECTORY));
        }
        let Node::Remote { volume_id, rel } = &context.node else {
            return Err(nt(STATUS_ACCESS_DENIED));
        };
        let chunk = self.chunk.max(1) as usize;
        let mut filled = 0usize;
        while filled < buffer.len() {
            let want = (buffer.len() - filled).min(chunk) as u32;
            let body = self.block(Request::Read {
                volume_id: volume_id.clone(),
                path: rel.clone(),
                offset: offset + filled as u64,
                len: want,
            })?;
            let ResponseBody::Data(data) = body else {
                return Err(nt(STATUS_UNEXPECTED_IO_ERROR));
            };
            if data.is_empty() {
                break;
            }
            let n = data.len().min(buffer.len() - filled);
            buffer[filled..filled + n].copy_from_slice(&data[..n]);
            filled += n;
            if n < want as usize {
                break;
            }
        }
        if filled == 0 {
            Err(nt(STATUS_END_OF_FILE))
        } else {
            Ok(filled as u32)
        }
    }

    fn write(
        &self,
        context: &Self::FileContext,
        buffer: &[u8],
        offset: u64,
        write_to_eof: bool,
        constrained_io: bool,
        file_info: &mut FileInfo,
    ) -> winfsp::Result<u32> {
        self.ensure_mutable()?;
        if context.is_dir {
            return Err(nt(STATUS_FILE_IS_A_DIRECTORY));
        }
        if let Err(err) = self.ensure_session(context) {
            context.failed.store(true, Ordering::Release);
            return Err(err);
        }
        let Node::Remote { volume_id, rel } = &context.node else {
            return Err(nt(STATUS_ACCESS_DENIED));
        };
        let mut at = if write_to_eof {
            lock(&context.meta).size
        } else {
            offset
        };
        let mut span = buffer.len() as u64;
        if constrained_io {
            let size = lock(&context.meta).size;
            span = span.min(size.saturating_sub(at));
        }
        if at.saturating_add(span) > self.max_file {
            context.failed.store(true, Ordering::Release);
            return Err(nt(STATUS_FILE_TOO_LARGE));
        }
        if constrained_io {
            let size = lock(&context.meta).size;
            if at >= size {
                fill_info(file_info, &lock(&context.meta), node_index(&context.node));
                return Ok(0);
            }
        }
        let chunk = self.chunk.max(1) as usize;
        let mut written = 0usize;
        while written < buffer.len() {
            if constrained_io {
                let size = lock(&context.meta).size;
                if at >= size {
                    break;
                }
            }
            let mut end = (written + chunk).min(buffer.len());
            if constrained_io {
                let size = lock(&context.meta).size;
                let room = size.saturating_sub(at) as usize;
                if room == 0 {
                    break;
                }
                end = end.min(written + room);
            }
            let result = self.block(Request::Write {
                volume_id: volume_id.clone(),
                path: rel.clone(),
                offset: at,
                data: buffer[written..end].to_vec(),
            });
            let body = match result {
                Ok(body) => body,
                Err(err) => {
                    context.failed.store(true, Ordering::Release);
                    return Err(err);
                }
            };
            let meta = match expect_meta(body) {
                Ok(meta) => meta,
                Err(err) => {
                    context.failed.store(true, Ordering::Release);
                    return Err(err);
                }
            };
            *lock(&context.meta) = meta;
            let n = end - written;
            written += n;
            at += n as u64;
        }
        fill_info(file_info, &lock(&context.meta), node_index(&context.node));
        Ok(written as u32)
    }

    fn flush(
        &self,
        context: Option<&Self::FileContext>,
        file_info: &mut FileInfo,
    ) -> winfsp::Result<()> {
        let Some(context) = context else {
            return Ok(());
        };
        if context.write_armed.load(Ordering::Acquire) {
            if let Node::Remote { volume_id, rel } = &context.node {
                if let Err(err) = self.block(Request::Flush {
                    volume_id: volume_id.clone(),
                    path: rel.clone(),
                }) {
                    context.failed.store(true, Ordering::Release);
                    return Err(err);
                }
            }
        }
        fill_info(file_info, &lock(&context.meta), node_index(&context.node));
        Ok(())
    }

    fn get_file_info(
        &self,
        context: &Self::FileContext,
        file_info: &mut FileInfo,
    ) -> winfsp::Result<()> {
        if !context.write_armed.load(Ordering::Acquire) {
            if let Ok(meta) = self.stat_node(&context.node) {
                *lock(&context.meta) = meta;
            }
        }
        fill_info(file_info, &lock(&context.meta), node_index(&context.node));
        Ok(())
    }

    fn read_directory(
        &self,
        context: &Self::FileContext,
        pattern: Option<&U16CStr>,
        marker: DirMarker<'_>,
        buffer: &mut [u8],
    ) -> winfsp::Result<u32> {
        if !context.is_dir {
            return Err(nt(STATUS_NOT_A_DIRECTORY));
        }
        if marker.is_none() {
            let dir_lock = context.dir_buffer.acquire(true, None)?;
            self.fill_directory(context, pattern, &dir_lock)?;
        }
        Ok(context.dir_buffer.read(marker, buffer))
    }

    fn rename(
        &self,
        context: &Self::FileContext,
        file_name: &U16CStr,
        new_file_name: &U16CStr,
        replace_if_exists: bool,
    ) -> winfsp::Result<()> {
        self.ensure_mutable()?;
        let from = match self.parse(file_name) {
            Ok(node) => node,
            Err(_) => context.node_clone(),
        };
        let to = self.parse(new_file_name)?;
        let (
            Node::Remote { volume_id, rel },
            Node::Remote {
                volume_id: new_volume,
                rel: new_rel,
            },
        ) = (from, to)
        else {
            return Err(nt(STATUS_ACCESS_DENIED));
        };
        if volume_id != new_volume {
            return Err(nt(STATUS_NOT_SUPPORTED));
        }
        self.block(Request::Rename {
            volume_id,
            path: rel,
            new_volume_id: new_volume,
            new_path: new_rel,
            replace: replace_if_exists,
        })?;
        Ok(())
    }

    fn set_basic_info(
        &self,
        context: &Self::FileContext,
        _file_attributes: u32,
        _creation_time: u64,
        _last_access_time: u64,
        _last_write_time: u64,
        _change_time: u64,
        file_info: &mut FileInfo,
    ) -> winfsp::Result<()> {
        // Timestamps are whatever the client stored. Accept the call so copies
        // are not failed by a metadata update.
        fill_info(file_info, &lock(&context.meta), node_index(&context.node));
        Ok(())
    }

    fn set_delete(
        &self,
        context: &Self::FileContext,
        _file_name: &U16CStr,
        delete_file: bool,
    ) -> winfsp::Result<()> {
        if delete_file {
            self.ensure_mutable()?;
        }
        context.delete_pending.store(delete_file, Ordering::Release);
        Ok(())
    }

    fn set_file_size(
        &self,
        context: &Self::FileContext,
        new_size: u64,
        set_allocation_size: bool,
        file_info: &mut FileInfo,
    ) -> winfsp::Result<()> {
        if set_allocation_size {
            fill_info(file_info, &lock(&context.meta), node_index(&context.node));
            return Ok(());
        }
        self.ensure_mutable()?;
        if new_size > self.max_file {
            return Err(nt(STATUS_FILE_TOO_LARGE));
        }
        if let Err(err) = self.ensure_session(context) {
            context.failed.store(true, Ordering::Release);
            return Err(err);
        }
        let Node::Remote { volume_id, rel } = &context.node else {
            return Err(nt(STATUS_ACCESS_DENIED));
        };
        let result = self.block(Request::SetSize {
            volume_id: volume_id.clone(),
            path: rel.clone(),
            size: new_size,
        });
        let body = match result {
            Ok(body) => body,
            Err(err) => {
                context.failed.store(true, Ordering::Release);
                return Err(err);
            }
        };
        let meta = expect_meta(body)?;
        *lock(&context.meta) = meta.clone();
        fill_info(file_info, &meta, node_index(&context.node));
        Ok(())
    }

    fn get_volume_info(&self, out_volume_info: &mut VolumeInfo) -> winfsp::Result<()> {
        let total = self
            .volumes
            .iter()
            .map(|volume| volume.total)
            .sum::<u64>()
            .max(4096);
        let free = self
            .volumes
            .iter()
            .map(|volume| volume.free)
            .sum::<u64>()
            .min(total);
        out_volume_info.total_size = total;
        out_volume_info.free_size = free;
        out_volume_info.set_volume_label(&self.label);
        Ok(())
    }
}

impl DiskFs {
    fn ensure_mutable(&self) -> winfsp::Result<()> {
        if self.read_only {
            Err(nt(STATUS_MEDIA_WRITE_PROTECTED))
        } else {
            Ok(())
        }
    }
}

impl FileCtx {
    fn new(node: Node, meta: FileMeta, armed: bool) -> Self {
        let is_dir = meta.is_dir;
        Self {
            node,
            is_dir,
            dir_buffer: DirBuffer::new(),
            delete_pending: AtomicBool::new(false),
            write_armed: AtomicBool::new(armed),
            failed: AtomicBool::new(false),
            arm: Mutex::new(()),
            meta: Mutex::new(meta),
        }
    }
}

impl Node {
    fn node_clone_from(ctx: &FileCtx) -> Node {
        match &ctx.node {
            Node::Root => Node::Root,
            Node::Remote { volume_id, rel } => Node::Remote {
                volume_id: volume_id.clone(),
                rel: rel.clone(),
            },
        }
    }
}

impl FileCtx {
    fn node_clone(&self) -> Node {
        Node::node_clone_from(self)
    }
}

fn expect_meta(body: ResponseBody) -> winfsp::Result<FileMeta> {
    match body {
        ResponseBody::Meta(meta) => Ok(meta),
        _ => Err(nt(STATUS_UNEXPECTED_IO_ERROR)),
    }
}

fn publish(info: &mut OpenFileInfo, meta: &FileMeta, name: &U16CStr, index: u64) {
    fill_info(info.as_mut(), meta, index);
    let wide = name.as_slice();
    if wide.len() < 1000 {
        info.set_normalized_name(wide, None);
    }
}

fn fill_info(info: &mut FileInfo, meta: &FileMeta, index: u64) {
    info.file_size = if meta.is_dir { 0 } else { meta.size };
    info.allocation_size = if meta.is_dir || meta.size == 0 {
        0
    } else {
        meta.size.saturating_add(4095) & !4095
    };
    info.file_attributes = attributes_of(meta);
    info.reparse_tag = 0;
    info.creation_time = meta.ctime;
    info.last_access_time = meta.atime;
    info.last_write_time = meta.mtime;
    info.change_time = meta.mtime;
    info.index_number = index;
    info.hard_links = 0;
    info.ea_size = 0;
}

fn attributes_of(meta: &FileMeta) -> u32 {
    if meta.is_dir {
        FILE_ATTRIBUTE_DIRECTORY
            | if meta.read_only {
                FILE_ATTRIBUTE_READONLY
            } else {
                0
            }
    } else if meta.read_only {
        FILE_ATTRIBUTE_READONLY
    } else {
        FILE_ATTRIBUTE_NORMAL
    }
}

fn dir_meta() -> FileMeta {
    let now = system_time_to_filetime(SystemTime::now());
    FileMeta {
        size: 0,
        is_dir: true,
        read_only: false,
        ctime: now,
        atime: now,
        mtime: now,
    }
}

fn check_directory_intent(create_options: u32, is_dir: bool) -> winfsp::Result<()> {
    if is_dir && create_options & FILE_NON_DIRECTORY_FILE != 0 {
        return Err(nt(STATUS_FILE_IS_A_DIRECTORY));
    }
    if !is_dir && create_options & FILE_DIRECTORY_FILE != 0 {
        return Err(nt(STATUS_NOT_A_DIRECTORY));
    }
    Ok(())
}

fn node_index(node: &Node) -> u64 {
    match node {
        Node::Root => 1,
        Node::Remote { volume_id, rel } => fnv(&format!("{volume_id}/{rel}")),
    }
}

fn fnv(text: &str) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

fn name_matches(pattern: Option<&U16CStr>, name: &str) -> bool {
    let Some(pattern) = pattern else {
        return true;
    };
    let pattern = String::from_utf16_lossy(pattern.as_slice());
    if pattern.is_empty() || pattern == "*" || pattern == "*.*" {
        return true;
    }
    if name == "." || name == ".." {
        return true;
    }
    glob_match(&pattern.to_ascii_lowercase(), &name.to_ascii_lowercase())
}

fn glob_match(pattern: &str, name: &str) -> bool {
    fn rec(pattern: &[u8], name: &[u8]) -> bool {
        if pattern.is_empty() {
            return name.is_empty();
        }
        if pattern[0] == b'*' {
            if pattern.len() == 1 {
                return true;
            }
            let mut index = 0;
            while index <= name.len() {
                if rec(&pattern[1..], &name[index..]) {
                    return true;
                }
                if index == name.len() {
                    return false;
                }
                index += 1;
            }
            return false;
        }
        if name.is_empty() {
            return false;
        }
        if pattern[0] == b'?' || pattern[0] == name[0] {
            return rec(&pattern[1..], &name[1..]);
        }
        false
    }
    rec(pattern.as_bytes(), name.as_bytes())
}

fn map_rpc(err: RpcError) -> FspError {
    match err {
        RpcError::Status(status) => map_status(status),
        RpcError::Timeout => {
            tracing::warn!("filesystem operation timed out");
            nt(STATUS_IO_TIMEOUT)
        }
        RpcError::Disconnected => {
            tracing::warn!("filesystem operation failed because the peer disconnected");
            nt(STATUS_CONNECTION_DISCONNECTED)
        }
        RpcError::Proto(msg) => {
            tracing::error!(%msg, "protocol error");
            nt(STATUS_UNEXPECTED_IO_ERROR)
        }
    }
}

fn map_status(status: StatusCode) -> FspError {
    if !matches!(
        status,
        StatusCode::NotFound | StatusCode::ParentNotFound | StatusCode::Ok
    ) {
        tracing::debug!(%status, "remote status");
    }
    let code = match status {
        StatusCode::Ok => 0,
        StatusCode::NotFound => STATUS_OBJECT_NAME_NOT_FOUND,
        StatusCode::ParentNotFound => STATUS_OBJECT_PATH_NOT_FOUND,
        StatusCode::AccessDenied | StatusCode::Reparse => STATUS_ACCESS_DENIED,
        StatusCode::AlreadyExists => STATUS_OBJECT_NAME_COLLISION,
        StatusCode::NotADirectory => STATUS_NOT_A_DIRECTORY,
        StatusCode::IsADirectory => STATUS_FILE_IS_A_DIRECTORY,
        StatusCode::NotEmpty => STATUS_DIRECTORY_NOT_EMPTY,
        StatusCode::InvalidPath => STATUS_OBJECT_NAME_INVALID,
        StatusCode::ReadOnly => STATUS_MEDIA_WRITE_PROTECTED,
        StatusCode::TooLarge => STATUS_FILE_TOO_LARGE,
        StatusCode::Quota => STATUS_DISK_FULL,
        StatusCode::Io => STATUS_UNEXPECTED_IO_ERROR,
        StatusCode::Busy => STATUS_SHARING_VIOLATION,
        StatusCode::Unsupported | StatusCode::BadToken | StatusCode::BadVersion => {
            STATUS_NOT_SUPPORTED
        }
    };
    nt(code)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}
