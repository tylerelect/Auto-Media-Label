//! Read-only API adapter. No server mutation methods exist in this build.
use crate::{
    config::Config,
    process, review, safety,
    webdav::{Dav, Media},
};
use anyhow::{ensure, Context, Result};
use reqwest::{
    blocking::{Client, RequestBuilder},
    Url,
};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::Duration,
};
struct Api {
    base: Url,
    client: Client,
    token: String,
}
impl Api {
    fn connect(c: &Config, cancel: &AtomicBool) -> Result<Self> {
        let base =
            Url::parse(&c.api_base).context("Set full PhotoPrism API URL, ending /api/v1/")?;
        let source = Url::parse(&c.source)?;
        ensure!(base.origin()==source.origin()&&base.scheme()=="https"&&base.path().ends_with("/api/v1/")&&base.username().is_empty()&&base.password().is_none()&&base.query().is_none()&&base.fragment().is_none(),"API preview requires HTTPS, same origin as WebDAV, exact /api/v1/ suffix, no URL credentials");
        ensure!(
            !c.api_keychain_service.trim().is_empty(),
            "Set separate API token Keychain service"
        );
        let token = process::short(
            "/usr/bin/security",
            &[
                "find-generic-password",
                "-s",
                &c.api_keychain_service,
                "-a",
                &c.username,
                "-w",
            ],
            cancel,
        )
        .map_err(|_| anyhow::anyhow!("API read token not found in Keychain"))?
        .stdout;
        let token = token.trim_end_matches('\n').to_owned();
        ensure!(
            !token.is_empty() && !token.chars().any(char::is_whitespace),
            "Invalid API token"
        );
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()?;
        Ok(Self {
            base,
            client,
            token,
        })
    }
    fn search(&self, query: &str, count: &str) -> Result<Vec<Value>> {
        let url = self.base.join("photos")?;
        self.get_json(self.client.get(url).query(&[
            ("q", query),
            ("count", count),
            ("merged", "false"),
        ]))
    }

    fn labels(&self, uid: &str, path: &str, sha1: &str) -> Result<Vec<String>> {
        let photo: Value =
            self.get_json(self.client.get(self.base.join(&format!("photos/{uid}"))?))?;
        ensure!(
            photo["UID"].as_str() == Some(uid),
            "PhotoPrism returned a different record"
        );
        let files = photo["Files"]
            .as_array()
            .context("PhotoPrism record does not expose its files")?;
        ensure!(
            files
                .iter()
                .filter(|file| file["Root"].as_str() == Some("/")
                    && file["Name"].as_str() == Some(path)
                    && file["Hash"]
                        .as_str()
                        .is_some_and(|h| h.eq_ignore_ascii_case(sha1)))
                .count()
                == 1,
            "PhotoPrism record no longer matches the original file"
        );
        let labels = photo["Labels"]
            .as_array()
            .context("PhotoPrism record does not expose its labels")?;
        labels
            .iter()
            .map(|relation| {
                relation["Label"]["Name"]
                    .as_str()
                    .filter(|label| {
                        !label.trim().is_empty() && !label.chars().any(char::is_control)
                    })
                    .map(str::to_owned)
                    .context("Unexpected PhotoPrism label schema")
            })
            .collect()
    }

    fn get_json<T: DeserializeOwned>(&self, request: RequestBuilder) -> Result<T> {
        let r = request
            .bearer_auth(&self.token)
            .send()
            .map_err(|_| anyhow::anyhow!("Read-only PhotoPrism API request failed"))?;
        ensure!(
            r.status().is_success(),
            "PhotoPrism API returned HTTP {}",
            r.status()
        );
        let mut body = String::new();
        r.take(16 * 1024 * 1024 + 1).read_to_string(&mut body)?;
        ensure!(body.len() <= 16 * 1024 * 1024, "API result too large");
        serde_json::from_str(&body).context("Unexpected PhotoPrism response schema")
    }
}
pub fn diagnose(c: &Config, cancel: &AtomicBool) -> Result<String> {
    let api = Api::connect(c, cancel)?;
    api.search("", "1")?;
    Ok("Authenticated read-only PhotoPrism search succeeded; no writes permitted".into())
}

