//! Filesystem confinement, immutable writes, hashing, cancellation and media identity checks shared by every stage.

use anyhow::{bail, ensure, Context, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{BufReader, Read, Write},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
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
    let canonical = p.canonicalize()?;
    #[cfg(target_os = "macos")]
    if p.starts_with("/Volumes") {
        require_external_volume(p, &canonical)?;
    }
    Ok(canonical)
}

/// A leftover /Volumes directory must not silently become internal output.
#[cfg(target_os = "macos")]
fn require_external_volume(requested: &Path, canonical: &Path) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let mount = requested
        .strip_prefix("/Volumes")?
        .components()
        .next()
        .context("Select a folder on an actual mounted volume")?;
    let mount = Path::new("/Volumes").join(mount.as_os_str());
    ensure!(
        canonical.starts_with(&mount),
        "External output path resolves outside its volume"
    );
    ensure!(
        fs::metadata(&mount)?.dev() != fs::metadata("/Volumes")?.dev(),
        "External output volume is not mounted; reconnect it before processing"
    );
    ensure!(
        fs::metadata(canonical)?.dev() == fs::metadata(&mount)?.dev(),
        "Output path crosses a different mounted filesystem"
    );
    Ok(())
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

/// Explicitly bound output directory identity. Device and inode are stored as
/// strings to avoid TOML signed-integer limitations. A remount can legitimately
/// change these values; require explicit confirmation rather than guessing.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct OutputIdentity {
    pub canonical_path: PathBuf,
    pub device: String,
    pub inode: String,
}
impl OutputIdentity {
    fn from_pinned(root: &Path, pinned: &File) -> Result<Self> {
        use std::os::unix::fs::MetadataExt;
        let meta = pinned.metadata()?;
        Ok(Self {
            canonical_path: root.to_owned(),
            device: meta.dev().to_string(),
            inode: meta.ino().to_string(),
        })
    }
    pub fn capture(root: &Path, smb: bool) -> Result<Self> {
        let pinned = pinned_directory(root)?;
        verify_root(root, &pinned, smb)?;
        Self::from_pinned(root, &pinned)
    }
    fn check_pinned(&self, root: &Path, pinned: &File) -> Result<()> {
        ensure!(*self == Self::from_pinned(root, pinned)?,
            "Saved output identity changed; verify the original disk/share or explicitly bind the intended folder in Options > Storage");
        Ok(())
    }
    pub fn verify(&self, root: &Path, smb: bool) -> Result<()> {
        let pinned = pinned_directory(root)?;
        self.check_pinned(root, &pinned)?;
        verify_root(root, &pinned, smb)
    }
}

pub(crate) fn require_binding(
    root: &Path,
    smb: bool,
    identity: Option<&OutputIdentity>,
) -> Result<()> {
    if let Some(identity) = identity {
        identity.verify(root, smb)?;
    } else {
        ensure!(!smb && !root.starts_with("/Volumes"),
            "External storage is not bound; verify and bind the intended folder in Options > Storage");
    }
    Ok(())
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
    #[cfg(target_os = "macos")]
    if root.starts_with("/Volumes") {
        require_external_volume(root, root)?;
    }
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
    check_directory_identity(root, &parent)?;
    let mut path = root.to_path_buf();
    for component in rel.components() {
        check_directory_identity(&path, &parent)?;
        path.push(component.as_os_str());
        let name = std::ffi::CString::new(component.as_os_str().as_bytes())?;
        check_output_path(&path, Some(&parent))?;
        let result = unsafe { libc::mkdirat(parent.as_raw_fd(), name.as_ptr(), 0o700) };
        if result != 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != std::io::ErrorKind::AlreadyExists {
                return Err(error).with_context(|| format!("Create {}", path.display()));
            }
        }
        parent = directory_at(&parent, &name)
            .with_context(|| format!("Unsafe output directory: {}", path.display()))?;
        check_directory_identity(&path, &parent)?;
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
    check_directory_identity(parent, &directory)?;
    use std::os::fd::AsRawFd;
    if unsafe { libc::mkdirat(directory.as_raw_fd(), leaf.as_ptr(), 0o700) } != 0 {
        return Err(std::io::Error::last_os_error().into());
    }
    let created = directory_at(&directory, &leaf)?;
    check_directory_identity(&parent.join(&name), &created)?;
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
    if flags & (libc::O_CREAT | libc::O_WRONLY | libc::O_RDWR) != 0 {
        check_directory_identity(path.parent().context("Missing artifact parent")?, &parent)?;
        check_output_path(path, Some(&parent))?;
    }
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
    let file = unsafe { File::from_raw_fd(fd) };
    if flags & (libc::O_CREAT | libc::O_WRONLY | libc::O_RDWR) != 0 {
        check_directory_identity(path.parent().context("Missing artifact parent")?, &parent)?;
        check_output_path(path, Some(&file))?;
    }
    Ok(file)
}

