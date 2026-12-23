# winfsp-sys（vendored）

这是 crates.io `winfsp-sys` 0.12.1+winfsp-2.1 的裁剪副本，来源
[SnowflakePowered/winfsp-rs](https://github.com/SnowflakePowered/winfsp-rs)，许可证 GPL-3.0。

上游构建脚本会跑 bindgen，需要 libclang。这份副本直接链接目录里的 import library，并使用该 crate 已经生成的绑定，因此彼盘显示磁盘可以在有 Windows SDK、没有 LLVM 的机器上编译。

这里不包含 WinFsp 运行库 DLL。运行显示磁盘之前需要安装 WinFsp 2.1。

许可证全文见本目录的 [LICENSE](LICENSE)。

WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos  
https://github.com/winfsp/winfsp
