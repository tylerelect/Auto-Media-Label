use anyhow::{bail, ensure, Context, Result};
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
use uuid::Uuid;
pub fn check_cancel(cancel: &AtomicBool) -> Result<()> {
    ensure!(
        !cancel.load(Ordering::Relaxed),
        "Cancelled; partial outputs preserved"
    );
    Ok(())
}
pub fn id() -> String {
    Uuid::new_v4().to_string()
}
pub fn hash_bytes(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}
pub fn hash_file(p: &Path, cancel: &AtomicBool) -> Result<String> {
    let mut f = File::open(p).with_context(|| format!("Read {}", p.display()))?;
    let mut h = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        check_cancel(cancel)?;
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}
/// Resolve the same executable selected by Command, then fingerprint its bytes.
pub fn executable_hash(exe: &str, cancel: &AtomicBool) -> Result<String> {
    let path = Path::new(exe);
    let resolved = if path.components().count() > 1 || path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .map(|dir| dir.join(exe))
            .find(|p| {
                let Ok(meta) = fs::metadata(p) else {
                    return false;
                };
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    meta.is_file() && meta.permissions().mode() & 0o111 != 0
                }
                #[cfg(not(unix))]
                {
                    meta.is_file()
                }
            })
            .context("Executable not found in PATH")?
    };
    hash_file(&resolved, cancel)
}
pub fn existing_root(p: &Path) -> Result<PathBuf> {
    ensure!(
        p.is_absolute(),
        "Output root must be an existing absolute path"
    );
    let m = fs::symlink_metadata(p)?;
    ensure!(
        m.is_dir() && !m.file_type().is_symlink(),
        "Output root must be a real directory"
    );
    Ok(p.canonicalize()?)
}
pub fn safe_relative(p: &Path) -> Result<()> {
    ensure!(!p.as_os_str().is_empty(), "Empty relative path");
    for c in p.components() {
        if !matches!(c, Component::Normal(_)) {
            bail!("Unsafe path: {}", p.display());
        }
    }
    Ok(())
}
pub fn dir(root: &Path, rel: &Path) -> Result<PathBuf> {
    safe_relative(rel)?;
    let mut p = root.to_path_buf();
    for c in rel.components() {
        p.push(c.as_os_str());
        match fs::create_dir(&p) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        };
        let m = fs::symlink_metadata(&p)?;
        ensure!(
            m.is_dir() && !m.file_type().is_symlink(),
            "Unsafe output directory: {}",
            p.display()
        );
    }
    ensure!(p.canonicalize()?.starts_with(root), "Output escaped root");
    Ok(p)
}
pub fn new_run(root: &Path, kind: &str, key: &str) -> Result<PathBuf> {
    let parent = dir(root, &PathBuf::from(kind).join(key))?;
    let p = parent.join(id());
    fs::create_dir(&p)?;
    Ok(p)
}
pub fn create_new(p: &Path) -> Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(p)
        .with_context(|| format!("Exclusive create {}", p.display()))
}
pub fn write_new(p: &Path, b: &[u8]) -> Result<()> {
    let mut f = create_new(p)?;
    f.write_all(b)?;
    f.sync_all()?;
    Ok(())
}
pub fn json_new<T: Serialize>(p: &Path, v: &T) -> Result<()> {
    write_new(p, &serde_json::to_vec_pretty(v)?)
}
pub fn read_json<T: DeserializeOwned>(p: &Path) -> Result<T> {
    ensure!(
        fs::symlink_metadata(p)?.is_file() && !fs::symlink_metadata(p)?.file_type().is_symlink(),
        "Unsafe JSON input"
    );
    Ok(serde_json::from_reader(File::open(p)?)?)
}
pub fn free(root: &Path, min: u64, extra: u64) -> Result<u64> {
    let b = fs2::available_space(root)?;
    ensure!(
        b >= min.saturating_mul(1 << 30).saturating_add(extra),
        "Insufficient space: {} bytes free; no files will be removed",
        b
    );
    Ok(b)
}
pub fn model(p: &str, expected: &str, cancel: &AtomicBool) -> Result<String> {
    let path = Path::new(p);
    ensure!(
        path.is_file() && fs::metadata(path)?.len() > 0,
        "Missing or empty model: {p}"
    );
    ensure!(
        expected.is_empty()
            || (expected.len() == 64 && expected.bytes().all(|x| x.is_ascii_hexdigit())),
        "Invalid expected SHA-256"
    );
    let actual = hash_file(path, cancel)?;
    ensure!(
        expected.is_empty() || actual.eq_ignore_ascii_case(expected),
        "Model SHA-256 mismatch: {p}"
    );
    Ok(actual)
}
// Snapshot records are treated as untrusted: reject crafted traversal keys, URLs and revisions.
pub fn validate_media(m: &crate::webdav::Media) -> Result<()> {
    let valid_hash = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    ensure!(
        valid_hash(&m.key) && valid_hash(&m.revision) && m.key == hash_bytes(m.url.as_bytes()),
        "Invalid media key/revision"
    );
    if m.reliable {
        ensure!(
            m.etag.starts_with('"') && m.etag.ends_with('"') && m.etag.len() >= 2,
            "Invalid strong ETag"
        );
        let revision = hash_bytes(
            serde_json::to_string(&(&m.etag, &m.modified, m.bytes, String::new()))?.as_bytes(),
        );
        ensure!(
            revision == m.revision,
            "Snapshot revision does not match ETag metadata"
        );
    }
    safe_relative(Path::new(&m.relative))?;
    ensure!(
        !m.relative.contains('\\') && !m.relative.chars().any(char::is_control),
        "Unsafe media path"
    );
    Ok(())
}
pub fn lock_root(root: &Path) -> Result<File> {
    use fs2::FileExt;
    let p = root.join(".organizer.lock");
    match fs::symlink_metadata(&p) {
        Ok(m) => ensure!(
            m.is_file() && !m.file_type().is_symlink(),
            "Unsafe lock sentinel"
        ),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&p)?;
    f.try_lock_exclusive()
        .context("Another organizer job holds this output root; retry after it finishes")?;
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_clobber() {
        let p = std::env::temp_dir().join(id());
        write_new(&p, b"original").unwrap();
        assert!(write_new(&p, b"new").is_err());
        assert_eq!(fs::read(p).unwrap(), b"original");
    }
    #[test]
    fn paths() {
        assert!(safe_relative(Path::new("../x")).is_err());
        assert!(safe_relative(Path::new("/x")).is_err());
        assert!(safe_relative(Path::new("x/y")).is_ok());
    }
}