/// Exclusive descriptor-backed writer. Check the active lease before each write
/// (including buffered flushes) and before accepting a durable file.
/// This is a logical per-file cap, not a volume quota.
pub struct GuardedFile {
    file: File,
    path: PathBuf,
    written: u64,
}
impl GuardedFile {
    /// Publish a current-attempt scratch file without replacing an existing
    /// artifact. Both names must belong to the same pinned directory.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    pub(crate) fn publish_new(self, destination: &Path) -> Result<()> {
        use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
        ensure!(
            self.path.parent() == destination.parent(),
            "Publication crosses a directory"
        );
        self.sync_all()?;
        let (parent, old) = artifact_parent(&self.path)?;
        let (_, new) = artifact_parent(destination)?;
        check_directory_identity(self.path.parent().context("Missing parent")?, &parent)?;
        check_output_path(&self.path, Some(&self.file))?;
        check_output_path(destination, Some(&parent))?;
        let opened = self.file.metadata()?;
        let named = open_artifact(&self.path)?.metadata()?;
        ensure!(
            opened.dev() == named.dev() && opened.ino() == named.ino(),
            "Scratch identity changed"
        );
        #[cfg(target_os = "macos")]
        let result = unsafe {
            libc::renameatx_np(
                parent.as_raw_fd(),
                old.as_ptr(),
                parent.as_raw_fd(),
                new.as_ptr(),
                libc::RENAME_EXCL,
            )
        };
        #[cfg(target_os = "linux")]
        let result = unsafe {
            libc::renameat2(
                parent.as_raw_fd(),
                old.as_ptr(),
                parent.as_raw_fd(),
                new.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if result != 0 {
            return Err(std::io::Error::last_os_error())
                .context("Publish immutable spill artifact");
        }
        check_output_path(destination, Some(&self.file))?;
        Ok(())
    }

    /// Remove only a newly created current-attempt scratch file. Never call for saved outputs.
    pub(crate) fn remove_scratch(self) -> Result<()> {
        use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
        let (parent, leaf) = artifact_parent(&self.path)?;
        check_directory_identity(
            self.path.parent().context("Missing scratch parent")?,
            &parent,
        )?;
        check_output_path(&self.path, Some(&parent))?;
        let named = open_artifact(&self.path)?.metadata()?;
        let created = self.file.metadata()?;
        ensure!(
            named.dev() == created.dev() && named.ino() == created.ino() && created.nlink() == 1,
            "Scratch file identity changed; retained rather than removed"
        );
        ensure!(
            unsafe { libc::unlinkat(parent.as_raw_fd(), leaf.as_ptr(), 0) } == 0,
            "Could not remove current-attempt scratch file"
        );
        check_output_path(&self.path, Some(&parent))
    }
    pub fn sync_all(&self) -> Result<()> {
        check_output_path(&self.path, Some(&self.file))?;
        if let Err(error) = sync_output_file(&self.file) {
            latch_output_fault(&self.path);
            return Err(error.into());
        }
        check_output_path(&self.path, Some(&self.file))
    }
}

// SMB may reject macOS F_FULLFSYNC while supporting fsync. Preserve the
// normal full sync when available and propagate all other failures.
fn sync_output_file(file: &File) -> std::io::Result<()> {
    match file.sync_all() {
        #[cfg(target_os = "macos")]
        Err(error) if error.raw_os_error() == Some(libc::ENOTSUP) => {
            use std::os::fd::AsRawFd;
            if unsafe { libc::fsync(file.as_raw_fd()) } == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        }
        result => result,
    }
}
impl Write for GuardedFile {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = u64::try_from(buf.len()).map_err(std::io::Error::other)?;
        let end = self
            .written
            .checked_add(n)
            .ok_or_else(|| std::io::Error::other("Artifact length overflow"))?;
        // Serialize Rust writes against each other; external writers and filesystem
        // allocation overhead still require separate supervision and a reserve.
        let mut leases = LEASES
            .lock()
            .map_err(|_| std::io::Error::other("Output lease lock failed"))?;
        check_leases(&leases, &self.path, Some(&self.file), n, Some(end))
            .map_err(|e| std::io::Error::other(format!("{e:#}")))?;
        let count = match self.file.write(buf) {
            Ok(count) => count,
            Err(error) => {
                for lease in leases.iter().filter(|l| self.path.starts_with(&l.root)) {
                    lease.faulted.store(true, Ordering::Relaxed);
                }
                return Err(error);
            }
        };
        self.written += count as u64;
        for lease in leases
            .iter_mut()
            .filter(|lease| self.path.starts_with(&lease.root))
        {
            if lease.job_cap.is_some() {
                lease.charged += count as u64;
            }
        }
        Ok(count)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        check_output_path(&self.path, Some(&self.file))
            .map_err(|e| std::io::Error::other(format!("{e:#}")))?;
        self.file.flush()
    }
}
pub fn create_new(p: &Path) -> Result<GuardedFile> {
    let file = artifact_fd(p, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL)
        .with_context(|| format!("Exclusive create {}", p.display()))?;
    Ok(GuardedFile {
        file,
        path: p.to_owned(),
        written: 0,
    })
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
    Ok(serde_json::from_reader(BufReader::new(open_artifact(p)?))?)
}
pub fn free(root: &Path, min: u64, extra: u64) -> Result<u64> {
    check_output_path(root, None)?;
    let b = fs2::available_space(root)?;
    check_output_path(root, None)?;
    ensure!(
        b >= min
            .checked_mul(1 << 30)
            .and_then(|n| n.checked_add(extra))
            .context("Storage reserve overflow")?,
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
struct Lease {
    root: PathBuf,
    pinned: File,
    id: String,
    reserve_bytes: u64,
    artifact_cap: Option<u64>,
    job_cap: Option<u64>,
    charged: u64,
    external_pending: u64,
    lowest_free: AtomicU64,
    faulted: AtomicBool,
    smb: bool,
}
static LEASES: std::sync::Mutex<Vec<Lease>> = std::sync::Mutex::new(Vec::new());

/// Verify the active output lease and ensure an opened parent is on the same volume.
pub(crate) fn check_output_path(path: &Path, parent: Option<&File>) -> Result<()> {
    let leases = LEASES
        .lock()
        .map_err(|_| anyhow::anyhow!("Output lease lock failed"))?;
    check_leases(&leases, path, parent, 0, None)
}

// Latch directory replacement and I/O failures even for legacy uncapped jobs.
fn latch_output_fault(path: &Path) {
    if let Ok(leases) = LEASES.lock() {
        for lease in leases.iter().filter(|l| path.starts_with(&l.root)) {
            lease.faulted.store(true, Ordering::Relaxed);
        }
    }
}
pub(crate) fn check_directory_identity(path: &Path, pinned: &File) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    check_output_path(path, Some(pinned))?;
    let result = (|| -> Result<()> {
        let named = pinned_directory(path)?.metadata()?;
        let expected = pinned.metadata()?;
        ensure!(
            expected.is_dir() && named.dev() == expected.dev() && named.ino() == expected.ino(),
            "Output directory identity changed"
        );
        Ok(())
    })();
    if result.is_err() {
        latch_output_fault(path);
    }
    result
}

fn check_leases(
    leases: &[Lease],
    path: &Path,
    descriptor: Option<&File>,
    extra: u64,
    end: Option<u64>,
) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    for lease in leases.iter().filter(|lease| path.starts_with(&lease.root)) {
        ensure!(
            !lease.faulted.load(Ordering::Relaxed),
            "Output safety fault; stop this job and inspect storage before resuming"
        );
        if lease.job_cap.is_none() {
            if let (Some(cap), Some(end)) = (lease.artifact_cap, end) {
                ensure!(end <= cap, "Artifact exceeds configured byte limit ({cap})");
            }
        }
        let result = (|| -> Result<()> {
            verify_root(&lease.root, &lease.pinned, lease.smb)?;
            if let Some(descriptor) = descriptor {
                let opened = descriptor.metadata()?;
                ensure!(
                    opened.dev() == lease.pinned.metadata()?.dev(),
                    "Output descriptor crossed a different mounted filesystem"
                );
                if opened.is_file() {
                    let named = open_artifact(path)?.metadata()?;
                    ensure!(
                        opened.dev() == named.dev() && opened.ino() == named.ino(),
                        "Output file identity changed; result rejected"
                    );
                }
            }
            if let (Some(cap), Some(end)) = (lease.artifact_cap, end) {
                ensure!(end <= cap, "Artifact exceeds configured byte limit ({cap})");
            }
            if let Some(cap) = lease.job_cap {
                ensure!(
                    extra <= cap.saturating_sub(lease.charged),
                    "Job write allowance exhausted; partial artifacts retained"
                );
            }
            // An active child may consume its entire reserved file allowance. Do not
            // let another Rust writer or child consume that space first. This can
            // conservatively double-count bytes already written by a running child.
            let pending = if extra > 0 { lease.external_pending } else { 0 };
            let required = lease
                .reserve_bytes
                .checked_add(extra)
                .and_then(|n| n.checked_add(pending))
                .context("Storage reserve overflow")?;
            let free = fs2::available_space(&lease.root)?;
            lease.lowest_free.fetch_min(free, Ordering::Relaxed);
            ensure!(free >= required,
                "Insufficient output space for reserve and pending write; partial artifacts retained");
            verify_root(&lease.root, &lease.pinned, lease.smb)?;
            Ok(())
        })();
        if result.is_err() {
            lease.faulted.store(true, Ordering::Relaxed);
        }
        result?;
    }
    Ok(())
}

