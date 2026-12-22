//! Read-only discovery, conditional range access and verified source caching. A mount is an input, never an output target.

use crate::{
    config::Config,
    dav_transport::{Body, Session},
    process, safety,
};
use anyhow::{ensure, Context, Result};
use reqwest::{Method, Url};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    #[default]
    Video,
    StillImage,
}
impl MediaKind {
    fn is_video(&self) -> bool {
        *self == Self::Video
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Media {
    #[serde(default, skip_serializing_if = "MediaKind::is_video")]
    pub kind: MediaKind,
    pub url: String,
    pub relative: String,
    pub etag: String,
    pub modified: String,
    pub bytes: Option<u64>,
    pub key: String,
    pub revision: String,
    pub reliable: bool,
}
impl Media {
    pub fn is_still(&self) -> bool {
        self.kind == MediaKind::StillImage
    }
    fn cache_filename(&self) -> &'static str {
        if self.is_still() {
            "source.image"
        } else {
            "source.video"
        }
    }
}
pub const MAX_STILL_BYTES: u64 = 128 * 1024 * 1024;
/// Pixel dimensions and capture evidence read from a verified original.
/// Standard WebDAV listings do not expose image dimensions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StillMetadata {
    pub width: u32,
    pub height: u32,
    pub camera_metadata: bool,
    pub screenshot_metadata: bool,
}
impl StillMetadata {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=16_384).contains(&self.width)
                && (1..=16_384).contains(&self.height)
                && u64::from(self.width) * u64::from(self.height) * 4 <= MAX_STILL_BYTES,
            "Unsupported still-image dimensions"
        );
        Ok(())
    }
}

