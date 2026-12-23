//! Relative-path checks and a no-follow resolver.
//!
//! The wire path is `volume_id` plus a `/`-separated relative path. This module
//! rejects anything that could name a drive, a UNC share, or a parent directory
//! before the client touches the filesystem. The resolver then walks the real
//! directory and refuses reparse points (junctions, symlinks, mount points) so
//! a link cannot escape the volume root.

use std::fs::symlink_metadata;
use std::path::{Component, Path, PathBuf};

use std::os::windows::fs::MetadataExt;

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const MAX_COMPONENT_CHARS: usize = 255;
const MAX_PATH_CHARS: usize = 32_000;

/// Why [`validate_rel_path`] rejected a string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathReject {
    Absolute,
    Unc,
    Dot,
    Parent,
    EmptySegment,
    IllegalChar,
    Reserved,
    Trailing,
    TooLong,
    Backslash,
}

/// Why [`resolve`] failed. Validation failures collapse to [`PathError::Invalid`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathError {
    Invalid,
    NotFound,
    ParentNotFound,
    NotADirectory,
    Reparse,
    Outside,
    Io,
}

/// A path that is lexically inside `root` and does not cross a reparse point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub path: PathBuf,
    /// `false` when the final component does not exist and the parent does.
    pub exists: bool,
    pub is_dir: bool,
}

/// Split a network relative path into components, or reject it.
///
/// An empty string is the volume root.
pub fn validate_rel_path(rel: &str) -> Result<Vec<String>, PathReject> {
    if rel.is_empty() {
        return Ok(Vec::new());
    }
    if rel.len() > MAX_PATH_CHARS {
        return Err(PathReject::TooLong);
    }
    if rel.starts_with("\\\\") || rel.starts_with("//") {
        return Err(PathReject::Unc);
    }
    if rel.starts_with('\\') || rel.starts_with('/') {
        return Err(PathReject::Absolute);
    }
    if rel.contains('\\') {
        return Err(PathReject::Backslash);
    }
    let bytes = rel.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Err(PathReject::Absolute);
    }

    let mut parts = Vec::new();
    for component in rel.split('/') {
        if component.is_empty() {
            return Err(PathReject::EmptySegment);
        }
        if component == "." {
            return Err(PathReject::Dot);
        }
        if component == ".." {
            return Err(PathReject::Parent);
        }
        if component.chars().count() > MAX_COMPONENT_CHARS {
            return Err(PathReject::TooLong);
        }
        if component.ends_with(' ') || component.ends_with('.') {
            return Err(PathReject::Trailing);
        }
        if component.chars().any(illegal_char) {
            return Err(PathReject::IllegalChar);
        }
        if is_reserved_device(component) {
            return Err(PathReject::Reserved);
        }
        parts.push(component.to_owned());
    }
    Ok(parts)
}

fn illegal_char(c: char) -> bool {
    c < ' ' || c == '\u{7f}' || matches!(c, '<' | '>' | '"' | '|' | '?' | '*' | ':' | '\\' | '/')
}

/// Windows reserved device names, including `CON.txt` and `COM1`.
fn is_reserved_device(component: &str) -> bool {
    let base = component.split('.').next().unwrap_or(component);
    let upper = base.to_ascii_uppercase();
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CLOCK$") {
        return true;
    }
    let bytes = upper.as_bytes();
    if bytes.len() == 4
        && (upper.starts_with("COM") || upper.starts_with("LPT"))
        && matches!(bytes[3], b'1'..=b'9')
    {
        return true;
    }
    false
}

