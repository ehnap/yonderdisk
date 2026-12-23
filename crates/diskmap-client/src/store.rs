//! Local filesystem operations behind the protocol.
//!
//! Writes land in a hidden staging file in the same directory and replace the
//! destination only on `commit`. A dropped connection discards staging files,
//! so a failed copy does not leave a half-written destination.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::SystemTime;

use diskmap_protocol::{
    path_key, resolve, system_time_to_filetime, validate_rel_path, DirEntry, FileMeta, HelloAck,
    PathError, Request, ResponseBody, StatusCode, VolumeKind, WriteMode, CAP_WRITE, DEFAULT_CHUNK,
    DEFAULT_MAX_FILE, DEFAULT_MAX_SESSION, MAX_CHUNK, MIN_CHUNK, PROTOCOL_VERSION,
};
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    MoveFileExW, SetFileAttributesW, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_TEMPORARY,
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
};

/// Caps agreed with the peer during `hello`.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub read_only: bool,
    pub chunk_size: u32,
    pub max_file_bytes: u64,
    pub max_session_bytes: u64,
}

impl Limits {
    pub fn new(
        read_only: bool,
        chunk_size: u32,
        max_file_bytes: u64,
        max_session_bytes: u64,
    ) -> Result<Self, String> {
        if !(MIN_CHUNK..=MAX_CHUNK).contains(&chunk_size) {
            return Err(format!(
                "chunk size must be between {MIN_CHUNK} and {MAX_CHUNK} bytes"
            ));
        }
        if max_file_bytes == 0 || max_session_bytes == 0 {
            return Err("file and session limits must be greater than zero".into());
        }
        Ok(Self {
            read_only,
            chunk_size,
            max_file_bytes,
            max_session_bytes,
        })
    }

    pub fn relaxed_for_tests() -> Self {
        Self {
            read_only: false,
            chunk_size: DEFAULT_CHUNK,
            max_file_bytes: DEFAULT_MAX_FILE,
            max_session_bytes: DEFAULT_MAX_SESSION,
        }
    }
}

/// A local volume. `root` never leaves this process.
#[derive(Debug, Clone)]
pub struct Volume {
    pub id: String,
    pub letter: char,
    pub label: String,
    pub fs_type: String,
    pub total_bytes: u64,
    pub free_bytes: u64,
    pub kind: VolumeKind,
    pub root: PathBuf,
    pub read_only: bool,
}

impl Volume {
    fn desc(&self) -> diskmap_protocol::VolumeDesc {
        diskmap_protocol::VolumeDesc {
            id: self.id.clone(),
            letter: self.letter,
            label: self.label.clone(),
            fs_type: self.fs_type.clone(),
            total_bytes: self.total_bytes,
            free_bytes: self.free_bytes,
            kind: self.kind,
            read_only: self.read_only,
        }
    }
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct WriteKey {
    volume_id: String,
    path_key: String,
}

struct WriteSlot {
    owner: u64,
    refs: u32,
    dest: PathBuf,
    session: Arc<Mutex<WriteSession>>,
}

struct WriteSession {
    file: Option<File>,
    temp: PathBuf,
}

pub struct Store {
    limits: Limits,
    dynamic: bool,
    volumes: Mutex<Vec<Volume>>,
    writes: Mutex<BTreeMap<WriteKey, WriteSlot>>,
    next_conn: AtomicU64,
    seq: AtomicU64,
}

impl Store {
    /// Enumerate this machine's fixed and removable disks.
    pub fn system(limits: Limits) -> Self {
        Self::from_parts(limits, crate::enumerate_volumes(), true)
    }

    /// Serve an explicit volume list. Used by tests so the suite never touches
    /// the machine's real disks.
    pub fn with_volumes(limits: Limits, volumes: Vec<Volume>) -> Self {
        Self::from_parts(limits, volumes, false)
    }

