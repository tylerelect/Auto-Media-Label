//! Filesystem confinement, immutable writes, hashing, cancellation and media identity checks shared by every stage.

use anyhow::{bail, ensure, Context, Result};
use serde::{de::DeserializeOwned, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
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
    hash_reader(
        File::open(p).with_context(|| format!("Read {}", p.display()))?,
        cancel,
    )
}
pub fn hash_artifact(p: &Path, cancel: &AtomicBool) -> Result<String> {
    hash_reader(open_artifact(p)?, cancel)
}
fn hash_reader(mut f: File, cancel: &AtomicBool) -> Result<String> {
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
pub fn resolve_executable(exe: &str) -> Result<PathBuf> {
    let path = Path::new(exe);
    let resolved = if exe.contains(std::path::MAIN_SEPARATOR) {
        path.to_path_buf()
    } else {
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
            .chain([
                PathBuf::from("/opt/homebrew/bin"),
                PathBuf::from("/usr/local/bin"),
            ])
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
    resolved
        .canonicalize()
        .with_context(|| format!("Resolve executable {exe}"))
}
pub fn executable_hash(exe: &str, cancel: &AtomicBool) -> Result<String> {
    hash_file(&resolve_executable(exe)?, cancel)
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
/// Refuse a disconnected share even if its old mountpoint still exists on disk.
#[cfg(target_os = "macos")]
pub fn require_smb(root: &Path) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let path = std::ffi::CString::new(root.as_os_str().as_bytes())?;
    let mut stat = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // statfs initializes the structure only on success.
    if unsafe { libc::statfs(path.as_ptr(), stat.as_mut_ptr()) } != 0 {
        return Err(std::io::Error::last_os_error()).context("Check SMB output mount");
    }
    let stat = unsafe { stat.assume_init() };
    let kind: Vec<u8> = stat
        .f_fstypename
        .iter()
        .take_while(|&&c| c != 0)
        .map(|&c| c as u8)
        .collect();
    ensure!(
        kind.as_slice() == b"smbfs",
        "Output folder is not on a mounted SMB share; reconnect in Finder or choose local storage"
    );
    Ok(())
}
#[cfg(not(target_os = "macos"))]
pub fn require_smb(_root: &Path) -> Result<()> {
    bail!("SMB output verification requires macOS")
}

/// Detect a replaced output root before starting another operation.
pub(crate) fn verify_root(root: &Path, pinned: &File, smb: bool) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let current = pinned_directory(root)?.metadata()?;
    let expected = pinned.metadata()?;
    ensure!(
        current.dev() == expected.dev() && current.ino() == expected.ino(),
        "Output root changed; reconnect the original storage and resume"
    );
    if smb {
        require_smb(root)?;
    }
    Ok(())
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
#[cfg(unix)]
fn directory_at(parent: &File, component: &std::ffi::CStr) -> Result<File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    // The parent descriptor stays pinned even if somebody replaces its name.
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            component.as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

#[cfg(unix)]
pub fn dir(root: &Path, rel: &Path) -> Result<PathBuf> {
    use std::os::unix::fs::MetadataExt;
    use std::os::{fd::AsRawFd, unix::ffi::OsStrExt};
    safe_relative(rel)?;
    let mut parent = pinned_directory(root)?;
    let mut path = root.to_path_buf();
    for component in rel.components() {
        path.push(component.as_os_str());
        let name = std::ffi::CString::new(component.as_os_str().as_bytes())?;
        let result = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) };
        if result != 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(error).with_context(|| format!("Create {}", path.display()));
            }
        }
        parent = directory_at(&parent, &name)
            .with_context(|| format!("Unsafe output directory: {}", path.display()))?;
    }
    let pinned = parent.metadata()?;
    let named = fs::symlink_metadata(&path)?;
    ensure!(
        named.dev() == pinned.dev()
            && named.ino() == pinned.ino()
            && path.canonicalize()?.starts_with(root),
        "Output directory changed"
    );
    Ok(path)
}