#[derive(Debug)]
struct Entry {
    url: Url,
    collection: bool,
    etag: String,
    modified: String,
    bytes: Option<u64>,
    content_type: String,
}
#[derive(Clone)]
pub struct Dav {
    timeout: Duration,
    root: Url,
    user: String,
    secret: String,
}
impl Dav {
    #[cfg(test)]
    pub(crate) fn for_test(root: &str) -> Self {
        let root = Url::parse(root).unwrap();
        assert_eq!(root.host_str(), Some("127.0.0.1"));
        Self {
            root,
            timeout: Duration::from_secs(5),
            user: "synthetic".into(),
            secret: "test-only".into(),
        }
    }
    pub fn connect(c: &Config, cancel: &AtomicBool) -> Result<Self> {
        let mut root = Url::parse(&c.source).context("Enter WebDAV source URL")?;
        ensure!(
            root.scheme() == "https" || (root.scheme() == "http" && c.allow_http),
            "HTTPS required unless HTTP is explicitly enabled"
        );
        ensure!(
            root.username().is_empty()
                && root.password().is_none()
                && root.query().is_none()
                && root.fragment().is_none(),
            "No credentials, query or fragment in URL"
        );
        if !root.path().ends_with('/') {
            root = Url::parse(&format!("{}/", root.as_str()))?;
        }
        ensure!(!c.username.is_empty(), "WebDAV username missing");
        let port;
        let lookup = if c.use_internet_keychain {
            let protocol = match root.scheme() {
                "http" => "http",
                "https" => "htps",
                _ => unreachable!("checked source scheme"),
            };
            port = root
                .port_or_known_default()
                .context("WebDAV port missing")?
                .to_string();
            let trimmed = root.path().trim_end_matches('/');
            let path = if trimmed.is_empty() { "/" } else { trimmed };
            vec![
                "find-internet-password",
                "-s",
                root.host_str().context("WebDAV host missing")?,
                "-P",
                &port,
                "-r",
                protocol,
                "-p",
                path,
                "-a",
                &c.username,
                "-w",
            ]
        } else {
            vec![
                "find-generic-password",
                "-s",
                &c.keychain_service,
                "-a",
                &c.username,
                "-w",
            ]
        };
        let secret = process::short("/usr/bin/security", &lookup, cancel)
            .map_err(|_| anyhow::anyhow!("Matching WebDAV credential not available in Keychain"))?
            .stdout;
        let secret = secret.strip_suffix('\n').unwrap_or(&secret).to_owned();
        ensure!(!secret.is_empty(), "Empty WebDAV credential");
        Ok(Self {
            timeout: Duration::from_secs(1800),
            root,
            user: c.username.clone(),
            secret,
        })
    }
    fn relative(&self, u: &Url) -> Result<String> {
        ensure!(
            u.origin() == self.root.origin()
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none(),
            "WebDAV href outside configured origin"
        );
        let raw = u
            .path()
            .strip_prefix(self.root.path())
            .context("WebDAV href outside source root")?;
        let mut result = Vec::new();
        for segment in raw
            .trim_end_matches('/')
            .split('/')
            .filter(|s| !s.is_empty())
        {
            let s = percent_encoding::percent_decode_str(segment).decode_utf8()?;
            ensure!(
                s != "."
                    && s != ".."
                    && !s.contains('/')
                    && !s.contains('\\')
                    && !s.chars().any(char::is_control),
                "Unsafe encoded path component"
            );
            result.push(s.into_owned());
        }
        Ok(result.join("/"))
    }
    fn list(&self, u: &Url, depth: &str, cancel: &AtomicBool) -> Result<Vec<Entry>> {
        self.relative(u)?;
        let method = Method::from_bytes(b"PROPFIND")?;
        let session = Session::new(self.timeout.min(Duration::from_secs(60)))?;
        let request = session.client.request(method, u.clone())
            .basic_auth(&self.user, Some(&self.secret))
            .header("Depth", depth)
            .header("Content-Type", "application/xml")
            .body(r#"<d:propfind xmlns:d="DAV:"><d:prop><d:resourcetype/><d:getetag/><d:getlastmodified/><d:getcontentlength/><d:getcontenttype/></d:prop></d:propfind>"#);
        let mut r = session.send(request, cancel, None)?;
        ensure!(
            r.response.status().as_u16() == 207,
            "Expected HTTP 207; got {}",
            r.response.status()
        );
        let mut bytes = Vec::new();
        while let Some(chunk) = r.chunk(cancel, None)? {
            ensure!(
                chunk.len() <= 16 * 1024 * 1024 - bytes.len(),
                "WebDAV response too large"
            );
            bytes.extend_from_slice(&chunk);
        }
        let xml = String::from_utf8(bytes)?;
        let doc = roxmltree::Document::parse(&xml)?;
        let root = doc.root_element();
        ensure!(
            root.has_tag_name(("DAV:", "multistatus")),
            "Invalid WebDAV multistatus response"
        );
        let mut out = vec![];
        for response in root
            .children()
            .filter(|n| n.has_tag_name(("DAV:", "response")))
        {
            let href = response
                .children()
                .find(|n| n.has_tag_name(("DAV:", "href")))
                .and_then(|n| n.text())
                .context("WebDAV response missing href")?;
            let url = u.join(href)?;
            self.relative(&url)?;
            let mut e = Entry {
                url,
                collection: false,
                etag: String::new(),
                modified: String::new(),
                bytes: None,
                content_type: String::new(),
            };
            let mut got_type = false;
            for ps in response
                .children()
                .filter(|n| n.has_tag_name(("DAV:", "propstat")))
            {
                let status = ps
                    .children()
                    .find(|n| n.has_tag_name(("DAV:", "status")))
                    .and_then(|n| n.text())
                    .unwrap_or("");
                if status.split_whitespace().nth(1) != Some("200") {
                    continue;
                }
                if let Some(prop) = ps.children().find(|n| n.has_tag_name(("DAV:", "prop"))) {
                    for item in prop
                        .children()
                        .filter(|n| n.is_element() && n.tag_name().namespace() == Some("DAV:"))
                    {
                        match item.tag_name().name() {
                            "resourcetype" => {
                                got_type = true;
                                e.collection = item
                                    .children()
                                    .any(|n| n.has_tag_name(("DAV:", "collection")));
                            }
                            "getetag" => e.etag = item.text().unwrap_or("").into(),
                            "getlastmodified" => e.modified = item.text().unwrap_or("").into(),
                            "getcontentlength" => {
                                e.bytes = item.text().and_then(|s| s.parse().ok())
                            }
                            "getcontenttype" => e.content_type = item.text().unwrap_or("").into(),
                            _ => {}
                        }
                    }
                }
            }
            ensure!(
                got_type,
                "Missing successful resourcetype property for href"
            );
            out.push(e);
        }
        ensure!(!out.is_empty(), "WebDAV response contained no entries");
        Ok(out)
    }
    pub fn probe(&self, cancel: &AtomicBool) -> Result<()> {
        let entries = self.list(&self.root, "0", cancel)?;
        ensure!(
            entries
                .iter()
                .any(|e| e.collection && self.relative(&e.url).is_ok_and(|p| p.is_empty())),
            "Configured source is not a WebDAV collection"
        );
        Ok(())
    }
    #[cfg(test)]
    pub fn scan<F: FnMut(usize)>(&self, cancel: &AtomicBool, progress: F) -> Result<Vec<Media>> {
        self.scan_media(false, cancel, progress)
    }
    pub fn scan_media<F: FnMut(usize)>(
        &self,
        include_stills: bool,
        cancel: &AtomicBool,
        mut progress: F,
    ) -> Result<Vec<Media>> {
        let mut queue = VecDeque::from([self.root.clone()]);
        let mut visited = HashSet::new();
        let mut files = vec![];
        let mut file_urls = HashSet::new();
        let mut relative_paths = HashSet::new();
        while let Some(folder) = queue.pop_front() {
            safety::check_cancel(cancel)?;
            if !visited.insert(folder.path().trim_end_matches('/').to_owned()) {
                continue;
            }
            ensure!(visited.len() <= 100000, "Folder traversal limit exceeded");
            let entries = self.list(&folder, "1", cancel)?;
            ensure!(
                entries
                    .iter()
                    .filter(|e| e.collection
                        && e.url.path().trim_end_matches('/')
                            == folder.path().trim_end_matches('/'))
                    .count()
                    == 1,
                "Incomplete folder listing: missing or duplicate collection self response"
            );
            for e in entries {
                let rel = self.relative(&e.url)?;
                if rel.is_empty()
                    || e.url.path().trim_end_matches('/') == folder.path().trim_end_matches('/')
                {
                    continue;
                }
                let parent = self.relative(&folder)?;
                let child = if parent.is_empty() {
                    rel.as_str()
                } else {
                    rel.strip_prefix(format!("{parent}/").as_str())
                        .context("Depth 1 response returned an unrelated resource")?
                };
                ensure!(
                    !child.contains('/'),
                    "Depth 1 response returned a non-child resource"
                );
                if e.collection {
                    let mut u = e.url;
                    if !u.path().ends_with('/') {
                        u = Url::parse(&format!("{}/", u.as_str()))?;
                    }
                    queue.push_back(u);
                    continue;
                }
                let kind = if is_video(&rel, &e.content_type) {
                    MediaKind::Video
                } else if include_stills && is_still_image(&rel, &e.content_type) {
                    MediaKind::StillImage
                } else {
                    continue;
                };
                if !file_urls.insert(e.url.to_string()) {
                    continue;
                }
                ensure!(
                    relative_paths.insert(rel.clone()),
                    "Multiple WebDAV URLs decode to the same relative file path"
                );
                let key = safety::hash_bytes(e.url.as_str().as_bytes());
                let reliable =
                    e.etag.starts_with('"') && e.etag.ends_with('"') && e.etag.len() >= 2;
                let revision = safety::hash_bytes(
                    serde_json::to_string(&(
                        &e.etag,
                        &e.modified,
                        e.bytes,
                        if reliable {
                            String::new()
                        } else {
                            safety::id()
                        },
                    ))?
                    .as_bytes(),
                );
                files.push(Media {
                    kind,
                    url: e.url.to_string(),
                    relative: rel,
                    etag: e.etag,
                    modified: e.modified,
                    bytes: e.bytes,
                    key,
                    revision,
                    reliable,
                });
            }
            progress(files.len());
        }
        files.sort_by(|a, b| a.relative.cmp(&b.relative));
        Ok(files)
    }
    pub fn download<F: FnMut(f32)>(
        &self,
        m: &Media,
        dest: &Path,
        root: &Path,
        min: u64,
        cancel: &AtomicBool,
        mut progress: F,
    ) -> Result<()> {
        safety::validate_media(m)?;
        let u = Url::parse(&m.url)?;
        ensure!(
            self.relative(&u)? == m.relative,
            "Snapshot path does not match WebDAV URL"
        );
        let pinned_root = safety::pinned_directory(root)?;
        safety::free(root, min, m.bytes.unwrap_or(0))?;
        let cap = safety::artifact_cap(&[dest])?;
        let cap = if m.is_still() {
            Some(cap.unwrap_or(MAX_STILL_BYTES).min(MAX_STILL_BYTES))
        } else {
            cap
        };
        if let (Some(size), Some(limit)) = (m.bytes, cap) {
            ensure!(size <= limit, "Source cache exceeds configured artifact byte limit; choose streaming or a larger limit");
        }
        let session = Session::new(self.timeout)?;
        let mut req = session
            .client
            .get(u)
            .basic_auth(&self.user, Some(&self.secret))
            .header("Accept-Encoding", "identity");
        if m.reliable {
            req = req.header("If-Match", &m.etag);
        }
        let mut r = session.send(req, cancel, None)?;
        ensure!(
            r.response.status().as_u16() == 200,
            "GET failed: HTTP {}",
            r.response.status()
        );
        if m.reliable {
            let got = r
                .response
                .headers()
                .get("ETag")
                .and_then(|v| v.to_str().ok())
                .context("GET missing ETag; cannot verify source revision")?;
            ensure!(got == m.etag, "Source revision changed; rescan");
        }
        ensure!(
            r.response
                .headers()
                .get("Content-Encoding")
                .is_none_or(|v| v.to_str().ok() == Some("identity")),
            "Unexpected download encoding"
        );
        let announced = r.response.content_length();
        if let (Some(listed), Some(response)) = (m.bytes, announced) {
            ensure!(
                listed == response,
                "GET length differs from listed source size"
            );
        }
        let expected = m.bytes.or(announced);
        if let (Some(size), Some(limit)) = (expected, cap) {
            ensure!(
                size <= limit,
                "Source cache exceeds configured artifact byte limit"
            );
        }
        safety::free(root, min, expected.unwrap_or(0))?;
        safety::verify_root(root, &pinned_root, false)?;
        let mut f = safety::create_new(dest)?;
        let mut total = 0u64;
        while let Some(chunk) = r.chunk(cancel, None)? {
            let n = chunk.len();
            safety::verify_root(root, &pinned_root, false)?;
            let next_total = total
                .checked_add(n as u64)
                .context("Download size overflow")?;
            if let Some(size) = expected {
                ensure!(next_total <= size, "Download exceeds announced length");
            }
            if let Some(limit) = cap {
                ensure!(
                    next_total <= limit,
                    "Download exceeds configured artifact byte limit"
                );
            }
            safety::free(root, min, n as u64)?;
            f.write_all(&chunk)?;
            total = next_total;
            if let Some(size) = m.bytes.filter(|x| *x > 0) {
                progress((total as f32 / size as f32).min(1.));
            }
        }
        safety::check_cancel(cancel)?;
        f.sync_all()?;
        safety::check_cancel(cancel)?;
        safety::verify_root(root, &pinned_root, false)?;
        ensure!(total > 0, "Empty media download");
        if let Some(expected) = expected {
            ensure!(total == expected, "Download length mismatch");
        }
        Ok(())
    }
    pub fn verify(&self, m: &Media, cancel: &AtomicBool) -> Result<()> {
        safety::validate_media(m)?;
        let u = Url::parse(&m.url)?;
        ensure!(
            self.relative(&u)? == m.relative,
            "Snapshot path does not match WebDAV URL"
        );
        let e = self
            .list(&u, "0", cancel)?
            .into_iter()
            .find(|e| e.url.path() == u.path() && !e.collection)
            .context("Media no longer present")?;
        ensure!(
            e.etag == m.etag && e.modified == m.modified && e.bytes == m.bytes,
            "Source changed; rescan before processing"
        );
        Ok(())
    }
}
pub fn is_video(p: &str, content: &str) -> bool {
    content.starts_with("video/")
        || Path::new(p)
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|e| {
                matches!(
                    e.to_lowercase().as_str(),
                    "mp4"
                        | "mov"
                        | "m4v"
                        | "mkv"
                        | "avi"
                        | "webm"
                        | "mts"
                        | "m2ts"
                        | "mpg"
                        | "mpeg"
                        | "3gp"
                        | "wmv"
                        | "flv"
                        | "ts"
                )
            })
}
pub fn is_still_image(p: &str, content: &str) -> bool {
    matches!(
        content
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "image/jpeg" | "image/png" | "image/heic" | "image/heif" | "image/tiff" | "image/webp"
    ) || Path::new(p)
        .extension()
        .and_then(|x| x.to_str())
        .is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "jpg" | "jpeg" | "png" | "heic" | "heif" | "tif" | "tiff" | "webp"
            )
        })
}
pub fn mounted(c: &Config, m: &Media) -> Result<PathBuf> {
    let base = Path::new(&c.mounted_source).canonicalize()?;
    let rel = Path::new(&m.relative);
    safety::safe_relative(rel)?;
    let mut current = base.clone();
    for part in rel.components() {
        current.push(part.as_os_str());
        ensure!(
            !std::fs::symlink_metadata(&current)?
                .file_type()
                .is_symlink(),
            "Mounted source contains symlink"
        );
    }
    let p = current.canonicalize()?;
    ensure!(
        p.starts_with(&base) && p.is_file(),
        "Mounted media escaped root or is missing"
    );
    if let Some(n) = m.bytes {
        ensure!(
            std::fs::metadata(&p)?.len() == n,
            "Mounted file length mismatch"
        );
    }
    Ok(p)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn still_discovery_and_legacy_media_shape() {
        assert!(is_still_image("shot.PNG", "application/octet-stream"));
        assert!(is_still_image("capture", "image/jpeg"));
        assert!(!is_still_image("movie.mov", "video/quicktime"));
        assert!(!is_still_image("animated.gif", "image/gif"));
        let old = serde_json::json!({"url":"http://127.0.0.1/old.mp4","relative":"old.mp4","etag":"","modified":"","bytes":null,"key":"old","revision":"revision","reliable":false});
        let media: Media = serde_json::from_value(old.clone()).unwrap();
        assert_eq!(media.kind, MediaKind::Video);
        assert_eq!(serde_json::to_value(&media).unwrap(), old);
    }
    #[test]
    fn video_types() {
        assert!(is_video("test.MOV", ""));
        assert!(!is_video("test.jpg", "image/jpeg"));
    }
}
#[derive(Serialize, Deserialize)]
struct CacheReceipt {
    key: String,
    revision: String,
    sha256: String,
}
/// Read-only cache lookup shared by the preview and real media preparation.
/// Return the verified digest with the path so callers need not read the file again.
/// Never creates a directory or contacts PhotoPrism.
pub(crate) fn existing_cached_input(
    root: &Path,
    m: &Media,
    cancel: &AtomicBool,
) -> Result<Option<(PathBuf, String)>> {
    safety::validate_media(m)?;
    if !m.reliable {
        return Ok(None);
    }
    let Some(parent) = safety::existing_dir(root, &Path::new("cache").join(&m.key))? else {
        return Ok(None);
    };
    let mut entries = std::fs::read_dir(parent)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        safety::check_cancel(cancel)?;
        if !e.file_type()?.is_dir() {
            continue;
        }
        let p = e.path();
        let Ok(receipt) = safety::read_json::<CacheReceipt>(&p.join("receipt.json")) else {
            continue;
        };
        if receipt.key != m.key || receipt.revision != m.revision {
            continue;
        }
        let input = p.join(m.cache_filename());
        if std::fs::symlink_metadata(&input).is_ok_and(|meta| {
            meta.is_file()
                && !meta.file_type().is_symlink()
                && m.bytes.is_none_or(|n| n == meta.len())
        }) && safety::hash_artifact(&input, cancel).is_ok_and(|h| h == receipt.sha256)
        {
            return Ok(Some((input, receipt.sha256)));
        }
        safety::check_cancel(cancel)?;
    }
    Ok(None)
}
pub fn cached_input(
    c: &Config,
    root: &Path,
    dav: &Dav,
    m: &Media,
    cancel: &AtomicBool,
    progress: impl FnMut(f32),
) -> Result<(PathBuf, String)> {
    if let Some(input) = existing_cached_input(root, m, cancel)? {
        dav.verify(m, cancel)?;
        return Ok(input);
    }
    let path = safety::new_run(root, "cache", &m.key)?;
    let p = path.join(m.cache_filename());
    dav.download(m, &p, root, c.min_free_gib, cancel, progress)?;
    dav.verify(m, cancel)?;
    let sha256 = safety::hash_artifact(&p, cancel)?;
    safety::check_cancel(cancel)?;
    safety::json_new(
        &path.join("receipt.json"),
        &CacheReceipt {
            key: m.key.clone(),
            revision: m.revision.clone(),
            sha256: sha256.clone(),
        },
    )?;
    Ok((p, sha256))
}
/// Store a playback copy with its original filename for LaunchServices.
pub(crate) fn playback_cached_input(
    c: &Config,
    root: &Path,
    m: &Media,
    filename: &str,
    existing: Option<&(PathBuf, String)>,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32),
) -> Result<PathBuf> {
    safety::validate_media(m)?;
    ensure!(
        Path::new(filename).components().count() == 1,
        "Invalid playback filename"
    );
    if m.reliable {
        if let Some(parent) = safety::existing_dir(root, &Path::new("cache").join(&m.key))? {
            for entry in std::fs::read_dir(parent)? {
                safety::check_cancel(cancel)?;
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    continue;
                }
                let Ok(receipt) =
                    safety::read_json::<CacheReceipt>(&entry.path().join("receipt.json"))
                else {
                    continue;
                };
                let path = entry.path().join(filename);
                if receipt.key == m.key
                    && receipt.revision == m.revision
                    && safety::hash_artifact(&path, cancel).is_ok_and(|hash| hash == receipt.sha256)
                {
                    return Ok(path);
                }
            }
        }
    }
    let dir = safety::new_run(root, "cache", &m.key)?;
    let path = dir.join(filename);
    if let Some((source, hash)) = existing {
        use std::io::{Read, Write};
        let mut input = safety::open_artifact(source)?;
        let size = input.metadata()?.len();
        safety::free(root, c.min_free_gib, size)?;
        let mut output = safety::create_new(&path)?;
        let mut buffer = vec![0; 1024 * 1024];
        let mut copied = 0u64;
        loop {
            safety::check_cancel(cancel)?;
            let count = input.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            output.write_all(&buffer[..count])?;
            copied += count as u64;
            progress(copied as f32 / size.max(1) as f32);
        }
        output.sync_all()?;
        ensure!(
            copied == size && safety::hash_artifact(&path, cancel)? == *hash,
            "Playback copy changed"
        );
    } else {
        let dav = Dav::connect(c, cancel)?;
        dav.verify(m, cancel)?;
        dav.download(m, &path, root, c.min_free_gib, cancel, &mut progress)?;
        dav.verify(m, cancel)?;
    }
    let sha256 = safety::hash_artifact(&path, cancel)?;
    safety::json_new(
        &dir.join("receipt.json"),
        &CacheReceipt {
            key: m.key.clone(),
            revision: m.revision.clone(),
            sha256,
        },
    )?;
    Ok(path)
}
impl Dav {
    pub(crate) fn original_hashes(
        &self,
        m: &Media,
        cancel: &AtomicBool,
        mut progress: impl FnMut(f32),
    ) -> Result<(String, String)> {
        use sha1::{Digest, Sha1};
        use sha2::Sha256;

        let size = m
            .bytes
            .filter(|&n| n > 0)
            .context("Expected known, nonzero original size")?;
        safety::check_cancel(cancel)?;
        let mut response = self.range_get(m, None, false, cancel, None)?;
        let mut sha1 = Sha1::new();
        let mut sha256 = Sha256::new();
        let mut bytes_read = 0u64;
        while let Some(chunk) = response.chunk(cancel, None)? {
            let n = chunk.len();
            bytes_read = bytes_read
                .checked_add(n as u64)
                .context("Source size overflow")?;
            ensure!(bytes_read <= size, "Original exceeds expected length");
            sha1.update(&chunk);
            sha256.update(&chunk);
            progress((bytes_read as f64 / size as f64) as f32);
        }
        ensure!(bytes_read == size, "Incomplete original");
        Ok((hex::encode(sha1.finalize()), hex::encode(sha256.finalize())))
    }
    pub(crate) fn range_get(
        &self,
        m: &Media,
        range: Option<(u64, u64)>,
        head: bool,
        cancel: &AtomicBool,
        stop: Option<&AtomicBool>,
    ) -> Result<Body> {
        safety::validate_media(m)?;
        let url = Url::parse(&m.url)?;
        ensure!(
            self.relative(&url)? == m.relative && m.reliable,
            "Invalid direct-stream identity"
        );
        let size = m.bytes.context("Direct stream requires known size")?;
        let session = Session::new(self.timeout.min(Duration::from_secs(90)))?;
        let mut req = session
            .client
            .request(if head { Method::HEAD } else { Method::GET }, url)
            .basic_auth(&self.user, Some(&self.secret))
            .header("If-Match", &m.etag)
            .header("Accept-Encoding", "identity")
            .timeout(self.timeout.min(Duration::from_secs(90)));
        if let Some((a, b)) = range {
            ensure!(a <= b && b < size, "Invalid upstream byte range");
            req = req.header("Range", format!("bytes={a}-{b}"));
        }
        let r = session.send(req, cancel, stop)?;
        ensure!(
            r.response.status().as_u16() == if range.is_some() { 206 } else { 200 },
            "WebDAV did not honor conditional range request (HTTP {})",
            r.response.status()
        );
        ensure!(
            r.response
                .headers()
                .get("ETag")
                .and_then(|v| v.to_str().ok())
                == Some(m.etag.as_str()),
            "Stream source ETag changed or missing"
        );
        let expected = if let Some((a, b)) = range {
            let expected = format!("bytes {a}-{b}/{size}");
            ensure!(
                r.response
                    .headers()
                    .get("Content-Range")
                    .and_then(|v| v.to_str().ok())
                    == Some(expected.as_str()),
                "Incorrect Content-Range"
            );
            b - a + 1
        } else {
            size
        };
        ensure!(
            r.response
                .headers()
                .get("Content-Length")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                == Some(expected),
            "Missing or incorrect stream Content-Length"
        );
        ensure!(
            r.response.headers().get("Content-Encoding").is_none()
                || r.response
                    .headers()
                    .get("Content-Encoding")
                    .and_then(|v| v.to_str().ok())
                    == Some("identity"),
            "Unexpected stream encoding"
        );
        Ok(r)
    }
}

