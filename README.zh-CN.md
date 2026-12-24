<p align="center">
  <img src="apps/yonderdisk/src-tauri/icons/128x128@2x.png" width="72" height="72" alt="彼盘">
</p>

<h1 align="center">彼盘</h1>

<p align="center">YonderDisk</p>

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

<p align="center">把一台 Windows 电脑上的磁盘，显示成同一局域网里另一台电脑上的本地磁盘。</p>

<p align="center">
  <a href="https://github.com/ehnap/yonderdisk/releases/latest">下载</a> ·
  <a href="https://ehnap.github.io/yonderdisk/">宣传页</a>
</p>

彼盘让两台 Windows 电脑在局域网里共用磁盘。一台负责提供磁盘，一台负责把这些盘挂出来。资源管理器「此电脑」里看到的是盘符，不是网络位置。它走 WinFsp 的本地磁盘设备，磁盘管理器里不会出现一块新的物理盘。

- **本地磁盘：** 挂载使用 `WinFsp.Disk`。`VolumeParams` 不设置 UNC prefix，所以「此电脑」里显示为本地磁盘，而不是网络驱动器。
- **两个角色：** 提供磁盘列出本机固定盘和 U 盘，并主动连出去。显示磁盘负责监听、校验共享密钥，再把对方的盘挂上来。
- **窗口和命令行：** 日常使用打开彼盘窗口。`diskmap-client` 和 `diskmap-server` 做同一件事。
- **共享密钥：** 两边使用同一个密钥。没有密钥时拒绝启动，避免无意把整盘给出去。
- **TCP 和 QUIC：** 默认可走 TCP，也可走同一端口的 QUIC。QUIC 证书每次启动重新生成。
- **路径检查：** 远程路径不能带盘符、UNC、`..`，也不能穿过 junction 或符号链接。

WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos  
https://github.com/winfsp/winfsp

## 下载