    fn from_parts(limits: Limits, volumes: Vec<Volume>, dynamic: bool) -> Self {
        Self {
            limits,
            dynamic,
            volumes: Mutex::new(volumes),
            writes: Mutex::new(BTreeMap::new()),
            next_conn: AtomicU64::new(1),
            seq: AtomicU64::new(1),
        }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    pub fn volumes(&self) -> Vec<Volume> {
        lock(&self.volumes).clone()
    }

    pub fn hello_ack(&self) -> HelloAck {
        HelloAck {
            version: PROTOCOL_VERSION,
            flags: if self.limits.read_only { 0 } else { CAP_WRITE },
            chunk_size: self.limits.chunk_size,
            max_file_bytes: self.limits.max_file_bytes,
            max_session_bytes: self.limits.max_session_bytes,
        }
    }

    pub fn alloc_conn(&self) -> u64 {
        self.next_conn.fetch_add(1, Ordering::Relaxed)
    }

    /// Best-effort hot-plug refresh. Logs arrivals and removals. Mounts on the
    /// server stay as they were until that process reconnects.
    pub fn refresh(&self) {
        if !self.dynamic {
            return;
        }
        let now = crate::enumerate_volumes();
        let mut volumes = lock(&self.volumes);
        let old: BTreeSet<_> = volumes.iter().map(|v| v.id.clone()).collect();
        let new: BTreeSet<_> = now.iter().map(|v| v.id.clone()).collect();
        for id in new.difference(&old) {
            tracing::info!(
                volume_id = %id,
                "volume appeared; restart diskmap-server to mount it"
            );
        }
        for id in old.difference(&new) {
            tracing::info!(
                volume_id = %id,
                "volume disappeared; restart diskmap-server to update mounts"
            );
        }
        *volumes = now;
    }

    pub fn drop_conn(&self, conn: u64) {
        let slots: Vec<WriteSlot> = {
            let mut writes = lock(&self.writes);
            let keys: Vec<_> = writes
                .iter()
                .filter(|(_, slot)| slot.owner == conn)
                .map(|(key, _)| key.clone())
                .collect();
            keys.into_iter()
                .filter_map(|key| writes.remove(&key))
                .collect()
        };
        if slots.is_empty() {
            return;
        }
        tracing::info!(
            conn,
            n = slots.len(),
            "discarding uncommitted uploads after disconnect"
        );
        for slot in slots {
            lock(&slot.session).discard();
        }
    }

    pub fn handle(
        &self,
        conn: u64,
        traffic: &AtomicU64,
        req: Request,
    ) -> Result<ResponseBody, StatusCode> {
        let result = self.dispatch(conn, traffic, req);
        if let Err(status) = &result {
            if !matches!(
                status,
                StatusCode::NotFound | StatusCode::ParentNotFound | StatusCode::Ok
            ) {
                tracing::debug!(%status, "op failed");
            }
        }
        result
    }

    fn dispatch(
        &self,
        conn: u64,
        traffic: &AtomicU64,
        req: Request,
    ) -> Result<ResponseBody, StatusCode> {
        match req {
            Request::Hello { .. } => Err(StatusCode::BadVersion),
            Request::Ping => Ok(ResponseBody::Empty),
            Request::ListVolumes => {
                self.refresh();
                Ok(ResponseBody::Volumes(
                    self.volumes().into_iter().map(|v| v.desc()).collect(),
                ))
            }
            Request::List { volume_id, path } => {
                let volume = self.volume(&volume_id)?;
                Ok(ResponseBody::Entries(self.list(&volume, &path)?))
            }
            Request::Stat { volume_id, path } => {
                let volume = self.volume(&volume_id)?;
                Ok(ResponseBody::Meta(self.stat(&volume, &path)?))
            }
            Request::Read {
                volume_id,
                path,
                offset,
                len,
            } => {
                if len > self.limits.chunk_size {
                    return Err(StatusCode::TooLarge);
                }
                charge(traffic, self.limits.max_session_bytes, len as u64)?;
                let volume = self.volume(&volume_id)?;
                Ok(ResponseBody::Data(
                    self.read_at(&volume, &path, offset, len)?,
                ))
            }
            Request::Write {
                volume_id,
                path,
                offset,
                data,
            } => {
                if data.len() > self.limits.chunk_size as usize {
                    return Err(StatusCode::TooLarge);
                }
                charge(traffic, self.limits.max_session_bytes, data.len() as u64)?;
                let volume = self.volume(&volume_id)?;
                Ok(ResponseBody::Meta(
                    self.write_at(conn, &volume, &path, offset, &data)?,
                ))
            }
            Request::Create {
                volume_id,
                path,
                directory,
            } => {
                let volume = self.volume(&volume_id)?;
                let meta = if directory {
                    self.mkdir(conn, &volume, &path)?
                } else {
                    self.create_file(conn, &volume, &path)?
                };
                Ok(ResponseBody::Meta(meta))
            }
            Request::BeginWrite {
                volume_id,
                path,
                mode,
            } => {
                let volume = self.volume(&volume_id)?;
                Ok(ResponseBody::Meta(
                    self.begin_write(conn, &volume, &path, mode)?,
                ))
            }
            Request::Delete { volume_id, path } => {
                let volume = self.volume(&volume_id)?;
                self.delete(conn, &volume, &path)?;
                Ok(ResponseBody::Empty)
            }
            Request::Rename {
                volume_id,
                path,
                new_volume_id,
                new_path,
                replace,
            } => {
                if volume_id != new_volume_id {
                    return Err(StatusCode::Unsupported);
                }
                let volume = self.volume(&volume_id)?;
                self.rename(conn, &volume, &path, &new_path, replace)?;
                Ok(ResponseBody::Empty)
            }
            Request::SetSize {
                volume_id,
                path,
                size,
            } => {
                let volume = self.volume(&volume_id)?;
                Ok(ResponseBody::Meta(
                    self.set_size(conn, &volume, &path, size)?,
                ))
            }
            Request::Commit { volume_id, path } => {
                let volume = self.volume(&volume_id)?;
                Ok(ResponseBody::Meta(self.commit(conn, &volume, &path)?))
            }
            Request::Abort { volume_id, path } => {
                let volume = self.volume(&volume_id)?;
                self.abort(conn, &volume, &path)?;
                Ok(ResponseBody::Empty)
            }
            Request::Flush { volume_id, path } => {
                let volume = self.volume(&volume_id)?;
                self.flush(conn, &volume, &path)?;
                Ok(ResponseBody::Empty)
            }
        }
    }

    fn volume(&self, id: &str) -> Result<Volume, StatusCode> {
        if !valid_id(id) {
            return Err(StatusCode::InvalidPath);
        }
        if let Some(volume) = self.find_volume(id) {
            return Ok(volume);
        }
        if self.dynamic {
            self.refresh();
            if let Some(volume) = self.find_volume(id) {
                return Ok(volume);
            }
        }
        Err(StatusCode::NotFound)
    }

    fn find_volume(&self, id: &str) -> Option<Volume> {
        lock(&self.volumes).iter().find(|v| v.id == id).cloned()
    }

    fn ensure_write(&self, volume: &Volume) -> Result<(), StatusCode> {
        if self.limits.read_only || volume.read_only {
            Err(StatusCode::ReadOnly)
        } else {
            Ok(())
        }
    }

    fn list(&self, volume: &Volume, rel: &str) -> Result<Vec<DirEntry>, StatusCode> {
        let resolved = resolve(&volume.root, rel).map_err(map_path)?;
        if !resolved.exists {
            return Err(StatusCode::NotFound);
        }
        if !resolved.is_dir {
            return Err(StatusCode::NotADirectory);
        }
        let dir_meta =
            meta_from_metadata(&fs::symlink_metadata(&resolved.path).map_err(map_io)?, true);
        let mut entries = Vec::new();
        for entry in fs::read_dir(&resolved.path).map_err(map_io)? {
            let entry = entry.map_err(map_io)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            if is_staging_name(&name) {
                continue;
            }
            let meta = match entry.metadata() {
                Ok(meta) => meta,
                Err(err) => {
                    tracing::debug!(%name, error = %err, "skipping unlistable entry");
                    continue;
                }
            };
            if meta.file_attributes() & 0x400 != 0 {
                tracing::debug!(%name, "skipping reparse point");
                continue;
            }
            entries.push(DirEntry {
                name,
                meta: meta_from_metadata(&meta, meta.is_dir()),
            });
        }

        let dir_key = path_key(&resolved.path);
        let overlays: Vec<(String, FileMeta)> = {
            let writes = lock(&self.writes);
            let mut found = Vec::new();
            for slot in writes.values() {
                let Some(parent) = slot.dest.parent() else {
                    continue;
                };
                if path_key(parent) != dir_key {
                    continue;
                }
                let Some(name) = slot
                    .dest
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                else {
                    continue;
                };
                if is_staging_name(&name) {
                    continue;
                }
                let meta = match meta_from_session(&lock(&slot.session)) {
                    Ok(meta) => meta,
                    Err(_) => continue,
                };
                found.push((name, meta));
            }
            found
        };
        for (name, meta) in overlays {
            if let Some(existing) = entries
                .iter_mut()
                .find(|entry| entry.name.eq_ignore_ascii_case(&name))
            {
                existing.meta = meta;
            } else {
                entries.push(DirEntry { name, meta });
            }
        }

        let mut listed = vec![
            DirEntry {
                name: ".".into(),
                meta: dir_meta.clone(),
            },
            DirEntry {
                name: "..".into(),
                meta: dir_meta,
            },
        ];
        entries.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        listed.extend(entries);
        if listed.len() > 200_000 {
            return Err(StatusCode::TooLarge);
        }
        Ok(listed)
    }

    fn stat(&self, volume: &Volume, rel: &str) -> Result<FileMeta, StatusCode> {
        let key = write_key(&volume.id, rel)?;
        if let Some(meta) = self.session_meta(&key) {
            return Ok(meta);
        }
        let resolved = resolve(&volume.root, rel).map_err(map_path)?;
        if !resolved.exists {
            return Err(StatusCode::NotFound);
        }
        let meta = fs::symlink_metadata(&resolved.path).map_err(map_io)?;
        Ok(meta_from_metadata(&meta, meta.is_dir()))
    }

    fn read_at(
        &self,
        volume: &Volume,
        rel: &str,
        offset: u64,
        len: u32,
    ) -> Result<Vec<u8>, StatusCode> {
        if len == 0 {
            return Ok(Vec::new());
        }
        check_span(offset, len as u64, self.limits.max_file_bytes)?;
        let key = write_key(&volume.id, rel)?;
        if let Some(session) = self.session_arc(&key) {
            let mut session = lock(&session);
            let file = session.file.as_mut().ok_or(StatusCode::Io)?;
            return read_file(file, offset, len);
        }
        let resolved = resolve(&volume.root, rel).map_err(map_path)?;
        if !resolved.exists {
            return Err(StatusCode::NotFound);
        }
        if resolved.is_dir {
            return Err(StatusCode::IsADirectory);
        }
        let mut file = File::open(&resolved.path).map_err(map_io)?;
        read_file(&mut file, offset, len)
    }

    fn create_file(&self, conn: u64, volume: &Volume, rel: &str) -> Result<FileMeta, StatusCode> {
        self.ensure_write(volume)?;
        let resolved = resolve(&volume.root, rel).map_err(map_path)?;
        if resolved.exists {
            return Err(if resolved.is_dir {
                StatusCode::IsADirectory
            } else {
                StatusCode::AlreadyExists
            });
        }
        let key = write_key(&volume.id, rel)?;
        if self.session_arc(&key).is_some() {
            return Err(StatusCode::AlreadyExists);
        }
        self.insert_session(conn, key, &resolved.path, None)
    }

    fn mkdir(&self, _conn: u64, volume: &Volume, rel: &str) -> Result<FileMeta, StatusCode> {
        self.ensure_write(volume)?;
        if rel.is_empty() {
            return Err(StatusCode::AlreadyExists);
        }
        let resolved = resolve(&volume.root, rel).map_err(map_path)?;
        if resolved.exists {
            return Err(StatusCode::AlreadyExists);
        }
        fs::create_dir(&resolved.path).map_err(map_io)?;
        let meta = fs::symlink_metadata(&resolved.path).map_err(map_io)?;
        Ok(meta_from_metadata(&meta, true))
    }

    fn begin_write(
        &self,
        conn: u64,
        volume: &Volume,
        rel: &str,
        mode: WriteMode,
    ) -> Result<FileMeta, StatusCode> {
        self.ensure_write(volume)?;
        let resolved = resolve(&volume.root, rel).map_err(map_path)?;
        if resolved.exists && resolved.is_dir {
            return Err(StatusCode::IsADirectory);
        }
        let key = write_key(&volume.id, rel)?;
        if let Some(existing) = self.bump_existing(conn, &key, mode)? {
            return Ok(existing);
        }
        let seed = match mode {
            WriteMode::Overwrite => None,
            WriteMode::Modify => {
                if !resolved.exists {
                    return Err(StatusCode::NotFound);
                }
                let len = fs::symlink_metadata(&resolved.path).map_err(map_io)?.len();
                if len > self.limits.max_file_bytes {
                    return Err(StatusCode::TooLarge);
                }
                Some(resolved.path.clone())
            }
        };
        self.insert_session(conn, key, &resolved.path, seed)
    }

    fn write_at(
        &self,
        conn: u64,
        volume: &Volume,
        rel: &str,
        offset: u64,
        data: &[u8],
    ) -> Result<FileMeta, StatusCode> {
        self.ensure_write(volume)?;
        check_span(offset, data.len() as u64, self.limits.max_file_bytes)?;
        let key = write_key(&volume.id, rel)?;
        let session = self.owned_session(conn, &key)?;
        let mut session = lock(&session);
        let file = session.file.as_mut().ok_or(StatusCode::Io)?;
        file.seek(SeekFrom::Start(offset)).map_err(map_io)?;
        file.write_all(data).map_err(map_io)?;
        meta_from_session(&session)
    }

    fn set_size(
        &self,
        conn: u64,
        volume: &Volume,
        rel: &str,
        size: u64,
    ) -> Result<FileMeta, StatusCode> {
        self.ensure_write(volume)?;
        if size > self.limits.max_file_bytes {
            return Err(StatusCode::TooLarge);
        }
        let key = write_key(&volume.id, rel)?;
        let session = self.owned_session(conn, &key)?;
        let mut session = lock(&session);
        let file = session.file.as_mut().ok_or(StatusCode::Io)?;
        file.set_len(size).map_err(map_io)?;
        meta_from_session(&session)
    }

    fn flush(&self, conn: u64, volume: &Volume, rel: &str) -> Result<(), StatusCode> {
        let key = write_key(&volume.id, rel)?;
        let Ok(session) = self.owned_session(conn, &key) else {
            return Ok(());
        };
        let mut session = lock(&session);
        if let Some(file) = session.file.as_mut() {
            file.flush().map_err(map_io)?;
        }
        Ok(())
    }

    fn commit(&self, conn: u64, volume: &Volume, rel: &str) -> Result<FileMeta, StatusCode> {
        let key = write_key(&volume.id, rel)?;
        let finished = {
            let mut writes = lock(&self.writes);
            let Some(slot) = writes.get_mut(&key) else {
                drop(writes);
                return self.stat(volume, rel);
            };
            if slot.owner != conn {
                return Err(StatusCode::Busy);
            }
            slot.refs = slot.refs.saturating_sub(1);
            if slot.refs > 0 {
                let session = Arc::clone(&slot.session);
                drop(writes);
                return meta_from_session(&lock(&session));
            }
            writes.remove(&key)
        };
        let Some(slot) = finished else {
            return self.stat(volume, rel);
        };
        let mut session = lock(&slot.session);
        let meta = session.finish_replace(&slot.dest)?;
        Ok(meta)
    }

    fn abort(&self, conn: u64, volume: &Volume, rel: &str) -> Result<(), StatusCode> {
        let key = write_key(&volume.id, rel)?;
        let finished = {
            let mut writes = lock(&self.writes);
            let Some(slot) = writes.get_mut(&key) else {
                return Ok(());
            };
            if slot.owner != conn {
                return Err(StatusCode::Busy);
            }
            slot.refs = slot.refs.saturating_sub(1);
            if slot.refs > 0 {
                return Ok(());
            }
            writes.remove(&key)
        };
        if let Some(slot) = finished {
            lock(&slot.session).discard();
        }
        Ok(())
    }

    fn delete(&self, conn: u64, volume: &Volume, rel: &str) -> Result<(), StatusCode> {
        self.ensure_write(volume)?;
        if rel.is_empty() {
            return Err(StatusCode::AccessDenied);
        }
        let key = write_key(&volume.id, rel)?;
        let removed = {
            let mut writes = lock(&self.writes);
            match writes.get(&key) {
                Some(slot) if slot.owner != conn => return Err(StatusCode::Busy),
                Some(_) => writes.remove(&key),
                None => None,
            }
        };
        let had_session = removed.is_some();
        if let Some(slot) = removed {
            lock(&slot.session).discard();
        }
        let resolved = resolve(&volume.root, rel).map_err(map_path)?;
        if !resolved.exists {
            return if had_session {
                Ok(())
            } else {
                Err(StatusCode::NotFound)
            };
        }
        let meta = fs::symlink_metadata(&resolved.path).map_err(map_io)?;
        if meta.is_dir() {
            fs::remove_dir(&resolved.path).map_err(map_io)?;
        } else {
            fs::remove_file(&resolved.path).map_err(map_io)?;
        }
        Ok(())
    }

    fn rename(
        &self,
        conn: u64,
        volume: &Volume,
        from: &str,
        to: &str,
        replace: bool,
    ) -> Result<(), StatusCode> {
        self.ensure_write(volume)?;
        if from.is_empty() || to.is_empty() {
            return Err(StatusCode::AccessDenied);
        }
        let from_key = write_key(&volume.id, from)?;
        let to_key = write_key(&volume.id, to)?;
        {
            let writes = lock(&self.writes);
            for key in [&from_key, &to_key] {
                if let Some(slot) = writes.get(key) {
                    if slot.owner != conn || slot.refs > 0 {
                        return Err(StatusCode::Busy);
                    }
                }
            }
        }
        let src = resolve(&volume.root, from).map_err(map_path)?;
        if !src.exists {
            return Err(StatusCode::NotFound);
        }
        let dst = resolve(&volume.root, to).map_err(map_path)?;
        if dst.exists && !replace {
            return Err(StatusCode::AlreadyExists);
        }
        if dst.exists && path_key(&src.path) == path_key(&dst.path) {
            return Ok(());
        }
        if replace {
            move_replace(&src.path, &dst.path)?;
        } else {
            fs::rename(&src.path, &dst.path).map_err(map_io)?;
        }
        Ok(())
    }

    fn bump_existing(
        &self,
        conn: u64,
        key: &WriteKey,
        mode: WriteMode,
    ) -> Result<Option<FileMeta>, StatusCode> {
        let session = {
            let mut writes = lock(&self.writes);
            let Some(slot) = writes.get_mut(key) else {
                return Ok(None);
            };
            if slot.owner != conn {
                return Err(StatusCode::Busy);
            }
            slot.refs = slot.refs.saturating_add(1);
            Arc::clone(&slot.session)
        };
        let mut session = lock(&session);
        if mode == WriteMode::Overwrite {
            if let Some(file) = session.file.as_mut() {
                file.set_len(0).map_err(map_io)?;
            }
        }
        Ok(Some(meta_from_session(&session)?))
    }

    fn insert_session(
        &self,
        conn: u64,
        key: WriteKey,
        dest: &Path,
        seed: Option<PathBuf>,
    ) -> Result<FileMeta, StatusCode> {
        let parent = dest.parent().ok_or(StatusCode::InvalidPath)?;
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(".diskmap-{conn}-{seq}.tmp"));
        let file = if let Some(seed) = seed {
            fs::copy(&seed, &temp).map_err(map_io)?;
            hide_staging(&temp);
            OpenOptions::new()
                .read(true)
                .write(true)
                .open(&temp)
                .map_err(map_io)?
        } else {
            create_staging(&temp)?
        };
        let session = Arc::new(Mutex::new(WriteSession {
            file: Some(file),
            temp,
        }));
        let meta = meta_from_session(&lock(&session))?;
        let mut writes = lock(&self.writes);
        if writes.contains_key(&key) {
            drop(writes);
            lock(&session).discard();
            return Err(StatusCode::Busy);
        }
        writes.insert(
            key,
            WriteSlot {
                owner: conn,
                refs: 1,
                dest: dest.to_path_buf(),
                session,
            },
        );
        Ok(meta)
    }