/// Return the strictest active per-file limit for these child output paths.
pub(crate) fn artifact_cap(paths: &[&Path]) -> Result<Option<u64>> {
    let leases = LEASES
        .lock()
        .map_err(|_| anyhow::anyhow!("Output lease lock failed"))?;
    Ok(leases
        .iter()
        .filter(|lease| paths.iter().any(|p| p.starts_with(&lease.root)))
        .filter_map(|lease| lease.artifact_cap)
        .min())
}

/// Reservation for pathname-based external writers. Charge their entire logical
/// output ceiling at launch, even on error or cancellation. Dropping the token
/// releases only the concurrent physical-space hold, never the cumulative charge.
/// This deliberately favors safe rejection over estimating unobserved writes.
pub(crate) struct ExternalReservation {
    holds: Vec<(String, u64)>,
}
impl Drop for ExternalReservation {
    fn drop(&mut self) {
        if let Ok(mut leases) = LEASES.lock() {
            for (id, bytes) in &self.holds {
                if let Some(lease) = leases.iter_mut().find(|l| &l.id == id) {
                    lease.external_pending -= *bytes;
                }
            }
        }
    }
}

pub(crate) fn reserve_external(paths: &[&Path]) -> Result<ExternalReservation> {
    let mut leases = LEASES
        .lock()
        .map_err(|_| anyhow::anyhow!("Output lease lock failed"))?;
    let mut holds = Vec::new();
    // Validate every reservation before mutating any lease. Duplicate output
    // paths are rejected rather than under-counting a child allowance.
    let unique: std::collections::BTreeSet<_> = paths.iter().copied().collect();
    ensure!(unique.len() == paths.len(), "Duplicate child output path");
    for lease in leases.iter() {
        let count = paths.iter().filter(|p| p.starts_with(&lease.root)).count();
        let Some(cap) = lease.artifact_cap.filter(|_| count > 0) else {
            continue;
        };
        let bytes = cap
            .checked_mul(u64::try_from(count)?)
            .context("Child allowance overflow")?;
        check_leases(std::slice::from_ref(lease), &lease.root, None, bytes, None)?;
        holds.push((lease.id.clone(), bytes));
    }
    for (id, bytes) in &holds {
        let lease = leases
            .iter_mut()
            .find(|l| &l.id == id)
            .expect("validated lease");
        if lease.job_cap.is_some() {
            lease.charged += *bytes;
        }
        lease.external_pending += *bytes;
    }
    Ok(ExternalReservation { holds })
}