#[cfg(not(unix))]
pub fn dir(_root: &Path, _rel: &Path) -> Result<PathBuf> {
    bail!("Safe output creation requires Unix directory descriptors")
}

pub fn new_run(root: &Path, kind: &str, key: &str) -> Result<PathBuf> {
    let parent = dir(root, &PathBuf::from(kind).join(key))?;
    create_run(&parent)
}

pub fn mirrored_parent(kind: &str, media: &crate::webdav::Media) -> Result<PathBuf> {
    validate_media(media)?;
    let mut path = PathBuf::from(kind).join("by-source");
    for component in media.relative.split('/') {
        let readable: String = component
            .chars()
            .take(64)
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ' ') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let readable = readable.trim_matches(['.', ' ']);
        path.push(format!(
            "{}~{}",
            if readable.is_empty() {
                "media"
            } else {
                readable
            },
            &hash_bytes(component.as_bytes())[..12]
        ));
    }
    path.push(&media.key);
    Ok(path)
}

pub fn existing_dir(root: &Path, relative: &Path) -> Result<Option<PathBuf>> {
    safe_relative(relative)?;
    let mut path = root.to_path_buf();
    for component in relative.components() {
        path.push(component.as_os_str());
        match fs::symlink_metadata(&path) {
            Ok(meta) => ensure!(
                meta.is_dir() && !meta.file_type().is_symlink(),
                "Unsafe directory: {}",
                path.display()
            ),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        }
    }
    ensure!(
        path.canonicalize()?.starts_with(root),
        "Directory escaped output root"
    );
    Ok(Some(path))
}

pub fn new_media_run(root: &Path, kind: &str, media: &crate::webdav::Media) -> Result<PathBuf> {
    create_run(&dir(root, &mirrored_parent(kind, media)?)?)
}

