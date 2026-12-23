//! Mount lifecycle. The prefix on `VolumeParams` stays empty, which selects
//! `WinFsp.Disk` (a local disk) rather than `WinFsp.Net`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use diskmap_protocol::system_time_to_filetime;
use windows::core::BOOL;
use windows::Win32::Storage::FileSystem::GetLogicalDrives;
use windows::Win32::System::Console::SetConsoleCtrlHandler;
use windows::Win32::UI::Shell::IsUserAnAdmin;
use winfsp::host::{FileSystemHost, FineGuard, VolumeParams};

use crate::fs::DiskFs;

static MOUNTS: OnceLock<Mutex<MountState>> = OnceLock::new();
static UNMOUNTED: AtomicBool = AtomicBool::new(false);
static SHUTDOWN: Mutex<Option<tokio::sync::watch::Sender<bool>>> = Mutex::new(None);

struct MountState {
    hosts: Vec<FileSystemHost<DiskFs>>,
    letters: Vec<char>,
}

pub struct MountPlan {
    pub letter: char,
    pub fs: DiskFs,
    pub read_only: bool,
}

pub fn install_shutdown(sender: tokio::sync::watch::Sender<bool>) {
    let mut guard = SHUTDOWN.lock().unwrap_or_else(|err| err.into_inner());
    *guard = Some(sender);
}

pub fn install_console_handler() {
    unsafe {
        if let Err(err) = SetConsoleCtrlHandler(Some(console_ctrl), true) {
            tracing::warn!(error = %err, "SetConsoleCtrlHandler failed; Ctrl+C still stops the process via the runtime");
        }
    }
}

unsafe extern "system" fn console_ctrl(ctrl: u32) -> BOOL {
    let sender = SHUTDOWN
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    if let Some(sender) = sender {
        let _ = sender.send(true);
    }
    // Closing the console, logging off, or shutting down can kill the process
    // before the async task runs. Unmount on this thread in those cases.
    if matches!(ctrl, 2 | 5 | 6) {
        unmount_now();
    }
    BOOL(1)
}

pub fn is_elevated() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

pub fn free_drive_letters() -> Vec<char> {
    let mask = unsafe { GetLogicalDrives() };
    let mut letters = Vec::new();
    for index in (0..26u32).rev() {
        if mask & (1 << index) == 0 {
            letters.push((b'A' + index as u8) as char);
        }
    }
    letters
}

pub fn drive_in_use(letter: char) -> bool {
    let letter = letter.to_ascii_uppercase();
    if !letter.is_ascii_alphabetic() {
        return true;
    }
    let mask = unsafe { GetLogicalDrives() };
    let bit = 1u32 << (letter as u8 - b'A');
    mask & bit != 0
}

/// Highest free letters, optionally capped by `--letter`.
pub fn allocate_letters(count: usize, start: Option<char>) -> Result<Vec<char>, String> {
    if count == 0 {
        return Err("no volumes to mount".into());
    }
    let mut free = free_drive_letters();
    if let Some(start) = start {
        let start = start.to_ascii_uppercase();
        if !free.contains(&start) {
            return Err(letter_busy(start));
        }
        free.retain(|letter| *letter <= start);
    }
    if free.len() < count {
        return Err(format!(
            "Not enough free drive letters: need {count}, have {}. No drives were mounted.\n\
             Free a drive letter or mount with the default tree mode (one letter, volumes as folders).",
            free.len()
        ));
    }
    Ok(free.into_iter().take(count).collect())
}

pub fn mount_plans(plans: Vec<MountPlan>) -> Result<Vec<char>, String> {
    let mut hosts = Vec::new();
    let mut letters = Vec::new();
    for plan in plans {
        let letter = plan.letter.to_ascii_uppercase();
        if drive_in_use(letter) {
            rollback(&mut hosts, &letters);
            return Err(letter_busy(letter));
        }
        let params = volume_params(plan.read_only);
        let mut host: FileSystemHost<DiskFs, FineGuard> = FileSystemHost::new(params, plan.fs)
            .map_err(|err| {
                rollback(&mut hosts, &letters);
                mount_failure(letter, &err)
            })?;
        let point = format!("{letter}:");
        if let Err(err) = host.mount(&point) {
            host.unmount();
            rollback(&mut hosts, &letters);
            return Err(mount_failure(letter, &err));
        }
        if let Err(err) = host.start() {
            host.stop();
            host.unmount();
            rollback(&mut hosts, &letters);
            return Err(mount_failure(letter, &err));
        }
        letters.push(letter);
        hosts.push(host);
    }
    let state = MOUNTS.get_or_init(|| {
        Mutex::new(MountState {
            hosts: Vec::new(),
            letters: Vec::new(),
        })
    });
    let mut guard = state.lock().unwrap_or_else(|err| err.into_inner());
    guard.hosts = hosts;
    guard.letters = letters.clone();
    Ok(letters)
}

