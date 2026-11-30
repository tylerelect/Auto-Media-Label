//! Read-only API adapter. No server mutation methods exist in this build.
use crate::{
    config::Config,
    process, review, safety,
    webdav::{Dav, Media},
};
use anyhow::{ensure, Context, Result};
use reqwest::{blocking::Client, Url};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use sha2::Sha256;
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
        let r = self
            .client
            .get(url)
            .bearer_auth(&self.token)
            .query(&[("q", query), ("count", count), ("merged", "false")])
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
        serde_json::from_str(&body).context("Unexpected PhotoPrism search schema")
    }
}
pub fn diagnose(c: &Config, cancel: &AtomicBool) -> Result<String> {
    let api = Api::connect(c, cancel)?;
    api.search("", "1")?;
    Ok("Authenticated read-only PhotoPrism search succeeded; no writes permitted".into())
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
    mut progress: impl FnMut(f32),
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
    let api = Api::connect(c, cancel)?;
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
    dav.verify(m)?;
    let mut response = dav.range_get(m, None, false)?;
    let mut h1 = Sha1::new();
    let mut h256 = Sha256::new();
    let mut n = 0u64;
    let mut buf = [0u8; 65536];
    let size = m.bytes.unwrap();
    loop {
        safety::check_cancel(cancel)?;
        let got = response.read(&mut buf)?;
        if got == 0 {
            break;
        }
        n = n.checked_add(got as u64).context("Source size overflow")?;
        ensure!(n <= size, "Source exceeded expected length");
        h1.update(&buf[..got]);
        h256.update(&buf[..got]);
        progress((n as f64 / size as f64 * 0.9) as f32);
    }
    ensure!(n == size, "Truncated source during API hash verification");
    let sha1 = hex::encode(h1.finalize());
    let sha256 = hex::encode(h256.finalize());
    dav.verify(m)?;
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
    let p = safety::new_run(root, "sync-previews", &m.key)?.join("preview.json");
    safety::json_new(
        &p,
        &json!({"media":m,"originals_path":path,"sha1":sha1,"sha256":sha256,"uid":uid,"proposed_labels":approved.labels,"classification_id":approved.classification_id,"read_only":true,"server_modified":false}),
    )?;
    progress(1.);
    Ok(p)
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