/// Walk `rel` under `root` without following junctions or symlinks.
///
/// The final component may be missing (create). A missing parent, a reparse
/// point anywhere in the walk, or a candidate that is not under `root` is an
/// error.
pub fn resolve(root: &Path, rel: &str) -> Result<Resolved, PathError> {
    let parts = validate_rel_path(rel).map_err(|_| PathError::Invalid)?;
    if parts.is_empty() {
        let meta = symlink_metadata(root).map_err(meta_err)?;
        if is_reparse(&meta) {
            return Err(PathError::Reparse);
        }
        if !is_within(root, root) {
            return Err(PathError::Outside);
        }
        return Ok(Resolved {
            path: root.to_path_buf(),
            exists: true,
            is_dir: meta.is_dir(),
        });
    }

    let mut current = root.to_path_buf();
    for (index, part) in parts.iter().enumerate() {
        if part.contains(['/', '\\']) || part == "." || part == ".." {
            return Err(PathError::Invalid);
        }
        let next = current.join(part);
        if !stays_lexical(&next) {
            return Err(PathError::Invalid);
        }
        let last = index + 1 == parts.len();
        match symlink_metadata(&next) {
            Ok(meta) => {
                if is_reparse(&meta) {
                    return Err(PathError::Reparse);
                }
                if !last && !meta.is_dir() {
                    return Err(PathError::NotADirectory);
                }
                if !is_within(root, &next) {
                    return Err(PathError::Outside);
                }
                if last {
                    return Ok(Resolved {
                        path: next,
                        exists: true,
                        is_dir: meta.is_dir(),
                    });
                }
                current = next;
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if !last {
                    return Err(PathError::ParentNotFound);
                }
                if !is_within(root, &next) {
                    return Err(PathError::Outside);
                }
                return Ok(Resolved {
                    path: next,
                    exists: false,
                    is_dir: false,
                });
            }
            Err(_) => return Err(PathError::Io),
        }
    }
    Err(PathError::Invalid)
}

fn meta_err(err: std::io::Error) -> PathError {
    if err.kind() == std::io::ErrorKind::NotFound {
        PathError::NotFound
    } else {
        PathError::Io
    }
}

fn is_reparse(meta: &std::fs::Metadata) -> bool {
    meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn stays_lexical(path: &Path) -> bool {
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {}
            Component::CurDir | Component::ParentDir => return false,
        }
    }
    true
}

/// Case-insensitive path key used for prefix checks and session identity.
pub fn path_key(path: &Path) -> String {
    let mut text = path.to_string_lossy().replace('/', "\\");
    if let Some(rest) = text.strip_prefix("\\\\?\\") {
        text = if let Some(unc) = rest.strip_prefix("UNC\\") {
            format!("\\\\{unc}")
        } else {
            rest.to_string()
        };
    }
    let drive_root = is_drive_root(&text);
    if text.ends_with('\\') && !drive_root {
        text.pop();
    }
    text.to_lowercase()
}

fn is_drive_root(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
}