/// Source labels observed during an explicit read-only API preview of this
/// exact source revision. No API request or original download occurs in search.
pub fn saved_labels(root: &Path, media: &Media, cancel: &AtomicBool) -> Result<Vec<String>> {
    safety::validate_media(media)?;
    let Some(parent) = safety::existing_dir(root, &Path::new("sync-previews").join(&media.key))?
    else {
        return Ok(Vec::new());
    };
    let mut entries = std::fs::read_dir(parent)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| {
        (
            entry.metadata().and_then(|m| m.modified()).ok(),
            entry.file_name(),
        )
    });
    for entry in entries.into_iter().rev() {
        safety::check_cancel(cancel)?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let Ok(preview) = safety::read_json::<Value>(&entry.path().join("preview.json")) else {
            continue;
        };
        if preview["media"]["key"].as_str() != Some(&media.key)
            || preview["media"]["revision"].as_str() != Some(&media.revision)
            || preview["read_only"].as_bool() != Some(true)
            || preview["server_modified"].as_bool() != Some(false)
        {
            continue;
        }
        let mut labels: Vec<String> = serde_json::from_value(preview["existing_labels"].clone())?;
        labels.sort_unstable();
        labels.dedup();
        return Ok(labels);
    }
    Ok(Vec::new())
}
fn match_uid(rows: &[Value], path: &str, sha1: &str) -> Result<String> {
    let exact = rows
        .iter()
        .filter(|r| {
            r["FileName"].as_str() == Some(path)
                && r["Hash"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(sha1))
                && r["FileRoot"].as_str() == Some("/")
        })
        .collect::<Vec<_>>();
    ensure!(
        exact.len() == 1,
        "Expected exactly one matching originals file by full path and SHA1; found {}",
        exact.len()
    );
    let uid = exact[0]["UID"]
        .as_str()
        .context("Missing PhotoPrism photo UID")?;
    ensure!(
        (8..=64).contains(&uid.len()) && uid.bytes().all(|b| b.is_ascii_alphanumeric()),
        "Unexpected PhotoPrism UID"
    );
    Ok(uid.into())
}
pub fn preview(
    c: &Config,
    root: &Path,
    dav: &Dav,
    m: &Media,
    cancel: &AtomicBool,
    progress: impl FnMut(f32),
) -> Result<PathBuf> {
    preview_with_api(c, root, dav, m, cancel, progress, || {
        Api::connect(c, cancel)
    })
}
fn preview_with_api(
    c: &Config,
    root: &Path,
    dav: &Dav,
    m: &Media,
    cancel: &AtomicBool,
    mut progress: impl FnMut(f32),
    connect: impl FnOnce() -> Result<Api>,
) -> Result<PathBuf> {
    let approved = review::latest(root, m, cancel)?;
    ensure!(
        approved.labels.len() <= 100
            && approved.labels.iter().all(|l| !l.trim().is_empty()
                && l.chars().count() <= 100
                && !l.chars().any(char::is_control)),
        "Invalid local approved labels"
    );
    ensure!(
        !approved.labels.is_empty(),
        "Approve at least one local label before preview"
    );
    let api = connect()?;
    ensure!(
        m.reliable && m.bytes.is_some_and(|n| n > 0),
        "API matching requires known source size and strong ETag"
    );
    let path = if c.api_originals_prefix.is_empty() {
        m.relative.clone()
    } else {
        safety::safe_relative(Path::new(&c.api_originals_prefix))?;
        format!(
            "{}/{}",
            c.api_originals_prefix.trim_end_matches('/'),
            m.relative
        )
    };
    dav.verify(m, cancel)?;
    let (sha1, sha256) = dav.original_hashes(m, cancel, |p| progress(p * 0.9))?;
    dav.verify(m, cancel)?;
    let audio = crate::pipeline::artifacts(root, m, crate::pipeline::Stage::Audio)?
        .pop()
        .context("No current audio lineage")?;
    crate::pipeline::validate_saved(root, &audio, cancel)?;
    if let Some(local) = audio.artifact.detail["source_hash"].as_str() {
        ensure!(sha256==local,"Remote source hash differs from the original used for classification; no preview generated");
    }
    let rows = api.search(&format!("hash:{sha1}"), "100")?;
    ensure!(
        rows.len() < 100,
        "API search may be truncated; refusing ambiguous result"
    );
    let uid = match_uid(&rows, &path, &sha1)?;
    let existing = api.labels(&uid, &path, &sha1)?;
    let names: std::collections::HashSet<_> = existing
        .iter()
        .map(|label| label.trim().to_lowercase())
        .collect();
    let missing: Vec<_> = approved
        .labels
        .iter()
        .filter(|label| !names.contains(&label.trim().to_lowercase()))
        .collect();
    safety::check_cancel(cancel)?;
    let p = safety::new_run(root, "sync-previews", &m.key)?.join("preview.json");
    safety::json_new(
        &p,
        &json!({"media":m,"originals_path":path,"sha1":sha1,"sha256":sha256,"uid":uid,"proposed_labels":approved.labels,"existing_labels":existing,"missing_labels":missing,"classification_id":approved.classification_id,"read_only":true,"server_modified":false}),
    )?;
    progress(1.);
    Ok(p)
}
#[cfg(test)]
pub(crate) fn preview_for_test(
    c: &Config,
    root: &Path,
    dav: &Dav,
    m: &Media,
    cancel: &AtomicBool,
) -> Result<PathBuf> {
    preview_with_api(
        c,
        root,
        dav,
        m,
        cancel,
        |_| {},
        || {
            let base = Url::parse(&c.api_base)?;
            assert_eq!(base.host_str(), Some("127.0.0.1"));
            let client = Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(5))
                .build()?;
            Ok(Api {
                base,
                client,
                token: "synthetic-token".into(),
            })
        },
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_match() {
        let h = "a".repeat(40);
        let good = json!({"FileName":"a/x.mov","Hash":h,"FileRoot":"/","UID":"p123456789"});
        assert_eq!(
            match_uid(std::slice::from_ref(&good), "a/x.mov", &h).unwrap(),
            "p123456789"
        );
        assert!(match_uid(&[good.clone(), good.clone()], "a/x.mov", &h).is_err());
        assert!(match_uid(&[good], "b/x.mov", &h).is_err());
    }
}