/// Unmount every drive this process mounted. Safe to call again after a later
/// mount: the once-per-call guard only collapses overlapping calls.
pub fn unmount_now() -> Vec<char> {
    if UNMOUNTED.swap(true, Ordering::SeqCst) {
        return Vec::new();
    }
    let leftovers = unmount_mounted();
    UNMOUNTED.store(false, Ordering::SeqCst);
    leftovers
}

fn unmount_mounted() -> Vec<char> {
    let Some(state) = MOUNTS.get() else {
        return Vec::new();
    };
    let (mut hosts, letters) = {
        let mut guard = state.lock().unwrap_or_else(|err| err.into_inner());
        (
            std::mem::take(&mut guard.hosts),
            std::mem::take(&mut guard.letters),
        )
    };
    for host in hosts.iter_mut().rev() {
        host.stop();
        host.unmount();
    }
    drop(hosts);
    if letters.is_empty() {
        return Vec::new();
    }
    std::thread::sleep(Duration::from_millis(300));
    let mask = unsafe { GetLogicalDrives() };
    let mut leftovers = Vec::new();
    for letter in letters {
        let bit = 1u32 << (letter as u8 - b'A');
        if mask & bit != 0 {
            eprintln!(
                "ERROR: drive {letter}: is still present after unmount. Close Explorer windows on that drive and remove it from Disk Management if it remains."
            );
            tracing::error!(%letter, "drive letter still present after unmount");
            leftovers.push(letter);
        } else {
            println!("Unmounted {letter}:");
            tracing::info!(%letter, "unmounted");
        }
    }
    leftovers
}

fn rollback(hosts: &mut Vec<FileSystemHost<DiskFs>>, letters: &[char]) {
    for host in hosts.iter_mut().rev() {
        host.stop();
        host.unmount();
    }
    hosts.clear();
    if letters.is_empty() {
        return;
    }
    std::thread::sleep(Duration::from_millis(200));
    let mask = unsafe { GetLogicalDrives() };
    for letter in letters {
        let bit = 1u32 << (*letter as u8 - b'A');
        if mask & bit != 0 {
            eprintln!(
                "ERROR: rolled back {letter}: but the drive letter is still present. Close Explorer windows on it."
            );
            tracing::error!(%letter, "drive letter still present after rollback");
        }
    }
}

fn volume_params(read_only: bool) -> VolumeParams {
    let mut params = VolumeParams::new();
    // Leave Prefix unset. An empty prefix mounts WinFsp.Disk, a local disk.
    // A UNC prefix would mount WinFsp.Net. 彼盘要的是本地磁盘。
    params
        .filesystem_name("DISKMAP")
        .sector_size(512)
        .sectors_per_allocation_unit(8)
        .max_component_length(255)
        .volume_serial_number(0x444D_4150)
        .volume_creation_time(system_time_to_filetime(SystemTime::now()))
        .file_info_timeout(0)
        .dir_info_timeout(0)
        .volume_info_timeout(1000)
        .irp_timeout(180_000)
        .case_sensitive_search(false)
        .case_preserved_names(true)
        .unicode_on_disk(true)
        .persistent_acls(false)
        .read_only_volume(read_only);
    params
}

fn letter_busy(letter: char) -> String {
    format!(
        "Drive {letter}: is already in use. Pick another with --letter, or omit --letter to take the highest free letter (Z:, Y:, ...)."
    )
}

fn mount_failure(letter: char, err: &impl std::fmt::Debug) -> String {
    format!(
        "Failed to mount {letter}: ({err:?}).\n\
         WinFsp.Disk needs WinFsp 2.1 and usually an Administrator prompt.\n\
         Install it from https://winfsp.dev/rel/ and start this program from an elevated terminal.\n\
         If {letter}: is already taken, choose another letter with --letter."
    )
}