    fn owned_session(
        &self,
        conn: u64,
        key: &WriteKey,
    ) -> Result<Arc<Mutex<WriteSession>>, StatusCode> {
        let writes = lock(&self.writes);
        match writes.get(key) {
            Some(slot) if slot.owner == conn => Ok(Arc::clone(&slot.session)),
            Some(_) => Err(StatusCode::Busy),
            None => Err(StatusCode::NotFound),
        }
    }

    fn session_arc(&self, key: &WriteKey) -> Option<Arc<Mutex<WriteSession>>> {
        lock(&self.writes)
            .get(key)
            .map(|slot| Arc::clone(&slot.session))
    }

    fn session_meta(&self, key: &WriteKey) -> Option<FileMeta> {
        let session = self.session_arc(key)?;
        let guard = lock(&session);
        meta_from_session(&guard).ok()
    }
}

impl WriteSession {
    fn discard(&mut self) {
        drop(self.file.take());
        if let Err(err) = fs::remove_file(&self.temp) {
            if err.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(path = %self.temp.display(), error = %err, "failed to remove staging file");
            }
        }
    }

    fn finish_replace(&mut self, dest: &Path) -> Result<FileMeta, StatusCode> {
        if let Some(file) = self.file.take() {
            file.sync_all().map_err(map_io)?;
            drop(file);
        }
        if let Err(err) = move_replace(&self.temp, dest) {
            tracing::error!(
                temp = %self.temp.display(),
                dest = %dest.display(),
                error = %err,
                "atomic replace failed; staging file left in place"
            );
            return Err(err);
        }
        let meta = fs::symlink_metadata(dest).map_err(map_io)?;
        Ok(meta_from_metadata(&meta, false))
    }
}