pub struct RootLock {
    _lock: File,
    lease_id: String,
}
impl RootLock {
    pub(crate) fn faulted(&self) -> bool {
        LEASES.lock().map_or(true, |leases| {
            leases
                .iter()
                .find(|l| l.id == self.lease_id)
                .is_none_or(|l| l.faulted.load(Ordering::Relaxed))
        })
    }
    pub(crate) fn lowest_observed_free(&self) -> Option<u64> {
        LEASES
            .lock()
            .ok()?
            .iter()
            .find(|lease| lease.id == self.lease_id)
            .map(|lease| lease.lowest_free.load(Ordering::Relaxed))
    }
    pub(crate) fn budget_usage(&self) -> Result<Option<(u64, u64)>> {
        let leases = LEASES
            .lock()
            .map_err(|_| anyhow::anyhow!("Output lease lock failed"))?;
        let lease = leases
            .iter()
            .find(|l| l.id == self.lease_id)
            .context("Output lease missing")?;
        Ok(lease.job_cap.map(|cap| (lease.charged, cap)))
    }
}
impl Drop for RootLock {
    fn drop(&mut self) {
        if let Ok(mut leases) = LEASES.lock() {
            leases.retain(|lease| lease.id != self.lease_id);
        }
    }
}
#[cfg(test)]
pub fn lock_root(root: &Path) -> Result<RootLock> {
    lock_root_with_limits(root, 0, 0, false)
}
#[cfg(test)]
pub fn lock_root_with_limits(
    root: &Path,
    min_free_gib: u64,
    max_artifact_mib: u64,
    smb: bool,
) -> Result<RootLock> {
    lock_root_with_budget(root, min_free_gib, max_artifact_mib, 0, smb)
}
#[cfg(test)]
pub fn lock_root_with_budget(
    root: &Path,
    min_free_gib: u64,
    max_artifact_mib: u64,
    max_job_mib: u64,
    smb: bool,
) -> Result<RootLock> {
    lock_root_impl(root, min_free_gib, max_artifact_mib, max_job_mib, smb, None)
}
pub(crate) fn lock_configured_root(
    root: &Path,
    config: &crate::config::Config,
) -> Result<RootLock> {
    require_binding(
        root,
        config.output_require_smb,
        config.output_identity.as_ref(),
    )?;
    lock_root_impl(
        root,
        config.min_free_gib,
        config.max_artifact_mib,
        config.max_job_mib,
        config.output_require_smb,
        config.output_identity.as_ref(),
    )
}
fn lock_root_impl(
    root: &Path,
    min_free_gib: u64,
    max_artifact_mib: u64,
    max_job_mib: u64,
    smb: bool,
    identity: Option<&OutputIdentity>,
) -> Result<RootLock> {
    use fs2::FileExt;
    use std::os::fd::{AsRawFd, FromRawFd};
    let reserve_bytes = min_free_gib
        .checked_mul(1 << 30)
        .context("Storage reserve overflow")?;
    let cap_bytes = max_artifact_mib
        .checked_mul(1 << 20)
        .context("Artifact cap overflow")?;
    let artifact_cap = (cap_bytes != 0).then_some(cap_bytes);
    let job_bytes = max_job_mib
        .checked_mul(1 << 20)
        .context("Job cap overflow")?;
    let job_cap = (job_bytes != 0).then_some(job_bytes);
    ensure!(
        job_cap.is_none() || (cap_bytes > 0 && cap_bytes <= job_bytes),
        "Job allowance requires a positive artifact limit no greater than the job allowance"
    );
    let pinned = pinned_directory(root)?;
    verify_root(root, &pinned, smb)?;
    if let Some(identity) = identity {
        identity.check_pinned(root, &pinned)?;
    }
    // Open the sentinel relative to the already-verified directory descriptor.
    // A pathname rotation cannot redirect this creation to a replacement root.
    let name = std::ffi::CString::new(".organizer.lock")?;
    match fs::symlink_metadata(root.join(".organizer.lock")) {
        Ok(meta) => ensure!(
            meta.is_file() && !meta.file_type().is_symlink(),
            "Unsafe lock sentinel"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let fd = unsafe {
        libc::openat(
            pinned.as_raw_fd(),
            name.as_ptr(),
            libc::O_RDWR | libc::O_CREAT | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            0o600 as libc::c_int,
        )
    };
    if fd < 0 {
        return Err(std::io::Error::last_os_error()).context("Open output lock sentinel");
    }
    let f = unsafe { File::from_raw_fd(fd) };
    validate_artifact_file(&f)?;
    f.try_lock_exclusive()
        .context("Another organizer job holds this output root; retry after it finishes")?;
    verify_root(root, &pinned, smb)?;
    let lease_id = id();
    let mut leases = LEASES
        .lock()
        .map_err(|_| anyhow::anyhow!("Output lease lock failed"))?;
    ensure!(
        !leases
            .iter()
            .any(|l| root.starts_with(&l.root) || l.root.starts_with(root)),
        "Overlapping output roots cannot run concurrently"
    );
    leases.push(Lease {
        root: root.to_owned(),
        pinned,
        id: lease_id.clone(),
        reserve_bytes,
        artifact_cap,
        job_cap,
        charged: 0,
        external_pending: 0,
        lowest_free: AtomicU64::new(fs2::available_space(root)?),
        faulted: AtomicBool::new(false),
        smb,
    });
    Ok(RootLock { _lock: f, lease_id })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capped_child_reserves_space_without_a_job_cap() {
        let tmp = std::env::temp_dir().join(id());
        fs::create_dir(&tmp).unwrap();
        let root = tmp.canonicalize().unwrap();
        let lease = lock_root_with_limits(&root, 0, 1, false).unwrap();
        let file = root.join("child.wav");
        let reservation = reserve_external(&[&file]).unwrap();
        let pending = || {
            LEASES
                .lock()
                .unwrap()
                .iter()
                .find(|item| item.root == root)
                .unwrap()
                .external_pending
        };
        assert_eq!(pending(), 1 << 20);
        assert!(lease.budget_usage().unwrap().is_none());
        drop(reservation);
        assert_eq!(pending(), 0);
    }

    #[test]
    fn cumulative_budget_stops_multiple_writers_and_reservations() {
        let tmp = std::env::temp_dir().join(id());
        fs::create_dir(&tmp).unwrap();
        let root = tmp.canonicalize().unwrap();
        let lease = lock_root_with_budget(&root, 0, 1, 2, false).unwrap();
        let mut a = create_new(&root.join("a")).unwrap();
        let mut b = create_new(&root.join("b")).unwrap();
        a.write_all(&vec![0; 512 * 1024]).unwrap();
        b.write_all(&vec![0; 512 * 1024]).unwrap();
        let child = root.join("child");
        let token = reserve_external(&[child.as_path()]).unwrap();
        assert_eq!(lease.budget_usage().unwrap(), Some((2 << 20, 2 << 20)));
        drop(token);
        assert_eq!(lease.budget_usage().unwrap(), Some((2 << 20, 2 << 20)));
        assert!(a.write_all(b"x").is_err());
        assert!(lease.faulted());
        assert!(b.write_all(b"y").is_err());
        assert_eq!(fs::metadata(root.join("a")).unwrap().len(), 512 * 1024);
        drop(a);
        drop(b);
        drop(lease);
        fs::remove_dir_all(tmp).unwrap();
    }
    #[test]
    fn saved_binding_survives_serialization_rejects_replacement() {
        let tmp = std::env::temp_dir().join(id());
        fs::create_dir(&tmp).unwrap();
        let tmp = tmp.canonicalize().unwrap();
        let root = tmp.join("output");
        fs::create_dir(&root).unwrap();
        let identity = OutputIdentity::capture(&root, false).unwrap();
        let decoded: OutputIdentity = toml::from_str(&toml::to_string(&identity).unwrap()).unwrap();
        assert_eq!(identity, decoded);
        decoded.verify(&root, false).unwrap();
        fs::rename(&root, tmp.join("original")).unwrap();
        fs::create_dir(&root).unwrap();
        assert!(decoded.verify(&root, false).is_err());
        fs::remove_dir_all(tmp).unwrap();
    }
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
    fn active_output_lease_rejects_replaced_root_writes() {
        let base = std::env::temp_dir().join(id());
        let root = base.join("output");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let _lease = lock_root(&root).unwrap();
        fs::rename(&root, base.join("old")).unwrap();
        fs::create_dir(&root).unwrap();
        assert!(write_new(&root.join("unexpected"), b"no").is_err());
        assert!(dir(&root, Path::new("unexpected-dir")).is_err());
        assert!(free(&root, 0, 0).is_err());
        assert!(!root.join("unexpected").exists());
        assert!(!root.join("unexpected-dir").exists());
    }
    #[test]
    fn guarded_writer_rejects_cap_and_rotated_root() {
        let base = std::env::temp_dir().join(id());
        let root = base.join("output");
        fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let _lease = lock_root_with_limits(&root, 0, 1, false).unwrap();
        let mut out = create_new(&root.join("sample")).unwrap();
        out.write_all(&vec![7; 1024 * 1024]).unwrap();
        assert!(out.write_all(b"x").is_err());
        assert_eq!(
            fs::metadata(root.join("sample")).unwrap().len(),
            1024 * 1024
        );
        let mut next = create_new(&root.join("next")).unwrap();
        fs::rename(&root, base.join("old")).unwrap();
        fs::create_dir(&root).unwrap();
        assert!(next.write_all(b"blocked").is_err());
        assert!(next.sync_all().is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        assert_eq!(fs::metadata(base.join("old/next")).unwrap().len(), 0);
    }
    #[test]
    fn same_volume_parent_rotation_latches_even_without_budget() {
        let base = std::env::temp_dir().join(id());
        fs::create_dir(&base).unwrap();
        let root = base.canonicalize().unwrap();
        let lease = lock_root(&root).unwrap();
        let parent = dir(&root, Path::new("stage")).unwrap();
        let pinned = pinned_directory(&parent).unwrap();
        fs::rename(&parent, root.join("old-stage")).unwrap();
        fs::create_dir(&parent).unwrap();
        assert!(check_directory_identity(&parent, &pinned).is_err());
        assert!(lease.faulted());
        assert!(create_new(&parent.join("blocked")).is_err());
        assert!(!parent.join("blocked").exists());
        drop(lease);
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn storage_limit_overflow_and_reserve_fail_closed() {
        let root = std::env::temp_dir().join(id());
        fs::create_dir(&root).unwrap();
        let root = root.canonicalize().unwrap();
        assert!(lock_root_with_limits(&root, u64::MAX, 0, false).is_err());
        assert!(lock_root_with_limits(&root, 0, u64::MAX, false).is_err());
        let too_high = fs2::available_space(&root).unwrap() / (1 << 30) + 1;
        let _lease = lock_root_with_limits(&root, too_high, 0, false).unwrap();
        assert!(create_new(&root.join("blocked")).is_err());
        assert!(!root.join("blocked").exists());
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
