//! 把显示磁盘和提供磁盘的错误，换成彼盘窗口里的句子。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Winfsp,
    Letter,
    Token,
    Peer,
    Fingerprint,
    Udp,
    Leftover,
    EmptyPeer,
    Version,
    Other,
}

impl NoticeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Winfsp => "winfsp",
            Self::Letter => "letter",
            Self::Token => "token",
            Self::Peer => "peer",
            Self::Fingerprint => "fingerprint",
            Self::Udp => "udp",
            Self::Leftover => "leftover",
            Self::EmptyPeer => "empty",
            Self::Version => "version",
            Self::Other => "other",
        }
    }
}

pub fn classify(message: &str) -> NoticeKind {
    let lower = message.to_ascii_lowercase();
    if message.contains("WinFsp") || lower.contains("winfsp") {
        NoticeKind::Winfsp
    } else if lower.contains("still present") {
        NoticeKind::Leftover
    } else if lower.contains("already in use")
        || lower.contains("not enough free drive")
        || lower.contains("no free drive letter")
    {
        NoticeKind::Letter
    } else if message.contains("密钥") || lower.contains("token") {
        NoticeKind::Token
    } else if lower.contains("fingerprint") {
        NoticeKind::Fingerprint
    } else if lower.contains("version mismatch") {
        NoticeKind::Version
    } else if lower.contains("peer disconnected") || lower.contains("closed the connection") {
        NoticeKind::Peer
    } else if lower.contains("no usable") {
        NoticeKind::EmptyPeer
    } else if lower.contains("udp") || lower.contains("quic") {
        NoticeKind::Udp
    } else {
        NoticeKind::Other
    }
}

pub fn display_text(kind: NoticeKind, message: &str) -> String {
    match kind {
        NoticeKind::Winfsp => "这台电脑还没有 WinFsp".into(),
        NoticeKind::Letter => "这个盘符已经在用。换一个，或改回自动。".into(),
        NoticeKind::Token => "共享密钥不一致。这条连接已拒绝，窗口继续等待。".into(),
        NoticeKind::Peer => "对方已断开，磁盘已卸载。".into(),
        NoticeKind::Fingerprint => "证书指纹和这次启动的不一致。本机重启后指纹会变。".into(),
        NoticeKind::Udp => "UDP 端口可能没放行。".into(),
        NoticeKind::Leftover => "资源管理器还开着这个盘。关掉那个窗口后再看。".into(),
        NoticeKind::EmptyPeer => "对方没有可共享的固定盘或 U 盘。".into(),
        NoticeKind::Version => "协议版本不一致。这条连接已拒绝，窗口继续等待。".into(),
        NoticeKind::Other => {
            let line = message.lines().next().unwrap_or(message).trim();
            if line.is_empty() {
                "监听没有开始。".into()
            } else {
                format!("监听没有开始。{line}")
            }
        }
    }
}

pub fn provide_text(kind: NoticeKind, message: &str) -> String {
    match kind {
        NoticeKind::Token => "共享密钥不一致".into(),
        NoticeKind::Fingerprint => "证书指纹和这次启动的不一致。本机重启后指纹会变。".into(),
        NoticeKind::Peer => "对方已断开".into(),
        NoticeKind::Udp => "UDP 端口可能没放行。".into(),
        NoticeKind::Version => "协议版本不一致".into(),
        NoticeKind::Other => {
            let line = message.lines().next().unwrap_or(message).trim();
            if line.is_empty() {
                "没有连上。".into()
            } else {
                line.to_string()
            }
        }
        other => display_text(other, message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_failures_use_the_window_sentences() {
        let token = classify("共享密钥错误 / shared token was rejected. Still listening.");
        assert_eq!(token, NoticeKind::Token);
        assert!(display_text(token, "").contains("窗口继续等待"));

        let letter = classify("Drive Z: is already in use.");
        assert_eq!(letter, NoticeKind::Letter);

        let peer = classify("peer disconnected");
        assert_eq!(peer, NoticeKind::Peer);
        assert_eq!(provide_text(peer, ""), "对方已断开");

        let fp = classify("QUIC certificate fingerprint mismatch");
        assert_eq!(fp, NoticeKind::Fingerprint);

        let udp = classify("inbound UDP 18765 is allowed");
        assert_eq!(udp, NoticeKind::Udp);

        let stuck = classify("drive Z: is still present after unmount");
        assert_eq!(stuck, NoticeKind::Leftover);
    }
}