fn create_run(parent: &Path) -> Result<PathBuf> {
    let name = id();
    let (directory, leaf) = artifact_parent(&parent.join(&name))?;
    use std::os::fd::AsRawFd;
    if unsafe { libc::mkdirat(directory.as_raw_fd(), leaf.as_ptr(), 0o700) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(parent.join(name))
}

// Open each ancestor relative to the previous descriptor. A swapped symlink
// cannot redirect the leaf operation after its parent has been opened.
pub(crate) fn pinned_directory(path: &Path) -> Result<File> {
    use std::os::unix::ffi::OsStrExt;
    let absolute = if path.as_os_str().is_empty() {
        std::env::current_dir()?
    } else {
        std::path::absolute(path)?
    };
    #[cfg(target_os = "macos")]
    let absolute = ["tmp", "var", "etc"]
        .iter()
        .find_map(|alias| {
            absolute
                .strip_prefix(Path::new("/").join(alias))
                .ok()
                .map(|rest| Path::new("/private").join(alias).join(rest))
        })
        .unwrap_or(absolute);
    let mut parent = File::open("/")?;
    for component in absolute.components() {
        match component {
            Component::RootDir => continue,
            Component::Normal(part) => {
                let name = std::ffi::CString::new(part.as_bytes())?;
                parent = directory_at(&parent, &name)?;
            }
            _ => bail!("Unsafe artifact path"),
        }
    }
    Ok(parent)
}

fn artifact_parent(path: &Path) -> Result<(File, std::ffi::CString)> {
    use std::os::unix::ffi::OsStrExt;
    let parent = pinned_directory(path.parent().context("Missing artifact directory")?)?;
    let leaf = path.file_name().context("Missing artifact filename")?;
    Ok((parent, std::ffi::CString::new(leaf.as_bytes())?))
}

fn artifact_fd(path: &Path, flags: libc::c_int) -> Result<File> {
    use std::os::fd::{AsRawFd, FromRawFd};
    let (parent, leaf) = artifact_parent(path)?;
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            leaf.as_ptr(),
            flags | libc::O_CLOEXEC | libc::O_NOFOLLOW,
            0o600 as libc::c_int,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

pub fn create_new(p: &Path) -> Result<File> {
    artifact_fd(p, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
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
pub fn open_artifact(path: &Path) -> Result<File> {
    let file = artifact_fd(path, libc::O_RDONLY | libc::O_NONBLOCK)?;
    validate_artifact_file(&file)?;
    Ok(file)
}
fn validate_artifact_file(file: &File) -> Result<()> {
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "Expected a regular artifact file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        ensure!(metadata.nlink() == 1, "Unexpected hard link in artifact");
    }
    Ok(())
}
pub fn read_json<T: DeserializeOwned>(p: &Path) -> Result<T> {
    Ok(serde_json::from_reader(open_artifact(p)?)?)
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
pub fn model_file(p: &str) -> Result<&Path> {
    let path = Path::new(p);
    ensure!(
        fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() > 0),
        "Missing or empty model: {p}"
    );
    Ok(path)
}
pub fn model(p: &str, expected: &str, cancel: &AtomicBool) -> Result<String> {
    let path = model_file(p)?;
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
    let f = artifact_fd(&p, libc::O_RDWR | libc::O_CREAT | libc::O_NONBLOCK)?;
    validate_artifact_file(&f)?;
    f.try_lock_exclusive()
        .context("Another organizer job holds this output root; retry after it finishes")?;
    Ok(f)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects_replaced_output_root() {
        let parent = std::env::temp_dir().join(id());
        let root = parent.join("output");
        fs::create_dir_all(&root).unwrap();
        let pinned = pinned_directory(&root).unwrap();
        verify_root(&root, &pinned, false).unwrap();
        fs::rename(&root, parent.join("old")).unwrap();
        fs::create_dir(&root).unwrap();
        assert!(verify_root(&root, &pinned, false).is_err());
    }
    #[test]
    fn refuses_linked_artifact_ancestors() {
        let root = std::env::temp_dir().join(id());
        fs::create_dir(&root).unwrap();
        let real = root.join("real");
        fs::create_dir(&real).unwrap();
        let alias = root.join("alias");
        std::os::unix::fs::symlink(&real, &alias).unwrap();
        write_new(&real.join("existing"), b"original").unwrap();
        assert!(open_artifact(&alias.join("existing")).is_err());
        assert!(write_new(&alias.join("new"), b"new").is_err());
        assert!(create_run(&alias).is_err());
        assert!(lock_root(&alias).is_err());
        assert_eq!(fs::read_dir(&real).unwrap().count(), 1);
    }

    #[test]
    fn no_clobber() {
        let p = std::env::temp_dir().join(id());
        write_new(&p, b"original").unwrap();
        assert!(write_new(&p, b"new").is_err());
        assert_eq!(fs::read(p).unwrap(), b"original");
    }
    #[test]
    fn open_artifacts_keep_their_identity_during_folder_rotation() {
        let root = std::env::temp_dir().join(id());
        let active = root.join("active");
        let archived = root.join("archived");
        fs::create_dir_all(&active).unwrap();
        write_new(&active.join("input"), b"first").unwrap();
        let mut input = open_artifact(&active.join("input")).unwrap();
        let mut output = create_new(&active.join("output")).unwrap();

        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    fs::rename(&active, &archived).unwrap();
                    fs::create_dir(&active).unwrap();
                    write_new(&active.join("input"), b"second").unwrap();
                    write_new(&active.join("output"), b"second output").unwrap();
                })
                .join()
                .unwrap();
            output.write_all(b"first output").unwrap();
            output.sync_all().unwrap();
        });
        let mut bytes = Vec::new();
        input.read_to_end(&mut bytes).unwrap();
        assert_eq!(bytes, b"first");
        assert_eq!(fs::read(archived.join("output")).unwrap(), b"first output");
        assert_eq!(fs::read(active.join("output")).unwrap(), b"second output");
    }
    #[test]
    fn paths() {
        assert!(safe_relative(Path::new("../x")).is_err());
        assert!(safe_relative(Path::new("/x")).is_err());
        assert!(safe_relative(Path::new("x/y")).is_ok());
    }
}
