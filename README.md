<p align="center">
  <img src="apps/yonderdisk/src-tauri/icons/128x128@2x.png" width="72" height="72" alt="YonderDisk">
</p>

<h1 align="center">YonderDisk</h1>

<p align="center">彼盘</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md">简体中文</a>
</p>

<p align="center">
  <a href="https://github.com/ehnap/yonderdisk/releases/latest">
    <img src="https://img.shields.io/github/v/release/ehnap/yonderdisk?style=flat" alt="GitHub release">
  </a>
  <a href="https://github.com/ehnap/yonderdisk/actions/workflows/build.yml">
    <img src="https://github.com/ehnap/yonderdisk/actions/workflows/build.yml/badge.svg" alt="Build">
  </a>
  <a href="LICENSE">
    <img src="https://img.shields.io/badge/license-GPL--3.0-3DA639?style=flat" alt="GPL-3.0">
  </a>
  <img src="https://img.shields.io/badge/platform-Windows-0078D4?style=flat&logo=windows&logoColor=white" alt="Windows">
  <img src="https://img.shields.io/badge/Rust-2021-DEA584?style=flat&logo=rust&logoColor=white" alt="Rust">
  <a href="https://winfsp.dev/rel/">
    <img src="https://img.shields.io/badge/WinFsp-2.1-E07A2F?style=flat" alt="WinFsp 2.1">
  </a>
  <img src="https://img.shields.io/badge/transport-TCP%20%7C%20QUIC-555?style=flat" alt="TCP and QUIC">
</p>

<p align="center">Show one Windows PC's disks as local disks on another PC on the same LAN.</p>

<p align="center">
  <a href="https://github.com/ehnap/yonderdisk/releases/latest">Download</a> ·
  <a href="https://ehnap.github.io/yonderdisk/">Landing page</a>
</p>

YonderDisk lets two Windows computers share disks on a LAN. One PC provides the disks. The other mounts them. File Explorer shows drive letters under This PC, not a network location. The mount uses WinFsp's local disk device, so Disk Management does not gain a new physical disk.

- **Local disk:** Mounts use `WinFsp.Disk`. `VolumeParams` leaves the UNC prefix empty, so This PC shows a local disk rather than a network drive.
- **Two roles:** Provide Disk lists this PC's fixed disks and USB drives, then connects out. Display Disk listens, checks the shared key, and mounts the other PC's disks.
- **Window and CLI:** Everyday use is the YonderDisk window. `diskmap-client` and `diskmap-server` do the same work.
- **Shared key:** Both sides use the same key. Startup refuses to run without one, so disks are not exposed by accident.
- **TCP and QUIC:** TCP is available by default. QUIC can use the same port. The QUIC certificate is generated again on every start.
- **Path checks:** Remote paths cannot carry a drive letter, a UNC prefix, or `..`, and they cannot walk through a junction or symlink.

WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos  
https://github.com/winfsp/winfsp

## Download