/// `candidate` is `root` or a descendant. Comparison is case-insensitive and
/// does not treat `C:\data` as a prefix of `C:\database`.
pub fn is_within(root: &Path, candidate: &Path) -> bool {
    let root = path_key(root);
    let candidate = path_key(candidate);
    if candidate == root {
        return true;
    }
    let prefix = if root.ends_with('\\') {
        root
    } else {
        format!("{root}\\")
    };
    candidate.starts_with(&prefix)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn expect_reject(rel: &str, why: PathReject) {
        assert_eq!(
            validate_rel_path(rel),
            Err(why),
            "path {rel:?} should be {why:?}"
        );
    }

    #[test]
    fn accepts_relative_components() {
        assert_eq!(validate_rel_path("").unwrap(), Vec::<String>::new());
        assert_eq!(
            validate_rel_path("foo/bar").unwrap(),
            vec!["foo".to_string(), "bar".to_string()]
        );
        assert_eq!(
            validate_rel_path("COM10/file.txt").unwrap(),
            vec!["COM10".to_string(), "file.txt".to_string()]
        );
    }

    #[test]
    fn rejects_traversal_and_absolute_forms() {
        expect_reject("..", PathReject::Parent);
        expect_reject("../etc", PathReject::Parent);
        expect_reject("foo/../../Windows", PathReject::Parent);
        expect_reject("foo/../../../x", PathReject::Parent);
        expect_reject(".", PathReject::Dot);
        expect_reject("foo/./bar", PathReject::Dot);
        expect_reject("foo//bar", PathReject::EmptySegment);
        expect_reject("foo/", PathReject::EmptySegment);
        expect_reject("/foo", PathReject::Absolute);
        expect_reject("\\foo", PathReject::Absolute);
        expect_reject("C:/Windows", PathReject::Absolute);
        expect_reject("C:foo", PathReject::Absolute);
        expect_reject("d:/x", PathReject::Absolute);
        expect_reject("\\\\server\\share", PathReject::Unc);
        expect_reject("//server/share", PathReject::Unc);
        expect_reject("foo\\bar", PathReject::Backslash);
        expect_reject("foo/bar.", PathReject::Trailing);
        expect_reject("foo/bar ", PathReject::Trailing);
        expect_reject("foo/CON", PathReject::Reserved);
        expect_reject("foo/con.txt", PathReject::Reserved);
        expect_reject("aux", PathReject::Reserved);
        expect_reject("NUL", PathReject::Reserved);
        expect_reject("prn", PathReject::Reserved);
        expect_reject("COM1", PathReject::Reserved);
        expect_reject("lpt9.dat", PathReject::Reserved);
        expect_reject("foo/CLOCK$", PathReject::Reserved);
        expect_reject("foo/bar:baz", PathReject::IllegalChar);
        expect_reject("foo/<x>", PathReject::IllegalChar);
        expect_reject("foo/a|b", PathReject::IllegalChar);
        expect_reject("foo/a?.txt", PathReject::IllegalChar);
        expect_reject("foo/a*.txt", PathReject::IllegalChar);
        expect_reject("foo/a\"b", PathReject::IllegalChar);
        expect_reject(&format!("foo/{}", "a".repeat(256)), PathReject::TooLong);
        expect_reject("foo/has\u{0001}ctrl", PathReject::IllegalChar);
    }

    #[test]
    fn com0_is_not_a_reserved_device() {
        assert!(validate_rel_path("COM0").is_ok());
        assert!(validate_rel_path("LPT0").is_ok());
        assert!(validate_rel_path("COM").is_ok());
    }

    struct Scratch {
        root: PathBuf,
        outside: PathBuf,
        link: PathBuf,
    }

    impl Scratch {
        fn new() -> Self {
            let nonce = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let root =
                std::env::temp_dir().join(format!("diskmap-root-{}-{nonce}", std::process::id()));
            let outside =
                std::env::temp_dir().join(format!("diskmap-out-{}-{nonce}", std::process::id()));
            fs::create_dir_all(&root).unwrap();
            fs::create_dir_all(&outside).unwrap();
            Self {
                link: root.join("link"),
                root,
                outside,
            }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            // Remove a junction by its link, never by walking into the target.
            let _ = fs::remove_dir(&self.link);
            if !self.link.exists() {
                let _ = fs::remove_dir_all(&self.root);
            }
            let _ = fs::remove_dir_all(&self.outside);
        }
    }

    #[test]
    fn resolve_stays_inside_root() {
        let scratch = Scratch::new();
        fs::create_dir(scratch.root.join("a")).unwrap();
        let mut file = fs::File::create(scratch.root.join("a").join("b.txt")).unwrap();
        file.write_all(b"hi").unwrap();

        let found = resolve(&scratch.root, "a/b.txt").unwrap();
        assert!(found.exists);
        assert!(!found.is_dir);
        assert!(is_within(&scratch.root, &found.path));

        let missing = resolve(&scratch.root, "a/missing.txt").unwrap();
        assert!(!missing.exists);
        assert!(is_within(&scratch.root, &missing.path));

        assert_eq!(
            resolve(&scratch.root, "missing/a"),
            Err(PathError::ParentNotFound)
        );
        assert_eq!(
            resolve(&scratch.root, "a/b.txt/c"),
            Err(PathError::NotADirectory)
        );
        assert_eq!(
            resolve(&scratch.root, "../outside"),
            Err(PathError::Invalid)
        );
        assert_eq!(
            resolve(&scratch.root, "C:/Windows"),
            Err(PathError::Invalid)
        );
        assert_eq!(
            resolve(&scratch.root, "//server/share"),
            Err(PathError::Invalid)
        );

        let root = resolve(&scratch.root, "").unwrap();
        assert!(root.exists && root.is_dir);
    }

    #[test]
    fn resolve_rejects_junction_escape() {
        let scratch = Scratch::new();
        fs::write(scratch.outside.join("secret.txt"), b"nope").unwrap();
        let status = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&scratch.link)
            .arg(&scratch.outside)
            .status()
            .expect("spawn cmd");
        assert!(status.success(), "mklink /J failed: {status}");

        assert_eq!(resolve(&scratch.root, "link"), Err(PathError::Reparse));
        assert_eq!(
            resolve(&scratch.root, "link/secret.txt"),
            Err(PathError::Reparse)
        );
        assert!(!scratch.root.join("secret.txt").exists());
    }

    #[test]
    fn prefix_does_not_confuse_siblings() {
        let root = Path::new(r"C:\data");
        assert!(is_within(root, Path::new(r"C:\data")));
        assert!(is_within(root, Path::new(r"C:\data\child")));
        assert!(!is_within(root, Path::new(r"C:\database")));
        assert!(!is_within(root, Path::new(r"C:\dat")));
        assert!(!is_within(Path::new(r"D:\"), Path::new(r"C:\data")));
    }
}