fn write_key(volume_id: &str, rel: &str) -> Result<WriteKey, StatusCode> {
    let parts = validate_rel_path(rel).map_err(|_| StatusCode::InvalidPath)?;
    Ok(WriteKey {
        volume_id: volume_id.to_string(),
        path_key: parts.join("/").to_lowercase(),
    })
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn charge(traffic: &AtomicU64, limit: u64, bytes: u64) -> Result<(), StatusCode> {
    loop {
        let current = traffic.load(Ordering::Relaxed);
        let next = current.saturating_add(bytes);
        if next > limit {
            return Err(StatusCode::Quota);
        }
        if traffic
            .compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
        {
            return Ok(());
        }
    }
}

fn check_span(offset: u64, len: u64, max_file: u64) -> Result<(), StatusCode> {
    match offset.checked_add(len) {
        Some(end) if end <= max_file => Ok(()),
        _ => Err(StatusCode::TooLarge),
    }
}

fn read_file(file: &mut File, offset: u64, len: u32) -> Result<Vec<u8>, StatusCode> {
    file.seek(SeekFrom::Start(offset)).map_err(map_io)?;
    let mut buf = vec![0u8; len as usize];
    let n = file.read(&mut buf).map_err(map_io)?;
    buf.truncate(n);
    Ok(buf)
}

fn meta_from_session(session: &WriteSession) -> Result<FileMeta, StatusCode> {
    let file = session.file.as_ref().ok_or(StatusCode::Io)?;
    let meta = file.metadata().map_err(map_io)?;
    Ok(meta_from_metadata(&meta, false))
}

fn meta_from_metadata(meta: &std::fs::Metadata, is_dir: bool) -> FileMeta {
    FileMeta {
        size: if is_dir { 0 } else { meta.len() },
        is_dir,
        read_only: meta.file_attributes() & 1 != 0,
        ctime: system_time_to_filetime(meta.created().unwrap_or(SystemTime::UNIX_EPOCH)),
        atime: system_time_to_filetime(meta.accessed().unwrap_or(SystemTime::UNIX_EPOCH)),
        mtime: system_time_to_filetime(meta.modified().unwrap_or(SystemTime::UNIX_EPOCH)),
    }
}

fn map_path(err: PathError) -> StatusCode {
    match err {
        PathError::Invalid | PathError::Outside => StatusCode::InvalidPath,
        PathError::NotFound => StatusCode::NotFound,
        PathError::ParentNotFound => StatusCode::ParentNotFound,
        PathError::NotADirectory => StatusCode::NotADirectory,
        PathError::Reparse => StatusCode::Reparse,
        PathError::Io => StatusCode::Io,
    }
}

fn map_io(err: std::io::Error) -> StatusCode {
    tracing::debug!(error = %err, "filesystem error");
    match err.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NotFound,
        std::io::ErrorKind::AlreadyExists => StatusCode::AlreadyExists,
        std::io::ErrorKind::PermissionDenied => StatusCode::AccessDenied,
        std::io::ErrorKind::IsADirectory => StatusCode::IsADirectory,
        std::io::ErrorKind::NotADirectory => StatusCode::NotADirectory,
        std::io::ErrorKind::DirectoryNotEmpty => StatusCode::NotEmpty,
        _ => match err.raw_os_error() {
            Some(145) => StatusCode::NotEmpty,
            Some(183) => StatusCode::AlreadyExists,
            Some(5) => StatusCode::AccessDenied,
            Some(32) | Some(33) => StatusCode::Busy,
            _ => StatusCode::Io,
        },
    }
}