Get the current Windows build from [GitHub Releases](https://github.com/ehnap/yonderdisk/releases/latest).

| File | Use |
| --- | --- |
| `YonderDisk-<version>-windows-x64-setup.exe` | Window installer. Most people want this |
| `YonderDisk-<version>-windows-x64.exe` | Window program without installing |
| `YonderDisk-cli-<version>-windows-x64.zip` | `diskmap-client.exe` and `diskmap-server.exe` |
| `SHA256SUMS.txt` | SHA-256 of the files above |

These builds are unsigned. Windows SmartScreen may ask before they run.

To check a download, compare its SHA-256 with `SHA256SUMS.txt`:

```text
Get-FileHash .\YonderDisk-0.1.1-windows-x64-setup.exe -Algorithm SHA256
```

Replace the file name with the file you downloaded. Building from source is optional.

## Getting started

### Requirements

- Windows x64
- Install [WinFsp 2.1](https://winfsp.dev/rel/) on the Display Disk PC. The Provide Disk PC does not need it
- Display Disk usually needs Administrator. If elevation is missing, the mount fails with an explanation and does not leave a broken drive letter
- Both PCs on the same LAN. This version's TCP has **no TLS**, so use it only on a trusted LAN
- The window needs WebView2. Windows 11 includes it. If it is missing, YonderDisk asks before downloading the installer from Microsoft

### Window

Install YonderDisk, or run the portable `YonderDisk-<version>-windows-x64.exe`. Open it on both PCs and pick a side on each.

<p align="center">
  <img src="docs/screenshots/role.png" width="720" alt="YonderDisk role selection: Provide Disk or Display Disk">
</p>

<p align="center">
  <img src="docs/screenshots/display.png" width="720" alt="Display Disk overview with LAN addresses hidden">
</p>

<p align="center">
  <img src="docs/screenshots/provide.png" width="720" alt="Provide Disk overview before connecting">
</p>

<p align="center">
  <img src="docs/screenshots/display-settings.png" width="720" alt="Display Disk settings for protocol, port, and timeout">
</p>

The window UI is in Chinese. The Display Disk screenshot shows the page before elevation, with LAN addresses hidden.

1. Display Disk: confirm WinFsp is installed and open the app as Administrator. Click Start listening. The window shows the LAN address, port, and shared key.
2. Send the address and shared key to the Provide Disk PC.
3. Provide Disk: enter the other PC's address and the shared key, then click Connect.
4. On Display Disk, File Explorer → This PC shows local disks. By default each remote volume gets its own letter, with labels such as `YonderDisk-C` and `YonderDisk-D`.
5. When finished, click Stop and unmount on Display Disk, or Disconnect on Provide Disk.

<p align="center">
  <img src="docs/screenshots/this-pc.png" width="720" alt="This PC showing local disks plus mapped YonderDisk-D and YonderDisk-C">
</p>

In this screenshot, `YonderDisk-D (Y:)` and `YonderDisk-C (Z:)` are the mapped disks. They appear under This PC as local disks. The other letters are this PC's own drives.

The window defaults to port **18765**. Display Disk needs inbound TCP 18765 in the firewall, and inbound UDP 18765 when using QUIC. YonderDisk does not add firewall rules.

Display Disk generates the shared key. Settings can remember the role, address, port, and key. Those values stay on this PC.

Interface notes are in [docs/ui.md](docs/ui.md).

### Command line

Download `YonderDisk-cli-<version>-windows-x64.zip` and extract `diskmap-client.exe` and `diskmap-server.exe`.

On the Display Disk PC, from an Administrator terminal:

```text
diskmap-server.exe --bind 0.0.0.0:18765 --token <shared-key>
```

It prints the listen address and this PC's IPv4 addresses. Then on the Provide Disk PC:

```text
diskmap-client.exe --host 192.168.1.20:18765 --token <shared-key>
```

Replace `192.168.1.20` with the address printed on the other PC. Provide Disk prints the volumes it found, then connects. Fixed disks and USB drives are included. Empty optical drives, volumes without a letter, and network drives are skipped. If the key is wrong, Display Disk does not mount and keeps waiting for the next connection.

For QUIC (UDP on the same port), Display Disk prints a freshly generated certificate fingerprint at startup. Provide Disk adds `--transport quic`. Without `--cert-hash`, the client accepts that temporary certificate and still relies on the shared key. To pin the certificate, pass the printed SHA-256:

```text
diskmap-client.exe --host 192.168.1.20:18765 --token <shared-key> --transport quic --cert-hash <sha256>
```

The certificate and private key live only in Display Disk's process memory. A restart creates a new pair.

A successful mount looks like:

```text
Mounted YonderDisk at Z: (WinFsp.Disk, local disk, read-write)
  Z:\C\  NTFS  fixed  Windows
  Z:\D\  NTFS  fixed  Data
```

`Z:` is a free letter on Display Disk, searched from the end of the alphabet (Z, Y, X…). The other PC's `C:` is not mounted as this PC's `C:`. You can also choose a letter:

```text
diskmap-server.exe --bind 0.0.0.0:18765 --token <shared-key> --letter X
```

The CLI defaults to one letter, with each remote volume as a folder. One letter per remote volume:

```text
diskmap-server.exe --bind 0.0.0.0:18765 --token <shared-key> --mode per-volume
```

The window defaults to one letter per volume. If there are not enough free letters, it reports an error and does not leave a partial mount. Labels look like `YonderDisk-C` and `YonderDisk-D`. One-letter mode uses the label `YonderDisk`.

Read-only:

```text
diskmap-client.exe --host 192.168.1.20:18765 --token <shared-key> --read-only
diskmap-server.exe --bind 0.0.0.0:18765 --token <shared-key> --read-only
```

Optional flags:

| Flag | Default | Meaning |
| --- | --- | --- |
| client `--chunk-size` | 1MiB | Read/write chunk, 64KiB–4MiB |
| client `--max-file-bytes` | 8GiB | Per-file cap |
| client `--max-session-bytes` | 64GiB | Combined read+write cap on one connection |
| server `--rpc-timeout-secs` | 120 | Timeout for one RPC |
| server `--listen` | `both` | `both`, `tcp`, or `quic`. `tcp` does not take UDP; `quic` does not take TCP |
| client `--transport` | `tcp` | `tcp` or `quic`. QUIC uses UDP on the server listen port |
| client `--cert-hash` | do not pin | QUIC certificate SHA-256, 64 hex characters. Only used with `--transport quic` |
| `--verbose` | off | Debug logs. `RUST_LOG` overrides this |

CLI `--token` is the same shared key as in the window.

## Build from source

Building from source needs:

- Rust stable (edition 2021), target `x86_64-pc-windows-msvc`
- Node.js and npm to build the window
- The build does not require WinFsp or libclang. `third_party/winfsp-sys` uses pregenerated WinFsp 2.1 bindings and import libraries, and delay-loads the DLL. Running Display Disk still needs `winfsp-x64.dll`

Window:

```text
cd apps\yonderdisk
npm install
npm run tauri dev
```

Release window build:

```text
npm run tauri build
```

Command line, from the repository root:

```text
cargo build --release
```

Outputs:

```text
target\release\diskmap-client.exe
target\release\diskmap-server.exe
target\release\yonderdisk.exe
```

## Development

```text
cargo build --release
cargo test
```

`cargo test` covers protocol encoding and path checks. It does not mount WinFsp. Path and read/write tests use a temporary directory and do not change the system disk.

GitHub Actions builds Windows on pushes to `main` and on pull requests. A `v*` tag that matches the app version publishes a GitHub Release.

## Protocol

One connection carries every call. A `read` does not open a new connection. The connection is TCP, or one bidirectional stream on QUIC. The frame format is the same (little-endian):

```text
u32 payload_length
payload:
  u32 request_id
  u16 opcode
  u16 status          0 on requests
  body                empty when status != Ok
```

`diskmap-server` listens on TCP and QUIC by default. `--listen tcp` or `--listen quic` keeps only one. `diskmap-client` connects and sends `hello` (version, shared key, chunk size, and transfer caps). A wrong key closes that connection and does not mount. After that, file requests still come from Display Disk. Quinn handles QUIC loss recovery. Display Disk generates a self-signed certificate on every start and prints the SHA-256 on the `QUIC certificate SHA-256:` line. Strings are a `u32` byte length plus UTF-8. Opcodes: `hello`, `list_volumes`, `list`, `stat`, `read`, `write`, `create`, `delete`, `rename`, `set_size`, `commit`, `abort`, `begin_write`, `ping`, `flush`.

File operations send only `volume_id` plus a relative path. Relative paths use `/` and are turned into Win32 paths on Provide Disk. `list_volumes` also returns a one-character drive letter used only as the folder name on Display Disk (`Z:\C`). That letter is never joined into a remote path.

Writes first land in a hidden staging file `.diskmap-<conn>-<n>.tmp` in the same directory, then `MoveFileEx` replaces the destination on close. A dropped connection or exit deletes uncommitted staging files, so Provide Disk does not keep a half-written file.

## Path rules

These are rejected, and covered by tests:

- Absolute paths, drive letters (`C:`), UNC (`\\server\share`, `//server/share`)
- `..`, `.`, empty segments, backslashes
- Illegal Windows characters, and a trailing space or dot
- Reserved device names: `CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`, `LPT1`–`LPT9` (including forms such as `CON.txt`)
- Paths that resolve outside that volume root
- Junctions, symlinks, and other reparse points. The call returns an error and does not follow the link, so a link cannot escape to another volume

## Hot-plug

Provide Disk re-lists volumes every 5 seconds and logs volumes that appear or disappear. Already mounted disks are not added or removed automatically. After plugging in a USB drive, stop and start Display Disk again.

## Exit

Stop Display Disk, close the window or console, or disconnect Provide Disk. Display Disk unmounts **every** letter from this session. If a letter is still present after unmount, it reports an error instead of leaving it silently.

## Limits

- The letter exists for File Explorer and Win32 file APIs. It cannot be formatted, it has no sector access, and Disk Management does not show a physical disk
- Drive letters on Display Disk will not match Provide Disk
- Fine for browsing and copying files. Not meant for installing or running large games from the mapped disk
- Trusted LAN only. TCP has no TLS and there is no account system
- By default Provide Disk shares every fixed disk and USB drive it lists. Mind the files on those disks
- One directory listing must fit in a 16MB protocol frame. Very large directories return an error
- Directory listings skip reparse points and this process's `.diskmap-*.tmp` staging files
- The window only offers LAN addresses to the other PC. This version does not do UPnP, and it does not use the router public address as the default connect address

## Common errors

| What you see | Meaning |
| --- | --- |
| `WinFsp failed to load` / `WinFsp 未能加载` / 「这台电脑还没有 WinFsp」 | Display Disk does not have WinFsp 2.1, or the DLL is not on the search path. Install it and reopen |
| `not elevated` / `Administrator` / 「需要管理员才能挂成本地盘」 | The process is not elevated, so `WinFsp.Disk` cannot mount |
| `shared token was rejected` / `共享密钥错误` / 「共享密钥不一致」 | The two keys do not match. This connection is refused, Display Disk does not mount, and it keeps waiting |
| `Drive X: is already in use` | The letter is taken. Pick another letter, or leave it unset so it searches from Z: |
| `peer disconnected` / `closed the connection` / 「对方已断开」 | The other side exited or the network dropped. Display Disk unmounts |
| `fingerprint mismatch` / 「证书指纹不一致」 | The entered fingerprint does not match Display Disk's SHA-256 for this start. A restart changes the certificate |
| QUIC fails, TCP works | UDP is not allowed on Display Disk, or Provide Disk did not choose QUIC |
| Letter still present after unmount | File Explorer still has that disk open. Close the window and check again |

## Check on two PCs

These steps need two Windows machines. Display Disk must have WinFsp 2.1. Two Administrator terminals on one PC can check the protocol, but not File Explorer on the other computer.

1. Both PCs can run the YonderDisk window, or have `diskmap-client.exe` and `diskmap-server.exe`
2. Display Disk: open the window as Administrator and start listening, or run `diskmap-server.exe --bind 0.0.0.0:18765 --token <shared-key>`, and confirm a listen address is shown
3. Allow TCP 18765 on Display Disk's firewall; allow UDP 18765 as well for QUIC
4. Provide Disk: enter the other address and the same shared key, connect, and confirm at least one volume is listed (`C:` alone is enough)
5. On Display Disk, open File Explorer → This PC. A new **local disk** should appear, not a network drive. There is no UNC path
6. Open that letter. If Provide Disk also has `D:`, per-volume mode should show another disk; one-letter mode should show `D` under the same letter
7. Open a text file on the mapped disk and confirm the contents
8. Copy a file from the mapped disk to Display Disk's desktop
9. Copy a small file from Display Disk's desktop onto the mapped disk. On Provide Disk, confirm the file appears in the matching folder, not as `.diskmap-*.tmp`
10. Stop and unmount. The letter should disappear from This PC. If it remains, an error is printed
11. Connect again from Provide Disk with the wrong shared key: the connection is refused, Display Disk shows no new letter, and it keeps waiting
12. Start Display Disk on a PC without WinFsp, then connect from Provide Disk with the correct key: it should print the WinFsp install message and not mount

`cargo test` covers path checks, a wrong key, and the exit message when WinFsp is missing. File Explorer behavior after a mount has to be checked on a machine with WinFsp, using the steps above.

## License

YonderDisk is released under the GNU General Public License v3.0. See [LICENSE](LICENSE).

Display Disk links WinFsp and the GPL-3.0 WinFsp Rust bindings. `third_party/winfsp-sys` is a trimmed copy of crates.io `winfsp-sys`, also GPL-3.0.