当前 Windows 版本从 [GitHub Releases](https://github.com/ehnap/yonderdisk/releases/latest) 获取。

| 文件 | 用途 |
| --- | --- |
| `YonderDisk-<版本>-windows-x64-setup.exe` | 窗口安装包。大多数人用这个 |
| `YonderDisk-<版本>-windows-x64.exe` | 窗口单文件，不用安装 |
| `YonderDisk-cli-<版本>-windows-x64.zip` | `diskmap-client.exe` 和 `diskmap-server.exe` |
| `SHA256SUMS.txt` | 以上文件的 SHA-256 |

这些构建没有代码签名。Windows SmartScreen 可能会在运行前询问。

核对下载文件时，把它的 SHA-256 和 `SHA256SUMS.txt` 对比：

```text
Get-FileHash .\YonderDisk-0.1.1-windows-x64-setup.exe -Algorithm SHA256
```

把文件名换成你实际下载的文件。从源码编译是可选的。

## 开始使用

### 环境

- Windows x64
- 显示磁盘这一侧安装 [WinFsp 2.1](https://winfsp.dev/rel/)。提供磁盘这一侧不用装
- 显示磁盘这一侧通常需要管理员权限。权限不够时挂载会失败并给出说明，不会留下一个坏盘符
- 两台机器在同一局域网。当前版本的 TCP **没有 TLS**，只适合可信局域网
- 窗口需要 WebView2。Windows 11 自带。缺少时，彼盘会询问是否从微软下载安装

### 窗口

安装彼盘，或直接运行便携版 `YonderDisk-<版本>-windows-x64.exe`。两台电脑各开一次，各选一边。

<p align="center">
  <img src="docs/screenshots/role.png" width="720" alt="彼盘选择角色：提供磁盘或显示磁盘">
</p>

<p align="center">
  <img src="docs/screenshots/display.png" width="720" alt="显示磁盘概览，局域网地址已隐藏">
</p>

<p align="center">
  <img src="docs/screenshots/provide.png" width="720" alt="提供磁盘概览，尚未连接">
</p>

<p align="center">
  <img src="docs/screenshots/display-settings.png" width="720" alt="显示磁盘设置：协议、端口和超时">
</p>

显示磁盘这张图是尚未提升权限时的页面，局域网地址已隐藏。

1. 显示磁盘：确认已安装 WinFsp，并以管理员身份打开。点「开始监听」。窗口会给出局域网地址、端口和共享密钥。
2. 把地址和共享密钥发给提供磁盘那台电脑。
3. 提供磁盘：填对方地址和共享密钥，点「连接」。
4. 显示磁盘的资源管理器「此电脑」里会出现本地磁盘。默认每个对方的卷各占一个盘符，卷标类似 `YonderDisk-C`、`YonderDisk-D`。
5. 用完后在显示磁盘点「停止并卸载」，或在提供磁盘点「断开」。

<p align="center">
  <img src="docs/screenshots/this-pc.png" width="720" alt="此电脑中的本地磁盘，以及映射过来的 YonderDisk-D 和 YonderDisk-C">
</p>

这张图里，后面两个 `YonderDisk-D (Y:)` 和 `YonderDisk-C (Z:)` 是映射盘。它们在「此电脑」里显示为本地磁盘。其余盘符是这台电脑自己的盘。

窗口默认端口 **18765**。显示磁盘需要在防火墙里放行入站 TCP 18765；使用 QUIC 时再放行入站 UDP 18765。彼盘不会自动添加防火墙规则。

共享密钥由显示磁盘生成。设置里可以记住角色、地址、端口和密钥，这些只写在本机。

界面说明见 [docs/ui.md](docs/ui.md)。

### 命令行

下载 `YonderDisk-cli-<版本>-windows-x64.zip`，解压出 `diskmap-client.exe` 和 `diskmap-server.exe`。

先在显示磁盘那台电脑上，用管理员终端运行：

```text
diskmap-server.exe --bind 0.0.0.0:18765 --token <共享密钥>
```

它会打印监听地址和本机 IPv4。再到提供磁盘那台电脑上：

```text
diskmap-client.exe --host 192.168.1.20:18765 --token <共享密钥>
```

把 `192.168.1.20` 换成对方打印出来的地址。提供磁盘会打印已列出的卷再连过去。固定硬盘和 U 盘会包含进去。空光驱、没有盘符的卷、网络驱动器会跳过。密钥不对时，显示磁盘不挂盘，并继续等待下一次连接。

改走 QUIC（同一端口的 UDP）时，显示磁盘启动后会打印一张当场生成的证书指纹。提供磁盘加上 `--transport quic`。不传 `--cert-hash` 时接受这张临时证书，身份仍由共享密钥决定。要核对证书就把打印出来的 SHA-256 传过去：

```text
diskmap-client.exe --host 192.168.1.20:18765 --token <共享密钥> --transport quic --cert-hash <sha256>
```

证书和私钥只活在显示磁盘的进程内存里，重启会换一对新的。

连接成功后会看到类似：

```text
Mounted YonderDisk at Z: (WinFsp.Disk, local disk, read-write)
  Z:\C\  NTFS  fixed  Windows
  Z:\D\  NTFS  fixed  Data
```

`Z:` 是显示磁盘上从后往前找的空闲盘符（Z、Y、X…）。对方的 `C:` 不会挂成这边的 `C:`。也可以指定：

```text
diskmap-server.exe --bind 0.0.0.0:18765 --token <共享密钥> --letter X
```

命令行默认一个盘符、对方各卷作为文件夹。每个远程卷各占一个盘符：

```text
diskmap-server.exe --bind 0.0.0.0:18765 --token <共享密钥> --mode per-volume
```

窗口默认使用每个卷一个盘符。空闲盘符不够时会报错，并且不会留下已经挂上的盘。卷标类似 `YonderDisk-C`、`YonderDisk-D`。一个盘符时卷标是 `YonderDisk`。

只读：

```text
diskmap-client.exe --host 192.168.1.20:18765 --token <共享密钥> --read-only
diskmap-server.exe --bind 0.0.0.0:18765 --token <共享密钥> --read-only
```

可选参数：

| 参数 | 默认 | 说明 |
| --- | --- | --- |
| client `--chunk-size` | 1MiB | 单次读写块，范围 64KiB–4MiB |
| client `--max-file-bytes` | 8GiB | 单文件上限 |
| client `--max-session-bytes` | 64GiB | 一条连接上读写字节总和上限 |
| server `--rpc-timeout-secs` | 120 | 单次 RPC 超时 |
| server `--listen` | `both` | `both`、`tcp` 或 `quic`。`tcp` 不占 UDP，`quic` 不占 TCP |
| client `--transport` | `tcp` | `tcp` 或 `quic`。QUIC 走服务器监听端口的 UDP |
| client `--cert-hash` | 不核对证书 | QUIC 证书 SHA-256，64 位十六进制。只在 `--transport quic` 时有效 |
| `--verbose` | 关 | debug 日志。环境变量 `RUST_LOG` 优先 |

命令行里的 `--token` 就是窗口里的共享密钥。

## 从源码编译

从源码编译需要：

- Rust stable（edition 2021），目标 `x86_64-pc-windows-msvc`
- 编译窗口还需要 Node.js 和 npm
- 编译不要求已经安装 WinFsp，也不要求 libclang。`third_party/winfsp-sys` 使用 WinFsp 2.1 的预生成绑定和 import library，DLL 延迟加载。运行显示磁盘必须能加载 `winfsp-x64.dll`

窗口：

```text
cd apps\yonderdisk
npm install
npm run tauri dev
```

发布用的窗口程序：

```text
npm run tauri build
```

命令行在仓库根目录编译：

```text
cargo build --release
```

产物：

```text
target\release\diskmap-client.exe
target\release\diskmap-server.exe
target\release\yonderdisk.exe
```

## 开发

```text
cargo build --release
cargo test
```

`cargo test` 覆盖协议编解码和路径检查，不挂载 WinFsp。路径和读写测试使用临时目录，不会改系统盘。

GitHub Actions 会在推送到 `main` 以及 Pull Request 时编译 Windows。`v*` 标签和应用版本一致时，会发布 GitHub Release。

## 协议

一条连接承载全部调用，不为一块 `read` 新建连接。连接是 TCP，或者 QUIC 上的一条双向流。帧格式一样（小端）：

```text
u32 payload_length
payload:
  u32 request_id
  u16 opcode
  u16 status          请求里为 0
  body                status 非 Ok 时为空
```

`diskmap-server` 默认同时监听 TCP 和 QUIC，可以用 `--listen tcp` 或 `--listen quic` 只留一种。`diskmap-client` 连上来后发送 `hello`（版本、共享密钥、块大小和流量上限）。密钥不对就关掉这条连接，不挂盘。通过之后，文件请求仍由显示磁盘发出。QUIC 的丢包重传由 Quinn 处理。显示磁盘每次启动生成一张自签名证书，把 SHA-256 打在 `QUIC certificate SHA-256:` 那一行。字符串是 `u32` 字节长度加 UTF-8。opcode：`hello`、`list_volumes`、`list`、`stat`、`read`、`write`、`create`、`delete`、`rename`、`set_size`、`commit`、`abort`、`begin_write`、`ping`、`flush`。

文件操作只传 `volume_id` + 相对路径。相对路径用 `/`，在提供磁盘上再转成 Win32 路径。`list_volumes` 另外带一个盘符字符，只用来在显示磁盘上起文件夹名（`Z:\C`），不会拼进远程路径。

写入先落到同目录的隐藏临时文件 `.diskmap-<conn>-<n>.tmp`，关闭时再 `MoveFileEx` 替换目标。连接断开或退出会删掉未提交的临时文件，避免在提供磁盘上留下半截文件。

## 路径规则

这些都会被拒绝，并有单测：

- 绝对路径、盘符（`C:`）、UNC（`\\server\share`、`//server/share`）
- `..`、`.`、空段、反斜杠
- Windows 非法字符，以及末尾空格或点
- 保留设备名：`CON`、`PRN`、`AUX`、`NUL`、`COM1`–`COM9`、`LPT1`–`LPT9`（含 `CON.txt` 这种形式）
- 解析后不在该卷根目录之下的路径
- junction、符号链接、其他 reparse point。遇到就返回错误，不跟随，因此不能借链接穿到别的卷

## 热插拔

提供磁盘每 5 秒重新列出卷，并记录新出现或消失的卷。已经挂上的盘不会自动增删。插上 U 盘之后，在显示磁盘停止再开始一次。

## 退出

在显示磁盘停止、关掉窗口或控制台，或让提供磁盘断开。显示磁盘会卸载**全部**本次挂上的盘符。卸载后如果盘符还在，会给出错误，不会静默留下。

## 限制

- 只是资源管理器和 Win32 文件 API 眼里的盘符。不能格式化，不能按扇区访问，磁盘管理器里也不是物理磁盘
- 显示磁盘上的盘符不会和提供磁盘相同
- 适合浏览和拷贝文件。不适合在这块盘上安装或运行大型游戏
- 仅限可信局域网。TCP 没有 TLS，没有账号体系
- 默认会给出提供磁盘上列出的固定盘和 U 盘。使用时注意这些盘上的文件
- 单个目录列举需要放进 16MB 的协议帧。超大目录会返回错误
- 目录列举会跳过 reparse point 和本进程的 `.diskmap-*.tmp` 临时文件
- 窗口只把局域网地址发给对方。当前版本不做 UPnP，也不把路由器公网地址当作默认连接地址

## 常见错误

| 现象 | 含义 |
| --- | --- |
| `WinFsp failed to load` / `WinFsp 未能加载` / 「这台电脑还没有 WinFsp」 | 显示磁盘没装 WinFsp 2.1，或 DLL 不在搜索路径里。安装后重开 |
| `not elevated` / `Administrator` / 「需要管理员才能挂成本地盘」 | 没用管理员权限，`WinFsp.Disk` 挂不上 |
| `shared token was rejected` / `共享密钥错误` / 「共享密钥不一致」 | 两边密钥不一致。这条连接被拒绝，显示磁盘不挂盘并继续等待 |
| `Drive X: is already in use` | 盘符被占用。换一个盘符，或不指定，让它从 Z: 往前找 |
| `peer disconnected` / `closed the connection` / 「对方已断开」 | 对端退出或网络断了。显示磁盘会卸载 |
| `fingerprint mismatch` / 「证书指纹不一致」 | 填写的证书指纹和显示磁盘这次启动的 SHA-256 不一致。重启后证书会变 |
| QUIC 连不上，TCP 可以 | 显示磁盘的 UDP 端口没放行，或提供磁盘没有选用 QUIC |
| 卸载后仍提示盘符还在 | 资源管理器还开着该盘。关掉窗口后再看 |

## 对照检查

下面几步需要两台 Windows 机器。显示磁盘必须装好 WinFsp 2.1。一台机器上两个管理员终端只能验证协议，不能验证另一台电脑的资源管理器。

1. 两台电脑都能运行彼盘窗口，或分别准备 `diskmap-client.exe` 和 `diskmap-server.exe`
2. 显示磁盘：管理员打开窗口并开始监听，或运行 `diskmap-server.exe --bind 0.0.0.0:18765 --token <共享密钥>`，确认给出了监听地址
3. 在显示磁盘的防火墙上放行 TCP 18765；要用 QUIC 再放行 UDP 18765
4. 提供磁盘：填对方地址和同一个共享密钥并连接，确认列出了至少一个卷（只有 C: 也可以）
5. 打开显示磁盘的资源管理器 →「此电脑」。应看到新的**本地磁盘**，而不是网络驱动器。没有 UNC 路径
6. 进入对应盘符。若提供磁盘还有 D:，每个卷一个盘符时应看到另一块盘；一个盘符时应在同一盘符下看到 `D`
7. 在这块盘里打开一个文本文件，确认内容正确
8. 从这块盘复制一个文件到显示磁盘的桌面
9. 把显示磁盘桌面上的一个小文件复制进这块盘。到提供磁盘上确认文件出现在对应目录，而不是 `.diskmap-*.tmp`
10. 停止并卸载。盘符应从「此电脑」消失。若仍在，会有错误说明
11. 提供磁盘用错误的共享密钥再连一次：连接被拒绝，显示磁盘上不出现新盘符，并继续等待
12. 在没装 WinFsp 的电脑上作为显示磁盘启动，再让提供磁盘用正确密钥连上：应给出 WinFsp 安装说明，不挂盘

`cargo test` 覆盖路径检查、错误密钥、以及未安装 WinFsp 时的退出信息。挂载后的资源管理器行为需要在装了 WinFsp 的机器上按上面的步骤看。

## 许可证

彼盘以 GNU General Public License v3.0 发布，全文见 [LICENSE](LICENSE)。

显示磁盘链接 WinFsp 和 GPL-3.0 的 WinFsp Rust 绑定。`third_party/winfsp-sys` 是 crates.io `winfsp-sys` 的裁剪副本，同样是 GPL-3.0。