fn is_staging_name(name: &str) -> bool {
    name.starts_with(".diskmap-") && name.ends_with(".tmp")
}

fn create_staging(path: &Path) -> Result<File, StatusCode> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(map_io)?;
    hide_staging(path);
    Ok(file)
}

fn hide_staging(path: &Path) {
    let wide = wide_path(path);
    let attrs = FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_TEMPORARY;
    let result = unsafe { SetFileAttributesW(PCWSTR(wide.as_ptr()), attrs) };
    if let Err(err) = result {
        tracing::debug!(path = %path.display(), error = %err, "could not hide staging file");
    }
}

fn move_replace(from: &Path, to: &Path) -> Result<(), StatusCode> {
    let from_w = wide_path(from);
    let to_w = wide_path(to);
    unsafe {
        MoveFileExW(
            PCWSTR(from_w.as_ptr()),
            PCWSTR(to_w.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    }
    .map_err(|err| {
        tracing::debug!(error = %err, "MoveFileEx failed");
        map_io(std::io::Error::other(err.to_string()))
    })
}

fn wide_path(path: &Path) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|err| err.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    fn scratch() -> (tempfile_dir::Guard, Store) {
        let dir = tempfile_dir::Guard::new();
        fs::create_dir_all(dir.path.join("sub")).unwrap();
        let volume = Volume {
            id: "vol1".into(),
            letter: 'T',
            label: "test".into(),
            fs_type: "NTFS".into(),
            total_bytes: 1 << 30,
            free_bytes: 1 << 29,
            kind: VolumeKind::Fixed,
            root: dir.path.clone(),
            read_only: false,
        };
        let store = Store::with_volumes(Limits::relaxed_for_tests(), vec![volume]);
        (dir, store)
    }

    #[test]
    fn write_is_invisible_until_commit_and_abort_removes_it() {
        let (dir, store) = scratch();
        let traffic = AtomicU64::new(0);
        let conn = store.alloc_conn();
        store
            .handle(
                conn,
                &traffic,
                Request::Create {
                    volume_id: "vol1".into(),
                    path: "sub/note.txt".into(),
                    directory: false,
                },
            )
            .unwrap();
        store
            .handle(
                conn,
                &traffic,
                Request::Write {
                    volume_id: "vol1".into(),
                    path: "sub/note.txt".into(),
                    offset: 0,
                    data: b"hello".to_vec(),
                },
            )
            .unwrap();
        assert!(!dir.path.join("sub").join("note.txt").exists());
        let listed = store
            .handle(
                conn,
                &traffic,
                Request::List {
                    volume_id: "vol1".into(),
                    path: "sub".into(),
                },
            )
            .unwrap();
        match listed {
            ResponseBody::Entries(entries) => {
                assert!(entries
                    .iter()
                    .any(|e| e.name == "note.txt" && e.meta.size == 5));
            }
            other => panic!("unexpected {other:?}"),
        }
        store
            .handle(
                conn,
                &traffic,
                Request::Commit {
                    volume_id: "vol1".into(),
                    path: "sub/note.txt".into(),
                },
            )
            .unwrap();
        assert_eq!(
            fs::read(dir.path.join("sub").join("note.txt")).unwrap(),
            b"hello"
        );
        assert!(fs::read_dir(dir.path.join("sub"))
            .unwrap()
            .all(|e| !is_staging_name(&e.unwrap().file_name().to_string_lossy())));

        store
            .handle(
                conn,
                &traffic,
                Request::BeginWrite {
                    volume_id: "vol1".into(),
                    path: "gone.txt".into(),
                    mode: WriteMode::Overwrite,
                },
            )
            .unwrap();
        store
            .handle(
                conn,
                &traffic,
                Request::Abort {
                    volume_id: "vol1".into(),
                    path: "gone.txt".into(),
                },
            )
            .unwrap();
        assert!(!dir.path.join("gone.txt").exists());
    }

    #[test]
    fn traversal_readonly_quota_and_rename() {
        let (dir, store) = scratch();
        fs::write(dir.path.join("keep.txt"), b"data").unwrap();
        let outside = dir.path.parent().unwrap().join("diskmap-outside-secret");
        let _ = fs::remove_file(&outside);
        fs::write(&outside, b"secret").unwrap();

        let traffic = AtomicU64::new(0);
        let conn = store.alloc_conn();
        for path in [
            "../diskmap-outside-secret",
            "C:/Windows",
            "//server/share",
            "foo/../../x",
            "CON",
            "sub/nul.txt",
        ] {
            let err = store
                .handle(
                    conn,
                    &traffic,
                    Request::Stat {
                        volume_id: "vol1".into(),
                        path: path.into(),
                    },
                )
                .unwrap_err();
            assert_eq!(err, StatusCode::InvalidPath, "{path}");
        }

        let ro = Store::with_volumes(
            Limits {
                read_only: true,
                ..Limits::relaxed_for_tests()
            },
            store.volumes(),
        );
        let err = ro
            .handle(
                conn,
                &traffic,
                Request::Create {
                    volume_id: "vol1".into(),
                    path: "nope.txt".into(),
                    directory: false,
                },
            )
            .unwrap_err();
        assert_eq!(err, StatusCode::ReadOnly);

        let tiny = Store::with_volumes(
            Limits {
                max_session_bytes: 1 << 20,
                max_file_bytes: 8,
                ..Limits::relaxed_for_tests()
            },
            store.volumes(),
        );
        tiny.handle(
            conn,
            &traffic,
            Request::Create {
                volume_id: "vol1".into(),
                path: "q.txt".into(),
                directory: false,
            },
        )
        .unwrap();
        let err = tiny
            .handle(
                conn,
                &AtomicU64::new(0),
                Request::Write {
                    volume_id: "vol1".into(),
                    path: "q.txt".into(),
                    offset: 0,
                    data: b"0123456789".to_vec(),
                },
            )
            .unwrap_err();
        assert_eq!(err, StatusCode::TooLarge);
        let capped = Store::with_volumes(
            Limits {
                max_session_bytes: 4,
                ..Limits::relaxed_for_tests()
            },
            store.volumes(),
        );
        let err = capped
            .handle(
                conn,
                &AtomicU64::new(0),
                Request::Read {
                    volume_id: "vol1".into(),
                    path: "renamed.txt".into(),
                    offset: 0,
                    len: 5,
                },
            )
            .unwrap_err();
        assert_eq!(err, StatusCode::Quota);

        store
            .handle(
                conn,
                &traffic,
                Request::Rename {
                    volume_id: "vol1".into(),
                    path: "keep.txt".into(),
                    new_volume_id: "other".into(),
                    new_path: "x.txt".into(),
                    replace: false,
                },
            )
            .unwrap_err();
        store
            .handle(
                conn,
                &traffic,
                Request::Rename {
                    volume_id: "vol1".into(),
                    path: "keep.txt".into(),
                    new_volume_id: "vol1".into(),
                    new_path: "renamed.txt".into(),
                    replace: false,
                },
            )
            .unwrap();
        assert!(dir.path.join("renamed.txt").exists());

        let _ = fs::remove_file(&outside);
    }

    #[test]
    fn read_roundtrip_after_commit() {
        let (_dir, store) = scratch();
        let traffic = AtomicU64::new(0);
        let conn = store.alloc_conn();
        store
            .handle(
                conn,
                &traffic,
                Request::Create {
                    volume_id: "vol1".into(),
                    path: "bin.dat".into(),
                    directory: false,
                },
            )
            .unwrap();
        store
            .handle(
                conn,
                &traffic,
                Request::Write {
                    volume_id: "vol1".into(),
                    path: "bin.dat".into(),
                    offset: 0,
                    data: b"abcdef".to_vec(),
                },
            )
            .unwrap();
        store
            .handle(
                conn,
                &traffic,
                Request::Commit {
                    volume_id: "vol1".into(),
                    path: "bin.dat".into(),
                },
            )
            .unwrap();
        match store
            .handle(
                conn,
                &traffic,
                Request::Read {
                    volume_id: "vol1".into(),
                    path: "bin.dat".into(),
                    offset: 2,
                    len: 3,
                },
            )
            .unwrap()
        {
            ResponseBody::Data(data) => assert_eq!(data, b"cde"),
            other => panic!("{other:?}"),
        }
    }
}

#[cfg(test)]
mod tempfile_dir {
    use std::path::{Path, PathBuf};
    use std::time::{SystemTime, UNIX_EPOCH};

    pub struct Guard {
        pub path: PathBuf,
    }

    impl Guard {
        pub fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path =
                std::env::temp_dir().join(format!("diskmap-store-{}-{nonce}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    impl std::ops::Deref for Guard {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.path
        }
    }
}
