//! Enumerate fixed and removable drives. Network drives, unlettered volumes,
//! and empty optical drives are skipped.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use diskmap_protocol::VolumeKind;
use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
};

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_CDROM: u32 = 5;
const DRIVE_RAMDISK: u32 = 6;

use crate::Volume;

const FILE_READ_ONLY_VOLUME: u32 = 0x0008_0000;

pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

pub fn enumerate_volumes() -> Vec<Volume> {
    let mask = unsafe { GetLogicalDrives() };
    if mask == 0 {
        tracing::warn!("GetLogicalDrives returned no drives");
        return Vec::new();
    }

    let mut volumes = Vec::new();
    let mut used_ids = Vec::new();
    for index in 0..26u8 {
        if mask & (1u32 << index) == 0 {
            continue;
        }
        let letter = (b'A' + index) as char;
        match inspect_drive(letter, index, &mut used_ids) {
            Ok(Some(volume)) => volumes.push(volume),
            Ok(None) => {}
            Err(reason) => tracing::debug!(%letter, reason, "skipping volume"),
        }
    }
    volumes
}

fn inspect_drive(
    letter: char,
    index: u8,
    used_ids: &mut Vec<String>,
) -> Result<Option<Volume>, &'static str> {
    let root = format!("{letter}:\\");
    let root_w = wide(&root);
    let kind_raw = unsafe { GetDriveTypeW(PCWSTR(root_w.as_ptr())) };
    let (kind, cdrom) = if kind_raw == DRIVE_FIXED {
        (VolumeKind::Fixed, false)
    } else if kind_raw == DRIVE_REMOVABLE {
        (VolumeKind::Removable, false)
    } else if kind_raw == DRIVE_RAMDISK {
        (VolumeKind::Ram, false)
    } else if kind_raw == DRIVE_CDROM {
        (VolumeKind::Cdrom, true)
    } else {
        return Err("not a fixed, removable, or ready optical volume");
    };

    let mut free_avail = 0u64;
    let mut total = 0u64;
    let mut free_total = 0u64;
    let space = unsafe {
        GetDiskFreeSpaceExW(
            PCWSTR(root_w.as_ptr()),
            Some(&mut free_avail),
            Some(&mut total),
            Some(&mut free_total),
        )
    };
    if space.is_err() {
        return Err(if cdrom {
            "optical drive has no media"
        } else {
            "volume is unreachable"
        });
    }

    let mut label = [0u16; 128];
    let mut fs_name = [0u16; 64];
    let mut serial = 0u32;
    let mut flags = 0u32;
    let info = unsafe {
        GetVolumeInformationW(
            PCWSTR(root_w.as_ptr()),
            Some(&mut label),
            Some(&mut serial),
            None,
            Some(&mut flags),
            Some(&mut fs_name),
        )
    };
    if info.is_err() {
        return Err("GetVolumeInformation failed");
    }

    let mut id = if serial == 0 {
        format!("z{index:02x}")
    } else {
        format!("s{serial:08x}")
    };
    if used_ids.iter().any(|existing| existing == &id) {
        id = format!("{id}-{}", letter.to_ascii_lowercase());
    }
    used_ids.push(id.clone());

    Ok(Some(Volume {
        id,
        letter,
        label: wide_buf(&label),
        fs_type: {
            let name = wide_buf(&fs_name);
            if name.is_empty() {
                "UNKNOWN".into()
            } else {
                name
            }
        },
        total_bytes: total,
        free_bytes: free_total,
        kind,
        root: PathBuf::from(root),
        read_only: cdrom || flags & FILE_READ_ONLY_VOLUME != 0,
    }))
}

pub fn local_ipv4() -> Vec<String> {
    primary_ipv4()
        .into_iter()
        .filter(|ip| ip != "0.0.0.0" && !ip.starts_with("127."))
        .collect()
}

fn primary_ipv4() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    // UDP connect selects a route and does not transmit.
    socket.connect("192.0.2.1:9").ok()?;
    match socket.local_addr().ok()?.ip() {
        std::net::IpAddr::V4(ip) => Some(ip.to_string()),
        std::net::IpAddr::V6(_) => None,
    }
}

fn wide(text: &str) -> Vec<u16> {
    OsStr::new(text)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn wide_buf(buf: &[u16]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}