/// Verify the source identity before reading any image metadata or pixels.
pub fn verified_still_input(
    c: &Config,
    root: &Path,
    dav: &Dav,
    m: &Media,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32, &str),
) -> Result<(PathBuf, String, u64)> {
    ensure!(m.is_still() && !c.direct_stream, "Still-image processing requires mounted originals or explicit caching; no implicit direct-stream download");
    ensure!(
        m.bytes.is_none_or(|n| n > 0 && n <= MAX_STILL_BYTES),
        "Still image exceeds supported byte bound"
    );
    safety::free(root, c.min_free_gib, 0)?;
    dav.verify(m, cancel)?;
    let (input, cached_hash) = if c.mounted_source.is_empty() {
        let (path, hash) = cached_input(c, root, dav, m, cancel, |n| {
            progress(n * 0.2, "Caching image")
        })?;
        (path, Some(hash))
    } else {
        let p = mounted(c, m)?;
        ensure!(!p.starts_with(root), "Input overlaps output root");
        (p, None)
    };
    let len = std::fs::metadata(&input)?.len();
    ensure!(
        len > 0 && len <= MAX_STILL_BYTES,
        "Still image exceeds supported byte bound"
    );
    let hash = match cached_hash {
        Some(hash) => hash,
        None => safety::hash_file(&input, cancel)?,
    };
    if !c.mounted_source.is_empty() {
        let (_, expected) =
            dav.original_hashes(m, cancel, |n| progress(n * 0.2, "Verifying mounted image"))?;
        ensure!(
            expected == hash,
            "Mounted image differs from WebDAV original"
        );
    }
    Ok((input, hash, len))
}
