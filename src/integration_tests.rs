//! Synthetic integration tests use the same stage entry points as the GUI worker.
use crate::{config::Config, index, pipeline, safety, stream::Bridge, webdav::Dav};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires compiled native helper and macOS Vision runtime"]
fn real_synthetic_ocr_warmup_and_strict_recognition() -> anyhow::Result<()> {
    let helper = std::env::var("ORGANIZER_NATIVE_HELPER")?;
    let resolved = safety::resolve_executable(&helper)?;
    let cancel = AtomicBool::new(false);
    let warm = crate::process::warm_synthetic_ocr(&resolved, &cancel)?;
    let strict = crate::process::MediaSandbox::default().short(&helper, &["ocr-smoke"], &cancel)?;
    let warm: serde_json::Value = serde_json::from_str(&warm.stdout)?;
    let strict: serde_json::Value = serde_json::from_str(&strict.stdout)?;
    assert_eq!(warm, strict);
    assert_eq!(strict["recognized"], true);
    assert!(strict["lines"].as_u64().unwrap_or(0) > 0);
    Ok(())
}

struct Server {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Server {
    fn new(blob: Vec<u8>, fault: &'static str) -> Self {
        Self::serve(blob, fault, "organ%20%25.wav".into())
    }

    fn serve(blob: Vec<u8>, fault: &'static str, source_name: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/dav/", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (records, done) = (requests.clone(), stop.clone());
        let worker = thread::spawn(move || {
            let mut stalled_once = false;
            while !done.load(Ordering::Relaxed) {
                let (mut socket, _) = match listener.accept() {
                    Ok(v) => v,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => panic!("{e}"),
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(socket.try_clone().unwrap());
                let mut header = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap() == 0 {
                        break;
                    }
                    header.push_str(&line);
                    if line == "\r\n" {
                        break;
                    }
                }
                let length = header
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length: ")
                            .and_then(|v| v.parse::<usize>().ok())
                    })
                    .unwrap_or(0);
                reader.read_exact(&mut vec![0; length]).unwrap();
                records.lock().unwrap().push(header.clone());
                if header.is_empty() {
                    continue;
                }
                let mut words = header.split_whitespace();
                let method = words.next().unwrap();
                let path = words.next().unwrap();
                assert!(
                    ["PROPFIND", "GET", "HEAD"].contains(&method),
                    "Unexpected mutation: {method}"
                );
                if fault == "stall-propfind" && method == "PROPFIND" && !stalled_once {
                    stalled_once = true;
                    wait_for_disconnect(&mut socket, &done);
                    continue;
                }
                let (status, headers, body) = if path.starts_with("/api/v1/") {
                    use serde_json::json;
                    use sha1::{Digest, Sha1};
                    assert_eq!(method, "GET");
                    assert!(header
                        .to_lowercase()
                        .contains("authorization: bearer synthetic-token"));
                    let hash = hex::encode(Sha1::digest(&blob));
                    let uid = "p123456789";
                    let name = "organ %.wav";
                    let response = if path.starts_with("/api/v1/photos?") {
                        assert!(path.contains(&hash));
                        let exact = json!({"UID":uid,"FileName":name,"FileRoot":"/","Hash":hash});
                        if fault == "duplicate-api" {
                            json!([exact, exact])
                        } else {
                            json!([exact, {"UID":"p987654321","FileName":"elsewhere/organ %.wav","FileRoot":"/","Hash":hash}])
                        }
                    } else {
                        assert_eq!(path, "/api/v1/photos/p123456789");
                        json!({"UID":uid,"Labels":[{"Label":{"Name":"Organ"}}],
                            "Files":[{"Name":name,"Root":"/","Hash":if fault == "stale-api" { "bogus" } else { &hash }}]})
                    };
                    (
                        "200 OK",
                        "Content-Type: application/json\r\n".into(),
                        response.to_string().into_bytes(),
                    )
                } else if method == "PROPFIND" {
                    let names: Vec<_> = match fault {
                        "thousand-videos" => (0..1000).map(|i| format!("clip-{i}.mp4")).collect(),
                        "still-image" => vec!["caption.png".into()],
                        _ => vec![source_name.clone()],
                    };
                    let item = names.into_iter().map(|name| format!("<d:response><d:href>/dav/{name}</d:href><d:propstat><d:prop><d:resourcetype/><d:getetag>\"v1\"</d:getetag><d:getcontentlength>{}</d:getcontentlength><d:getcontenttype>{}</d:getcontenttype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>", blob.len(), if name.ends_with(".png") { "image/png" } else { "video/mp4" })).collect::<String>();
                    let collection = "<d:response><d:href>/dav/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>";
                    let content = if path == "/dav/" {
                        format!(
                            "{}{item}",
                            if fault == "missing-self" {
                                ""
                            } else {
                                collection
                            }
                        )
                    } else {
                        item
                    };
                    (
                        "207 Multi-Status",
                        String::new(),
                        format!("<d:multistatus xmlns:d=\"DAV:\">{content}</d:multistatus>")
                            .into_bytes(),
                    )
                } else {
                    assert!(header.to_lowercase().contains("if-match: \"v1\""));
                    let range = header.lines().find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("range: bytes=")
                            .map(str::to_owned)
                    });
                    let (a, b) = range
                        .as_ref()
                        .map(|r| {
                            let (a, b) = r.split_once('-').unwrap();
                            (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap())
                        })
                        .unwrap_or((0, blob.len() - 1));
                    let status = if range.is_some() && fault != "ignored-range" {
                        "206 Partial Content"
                    } else {
                        "200 OK"
                    };
                    let mut headers = if fault == "missing-etag" {
                        String::new()
                    } else {
                        format!(
                            "ETag: \"{}\"\r\n",
                            if fault == "changed-etag" { "v2" } else { "v1" }
                        )
                    };
                    if range.is_some() {
                        headers.push_str(&format!(
                            "Content-Range: bytes {}-{b}/{}\r\n",
                            if fault == "wrong-range" { a + 1 } else { a },
                            blob.len()
                        ));
                    }
                    (status, headers, blob[a..=b].to_vec())
                };
                let _ = write!(
                    socket,
                    "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                if fault == "stall-body" && method == "GET" && !stalled_once {
                    stalled_once = true;
                    let _ = socket.write_all(&body[..body.len().min(2)]);
                    wait_for_disconnect(&mut socket, &done);
                    continue;
                }
                if method != "HEAD" {
                    let body =
                        if fault == "truncated" && method == "GET" && path.starts_with("/dav/") {
                            &body[..body.len() / 2]
                        } else {
                            &body
                        };
                    let _ = socket.write_all(body);
                }
            }
        });
        Self {
            url,
            requests,
            stop,
            worker: Some(worker),
        }
    }
    fn dav(&self) -> Dav {
        Dav::for_test(&self.url)
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.worker.take().unwrap().join().unwrap();
    }
}
// Keep a deliberately incomplete response open until the client closes it.
// A deadline and server stop flag prevent a broken test from hanging forever.
fn wait_for_disconnect(socket: &mut std::net::TcpStream, stop: &AtomicBool) {
    socket
        .set_read_timeout(Some(Duration::from_millis(50)))
        .unwrap();
    let start = Instant::now();
    let mut byte = [0];
    while !stop.load(Ordering::Relaxed) && start.elapsed() < Duration::from_secs(10) {
        match socket.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock
                        | std::io::ErrorKind::TimedOut
                        | std::io::ErrorKind::Interrupted
                ) =>
            {
                continue
            }
            Err(_) => break,
        }
    }
}

fn wait_for_request(records: &Mutex<Vec<String>>, prefix: &str) {
    let start = Instant::now();
    loop {
        if records
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.starts_with(prefix))
        {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(3),
            "mock did not receive request"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn stalled_discovery_cancels_and_reconnects() {
    let server = Server::new(b"synthetic source".to_vec(), "stall-propfind");
    let dav = server.dav();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = cancel.clone();
    let records = server.requests.clone();
    let trigger = thread::spawn(move || {
        wait_for_request(&records, "PROPFIND ");
        thread::sleep(Duration::from_millis(150));
        flag.store(true, Ordering::Relaxed);
        Instant::now()
    });
    let error = dav.scan(&cancel, |_| {}).unwrap_err();
    let cancelled_at = trigger.join().unwrap();
    assert!(cancelled_at.elapsed() < Duration::from_secs(2));
    assert!(error.to_string().contains("Cancelled"), "{error:#}");
    cancel.store(false, Ordering::Relaxed);
    assert_eq!(dav.scan(&cancel, |_| {}).unwrap().len(), 1);
}

#[test]
fn stalled_download_cancels_without_publishing_cache_receipt() {
    let server = Server::new(b"synthetic source bytes".to_vec(), "stall-body");
    let dav = server.dav();
    let cancel = Arc::new(AtomicBool::new(false));
    let media = dav.scan(&cancel, |_| {}).unwrap().remove(0);
    let root = output();
    let mut c = Config::default();
    c.min_free_gib = 0;
    let flag = cancel.clone();
    let records = server.requests.clone();
    let trigger = thread::spawn(move || {
        wait_for_request(&records, "GET ");
        thread::sleep(Duration::from_millis(250));
        flag.store(true, Ordering::Relaxed);
        Instant::now()
    });
    let result = crate::webdav::cached_input(&c, &root, &dav, &media, &cancel, |_| {});
    let cancelled_at = trigger.join().unwrap();
    assert!(cancelled_at.elapsed() < Duration::from_secs(2));
    assert!(result.unwrap_err().to_string().contains("Cancelled"));
    cancel.store(false, Ordering::Relaxed);
    assert!(crate::webdav::existing_cached_input(&root, &media, &cancel)
        .unwrap()
        .is_none());
    let (fresh, hash) =
        crate::webdav::cached_input(&c, &root, &dav, &media, &cancel, |_| {}).unwrap();
    assert_eq!(fs::read(fresh).unwrap(), b"synthetic source bytes");
    assert_eq!(hash, safety::hash_bytes(b"synthetic source bytes"));
}

#[test]
fn stalled_range_bridge_finish_interrupts_body_and_idle_client() {
    let server = Server::new(b"synthetic source bytes".to_vec(), "stall-body");
    let dav = server.dav();
    let cancel = Arc::new(AtomicBool::new(false));
    let media = dav.scan(&cancel, |_| {}).unwrap().remove(0);
    let bridge = Bridge::start(&dav, &media, cancel.clone()).unwrap();
    // This connection sends nothing; shutdown must also interrupt header reads.
    let _idle = std::net::TcpStream::connect(("127.0.0.1", bridge.port)).unwrap();
    let mut client = std::net::TcpStream::connect(("127.0.0.1", bridge.port)).unwrap();
    let path = reqwest::Url::parse(&bridge.url).unwrap();
    write!(
        client,
        "GET {} HTTP/1.1\r\nHost: localhost\r\nRange: bytes=0-4\r\n\r\n",
        path.path()
    )
    .unwrap();
    wait_for_request(&server.requests, "GET ");
    let started = Instant::now();
    bridge.finish().unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    let mut response = dav
        .range_get(&media, Some((0, 4)), false, &cancel, None)
        .unwrap();
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk(&cancel, None).unwrap() {
        data.extend_from_slice(&chunk);
    }
    assert_eq!(data, b"synth");
}

fn output() -> PathBuf {
    let p = std::env::temp_dir().join(format!("organizer-integration-{}", safety::id()));
    fs::create_dir(&p).unwrap();
    p.canonicalize().unwrap()
}

#[test]
#[ignore = "requires explicitly approved local clips and installed native models"]
fn real_pilot_labels_use_fresh_stage_artifacts() -> anyhow::Result<()> {
    use anyhow::{ensure, Context};
    use serde_json::{json, Value};

    let source =
        PathBuf::from(std::env::var_os("ORGANIZER_PILOT_INPUT").context(
            "Set ORGANIZER_PILOT_INPUT to a directory of explicitly approved test clips",
        )?);
    let requested = std::env::var("ORGANIZER_PILOT_FILES").ok().map(|files| {
        files
            .split(',')
            .map(str::trim)
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>()
    });
    if let Some(files) = &requested {
        for name in files {
            ensure!(
                std::path::Path::new(name)
                    .file_name()
                    .and_then(|s| s.to_str())
                    == Some(name.as_str())
                    && fs::symlink_metadata(source.join(name))
                        .is_ok_and(|m| m.file_type().is_file()),
                "Requested pilot file is missing or is not a regular file: {name}"
            );
        }
    }
    let vision_model = match std::env::var("ORGANIZER_PILOT_BACKEND").as_deref() {
        Ok("oMLX") => crate::config::VisionModel::default(),
        Ok("llama.cpp") | Err(_) => crate::config::VisionModel {
            backend: "llama.cpp".into(),
            server: std::env::var("ORGANIZER_PILOT_LLAMA_SERVER")?,
            weights: std::env::var("ORGANIZER_PILOT_VISION_WEIGHTS")?,
            projector: std::env::var("ORGANIZER_PILOT_VISION_PROJECTOR")?,
            ..Default::default()
        },
        Ok(_) => anyhow::bail!("ORGANIZER_PILOT_BACKEND must be oMLX or llama.cpp"),
    };
    let root = output();
    let c = Config {
        native_helper: std::env::var("ORGANIZER_NATIVE_HELPER")?,
        vision_model,
        ..Default::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    println!("Pilot output: {}", root.display());
    println!("{}", crate::vlm::diagnose(&c.vision_model, &cancel)?);
    let mut clips = fs::read_dir(source)?.collect::<std::io::Result<Vec<_>>>()?;
    clips.sort_by_key(|entry| entry.file_name());
    let mut count = 0;
    let mut errors = Vec::new();
    let mut model_runs = 0;
    for clip in clips {
        let path = clip.path();
        if requested.as_ref().is_some_and(|files| {
            !clip
                .file_name()
                .to_str()
                .is_some_and(|name| files.contains(name))
        }) {
            continue;
        }
        let Some(extension) = path.extension().and_then(|ext| ext.to_str()) else {
            continue;
        };
        if !clip.file_type()?.is_file()
            || !matches!(extension.to_ascii_lowercase().as_str(), "mp4" | "mov")
        {
            continue;
        }
        count += 1;
        let name = clip.file_name();
        let out = safety::dir(&root, std::path::Path::new(&name))?;
        println!("Pilot clip {name:?}");
        let source_hash = safety::hash_file(&path, &cancel)?;
        let server = Server::serve(fs::read(&path)?, "", format!("clip.{extension}"));
        let dav = server.dav();
        let media = dav
            .scan(&cancel, |_| {})?
            .pop()
            .context("Missing pilot clip")?;
        let mut summary = serde_json::Map::new();
        let mut run = |stage: &str, work: &mut dyn FnMut() -> anyhow::Result<Value>| {
            let result = work().unwrap_or_else(|error| {
                errors.push(format!("{name:?} {stage}: {error:#}"));
                json!({"error": format!("{error:#}")})
            });
            println!(
                "{name:?} {stage}: {}",
                result
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("validated")
            );
            summary.insert(stage.to_owned(), result);
        };
        let validate = |saved: &pipeline::Saved| pipeline::validate_saved(&out, saved, &cancel);
        run("audio", &mut || {
            let saved =
                pipeline::audio(&c, &out, &dav, &media, false, &cancel, |_, _| {}, || Ok(()))?;
            validate(&saved)?;
            Ok(json!({"path": saved.path, "details": saved.artifact.detail}))
        });
        run("transcript", &mut || {
            let saved = pipeline::transcript(&c, &out, &media, false, &cancel, |_, _| {})?;
            validate(&saved)?;
            Ok(json!({"path": saved.path, "details": saved.artifact.detail}))
        });
        crate::whisper_worker::release()?;
        run("vision", &mut || {
            let saved = crate::vision::analyze(&c, &out, &dav, &media, &cancel, false, |_, _| {})?;
            validate(&saved)?;
            let report: Value = safety::read_json(&saved.path.join("vision.json"))?;
            ensure!(
                report["classifier_available"] == true && report["ocr_available"] == true,
                "Apple Vision object and text recognition must both run"
            );
            match report["local_model_status"].as_str() {
                Some("complete") => model_runs += 1,
                Some("skipped") => (),
                _ => anyhow::bail!("Qwen did not complete: {}", report["local_model"]),
            }
            Ok(json!({
                "path": saved.path, "frame_count": report["frames"].as_array().map(Vec::len),
                "model_status": report["local_model_status"], "model": report["local_model"],
            }))
        });
        run("ocr", &mut || {
            let saved = crate::ocr::analyze(&c, &out, &dav, &media, &cancel, false, |_, _| {})?;
            validate(&saved)?;
            Ok(json!({"path": saved.path, "details": saved.artifact.detail}))
        });
        run("classification", &mut || {
            let saved = pipeline::classify(&c, &out, &media, false, &cancel, |_, _| {})?;
            validate(&saved)?;
            let report: Value = safety::read_json(&saved.path.join("classification.json"))?;
            println!(
                "{name:?}: category={} tags={}",
                report["primary_category"], report["tags"]
            );
            ensure!(
                report["audio_engine"] == "complete",
                "Apple SoundAnalysis produced no windows"
            );
            Ok(json!({
                "path": saved.path, "category": report["primary_category"], "tags": report["tags"],
                "short_form": report["sf_status"], "short_form_basis": report["sf_basis"],
            }))
        });
        ensure!(
            safety::hash_file(&path, &cancel)? == source_hash,
            "Original changed"
        );
        safety::json_new(&out.join("pilot-result.json"), &summary)?;
    }
    ensure!(count > 0, "No supported clips were tested");
    if let Some(files) = requested {
        ensure!(
            count == files.len(),
            "Some requested files have unsupported formats"
        );
    }
    ensure!(model_runs > 0, "Qwen did not run on any clip");
    ensure!(
        errors.is_empty(),
        "{} stage failures: {}",
        errors.len(),
        errors.join(" | ")
    );
    Ok(())
}

#[test]
fn dav_scan_bridge_and_revision_validation() {
    let blob = b"synthetic source bytes".to_vec();
    let server = Server::new(blob.clone(), "");
    let dav = server.dav();
    let cancel = Arc::new(AtomicBool::new(false));
    dav.probe(&cancel).unwrap();
    let media = dav.scan(&cancel, |_| {}).unwrap();
    assert_eq!(media[0].relative, "organ %.wav");
    let bridge = Bridge::start(&dav, &media[0], cancel).unwrap();
    let client = reqwest::blocking::Client::builder()
        .no_proxy()
        .build()
        .unwrap();
    let response = client
        .get(&bridge.url)
        .header("Range", "bytes=3-7")
        .send()
        .unwrap();
    assert_eq!(response.status().as_u16(), 206);
    assert_eq!(response.bytes().unwrap().as_ref(), &blob[3..8]);
    assert_eq!(
        client
            .get(format!("{}-wrong", bridge.url))
            .send()
            .unwrap()
            .status()
            .as_u16(),
        404
    );
    assert_eq!(
        client
            .get(&bridge.url)
            .header("Range", "bytes=99-")
            .send()
            .unwrap()
            .status()
            .as_u16(),
        416
    );
    bridge.finish().unwrap();
    assert!(server
        .requests
        .lock()
        .unwrap()
        .iter()
        .any(|r| r.starts_with("GET") && r.to_lowercase().contains("authorization: basic ")));
}
#[test]
fn dav_rejects_incomplete_listing_and_bad_range_responses() {
    let cancel = AtomicBool::new(false);
    for fault in [
        "missing-self",
        "ignored-range",
        "missing-etag",
        "changed-etag",
        "wrong-range",
    ] {
        let server = Server::new(b"synthetic".to_vec(), fault);
        let dav = server.dav();
        let media = dav.scan(&cancel, |_| {});
        if fault == "missing-self" {
            assert!(media.is_err());
        } else {
            assert!(
                dav.range_get(&media.unwrap()[0], Some((0, 2)), false, &cancel, None)
                    .is_err(),
                "{fault}"
            );
        }
    }
}
#[test]
fn default_whisper_arguments_match_requested_command() {
    let c = Config::default();
    let args = c.whisper_settings.args().unwrap();
    for (flag, value) in [
        ("--language", "en"),
        ("--beam-size", "12"),
        ("--max-context", "128"),
        ("--temperature", "0"),
        ("--vad-threshold", "0.35"),
        ("--vad-min-silence-duration-ms", "400"),
        ("--vad-speech-pad-ms", "300"),
    ] {
        assert!(args.windows(2).any(|v| v == [flag, value]), "{flag}");
    }
    for flag in ["--suppress-nst", "--vad"] {
        assert!(args.iter().any(|v| v == flag));
    }
    assert!(c.whisper.ends_with("/whisper.cpp/build/bin/whisper-cli"));
    assert!(c
        .whisper_settings
        .model
        .ends_with("/whisper.cpp/models/ggml-large-v3.bin"));
    assert!(c
        .whisper_settings
        .vad_model
        .ends_with("/whisper.cpp/models/ggml-silero-v6.2.0.bin"));
    let example: Config = toml::from_str(include_str!("../config.example.toml")).unwrap();
    assert_eq!(
        serde_json::to_value(example).unwrap(),
        serde_json::to_value(c).unwrap()
    );
    let custom: Config = toml::from_str(
        "whisper='custom-cli'\n[whisper_settings]\nmodel='custom.bin'\nvad=false\nbeam=3",
    )
    .unwrap();
    assert_eq!(custom.whisper, "custom-cli");
    assert_eq!(custom.whisper_settings.beam, 3);
    assert!(!custom.whisper_settings.vad);
}
#[test]
fn storage_probe_reports_all_thousand_tiny_videos_without_downloading() {
    let server = Server::new(vec![0], "thousand-videos");
    let dav = server.dav();
    let cancel = Arc::new(AtomicBool::new(false));
    let media = dav.scan(&cancel, |_| {}).unwrap();
    assert_eq!(media.len(), 1000);
    let selected = media.iter().map(|m| m.key.clone()).collect();
    let mut observed = std::collections::HashSet::new();
    let mut progress_events = 0;
    let result = crate::storage_plan::probe_selected(
        &Config::default(),
        &dav,
        &media,
        &selected,
        &cancel,
        |i, total| {
            assert_eq!((i, total), (progress_events, 1000));
            progress_events += 1;
        },
        |m, probe| {
            assert!(probe.video_seconds.is_none() && probe.audio_seconds.is_none());
            assert!(observed.insert(m.key.clone()));
        },
    )
    .unwrap();
    assert_eq!(result, (0, 1000));
    assert_eq!(observed, selected);
    assert!(server
        .requests
        .lock()
        .unwrap()
        .iter()
        .all(|r| r.starts_with("PROPFIND ")));
}

#[test]
#[ignore = "requires FFmpeg, FFprobe and loopback"]
fn real_media_storage_probe_only_reads_bounded_ranges() {
    let root = output();
    let source = root.join("probe.mp4");
    let c = Config::default();
    let cancel = Arc::new(AtomicBool::new(false));
    crate::process::short(
        &c.ffmpeg,
        &[
            "-nostdin",
            "-n",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=640x360:r=24:d=2",
            "-c:v",
            "mpeg4",
            "-movflags",
            "+faststart",
            source.to_str().unwrap(),
        ],
        &cancel,
    )
    .unwrap();
    let original = fs::read(&source).unwrap();
    let server = Server::new(original.clone(), "");
    let dav = server.dav();
    let media = dav.scan(&cancel, |_| {}).unwrap().remove(0);
    let meta = crate::storage_plan::probe_video(&c, &dav, &media, &cancel).unwrap();
    assert_eq!(meta.video_seconds, Some(2.));
    assert_eq!(meta.audio_seconds, None);
    let requested: u64 = server
        .requests
        .lock()
        .unwrap()
        .iter()
        .filter(|request| request.starts_with("GET "))
        .map(|request| {
            let range = request
                .lines()
                .find_map(|line| {
                    line.to_ascii_lowercase()
                        .strip_prefix("range: bytes=")
                        .map(str::to_owned)
                })
                .expect("metadata GET must use a byte range");
            let (start, end) = range.split_once('-').unwrap();
            end.parse::<u64>().unwrap() - start.parse::<u64>().unwrap() + 1
        })
        .sum();
    assert!(requested > 0 && requested < original.len() as u64 && requested <= 4 * 1024 * 1024);
    assert_eq!(fs::read(&source).unwrap(), original);
}

#[test]
#[ignore = "requires real FFmpeg and FFprobe; run cargo test real_media -- --ignored"]
fn real_media_audio_cache_and_direct_stream() {
    let root = output();
    let source = root.join("synthetic.mp4");
    let c = Config {
        min_free_gib: 0,
        ..Config::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    crate::process::short(
        &c.ffmpeg,
        &[
            "-nostdin",
            "-n",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=s=160x120:r=5:d=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=523:sample_rate=16000:duration=1",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
            source.to_str().unwrap(),
        ],
        &cancel,
    )
    .unwrap();
    let original = fs::read(&source).unwrap();
    let server = Server::new(original.clone(), "");
    let dav = server.dav();
    let media = dav.scan(&cancel, |_| {}).unwrap().remove(0);
    for direct in [false, true] {
        let dest = output();
        let config = Config {
            direct_stream: direct,
            ..c.clone()
        };
        let saved = pipeline::audio(
            &config,
            &dest,
            &dav,
            &media,
            false,
            &cancel,
            |_, _| {},
            || Ok(()),
        )
        .unwrap();
        pipeline::validate_saved(&dest, &saved, &cancel).unwrap();
        assert!((saved.artifact.duration - 1.).abs() < 0.25);
        let hash = safety::hash_file(&saved.path.join("audio.wav"), &cancel).unwrap();
        let reused = pipeline::audio(
            &config,
            &dest,
            &dav,
            &media,
            false,
            &cancel,
            |_, _| {},
            || Ok(()),
        )
        .unwrap();
        assert_eq!(saved.path, reused.path);
        let forced = pipeline::audio(
            &config,
            &dest,
            &dav,
            &media,
            true,
            &cancel,
            |_, _| {},
            || Ok(()),
        )
        .unwrap();
        assert_ne!(saved.path, forced.path);
        assert_eq!(
            safety::hash_file(&saved.path.join("audio.wav"), &cancel).unwrap(),
            hash
        );
        assert_eq!(dest.join("cache").exists(), !direct);
    }
    assert_eq!(fs::read(source).unwrap(), original);
}

fn seed_audio(root: &std::path::Path) -> crate::webdav::Media {
    let url = "http://127.0.0.1/synthetic/silence.wav".to_owned();
    let m = crate::webdav::Media {
        kind: crate::webdav::MediaKind::Video,
        key: safety::hash_bytes(url.as_bytes()),
        url,
        relative: "silence.wav".into(),
        etag: String::new(),
        modified: String::new(),
        bytes: None,
        revision: safety::hash_bytes(b"synthetic revision"),
        reliable: false,
    };
    seed_audio_for(root, m)
}
fn seed_audio_for(root: &std::path::Path, m: crate::webdav::Media) -> crate::webdav::Media {
    seed_audio_bytes(root, m, include_bytes!("../fixtures/silence.wav"))
}

fn seed_audio_bytes(
    root: &std::path::Path,
    m: crate::webdav::Media,
    wav: &[u8],
) -> crate::webdav::Media {
    let path = safety::new_run(root, "audio", &m.key).unwrap();
    safety::write_new(&path.join("audio.wav"), wav).unwrap();
    let duration = crate::wav::samples(&path.join("audio.wav")).unwrap() as f64 / 16000.;
    safety::write_new(&path.join("source.json"), b"{\"synthetic\":true}").unwrap();
    let files = ["audio.wav", "source.json"]
        .into_iter()
        .map(|name| {
            (
                name.into(),
                safety::hash_file(&path.join(name), &AtomicBool::new(false)).unwrap(),
            )
        })
        .collect();
    let a = pipeline::Artifact {
        stage: "audio".into(),
        key: m.key.clone(),
        revision: m.revision.clone(),
        fingerprint: "synthetic".into(),
        parent: String::new(),
        id: path.file_name().unwrap().to_str().unwrap().into(),
        duration,
        files,
        detail: serde_json::json!({}),
    };
    safety::json_new(&path.join("manifest.json"), &a).unwrap();
    m
}

#[cfg(unix)]
#[test]
fn whisper_without_version_transcribes_and_detects_executable_changes() {
    use std::os::unix::fs::PermissionsExt;
    let root = output();
    let model = root.join("model.bin");
    safety::write_new(&model, b"synthetic test model").unwrap();
    let exe = root.join("whisper-cli");
    let mut c = Config {
        min_free_gib: 0,
        whisper: exe.to_str().unwrap().into(),
        ..Config::default()
    };
    c.whisper_settings.model = model.to_str().unwrap().into();
    c.whisper_settings.vad_model = model.to_str().unwrap().into();
    // The synthetic CLI has no inference capability for the >8 decoder probe.
    c.whisper_settings.beam = 8;
    c.whisper_settings.gpu = false; // Explicit CPU selection for this synthetic executable.
    let thermal = root.join("thermal-helper");
    safety::write_new(
        &thermal,
        br#"#!/bin/sh
[ "$1" = thermal ] || exit 1
printf 'nominal\n'
"#,
    )
    .unwrap();
    fs::set_permissions(&thermal, fs::Permissions::from_mode(0o700)).unwrap();
    c.native_helper = thermal.to_str().unwrap().into();
    let flags = c.whisper_settings.args().unwrap().join(" ");
    let script = format!(
        r#"#!/bin/sh
if [ "$1" = "--help" ]; then
  printf '%s\n' '{flags} --file --output-txt --output-srt --output-file --print-progress --duration'
  exit 0
fi
if [ "$1" = "--version" ]; then exit 99; fi
while [ "$#" -gt 0 ]; do
  if [ "$1" = "--output-file" ]; then shift; base="$1"; fi
  shift
done
[ -n "$base" ] || exit 98
set -C
: > "$base.txt" && : > "$base.srt" || exit 97
printf 'whisper_print_timings\n' >&2
"#
    );
    safety::write_new(&exe, script.as_bytes()).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o700)).unwrap();
    let cancel = AtomicBool::new(false);
    // Startup should succeed without running inference or hashing the model.
    // This fixture only writes output when an explicit output path is supplied.
    assert_eq!(
        crate::thermal::state(&c.native_helper, &cancel).unwrap(),
        crate::thermal::State::Nominal
    );
    assert!(pipeline::whisper_preflight(&c, &cancel).is_ok());
    assert!(!pipeline::whisper_batch_supported(&c, &cancel).unwrap());
    let mut wrong_checksum = c.clone();
    wrong_checksum.whisper_settings.expected_sha256 = "0".repeat(64);
    assert!(pipeline::whisper_preflight(&wrong_checksum, &cancel).is_ok());
    let media = seed_audio(&root);
    let error = pipeline::transcript(&wrong_checksum, &root, &media, false, &cancel, |_, _| {})
        .unwrap_err();
    assert!(error.to_string().contains("Model SHA-256 mismatch"));
    let mut missing_vad = c.clone();
    missing_vad.whisper_settings.vad_model = root.join("missing-vad.bin").to_str().unwrap().into();
    assert!(pipeline::whisper_preflight(&missing_vad, &cancel)
        .unwrap_err()
        .to_string()
        .contains("Missing or empty model"));
    let before = pipeline::whisper_profile(&c, &cancel).unwrap().1;
    let saved = pipeline::transcript(&c, &root, &media, false, &cancel, |_, _| {}).unwrap();
    assert_eq!(saved.artifact.detail["empty_requires_review"], true);
    assert_eq!(
        pipeline::transcript(&c, &root, &media, false, &cancel, |_, _| {})
            .unwrap()
            .path,
        saved.path
    );
    let mut alternate = c.whisper_settings.clone();
    alternate.beam = 3;
    let profile = root.join("alternate.toml");
    safety::write_new(&profile, toml::to_string(&alternate).unwrap().as_bytes()).unwrap();
    c.benchmark_profile = profile.to_str().unwrap().into();
    let benchmark = pipeline::benchmark(&c, &root, &media, &cancel, |_, _| {}).unwrap();
    let comparison: serde_json::Value =
        safety::read_json(&benchmark.join("comparison.json")).unwrap();
    assert_eq!(
        comparison["profiles"][0]["audio_id"],
        comparison["profiles"][1]["audio_id"]
    );
    assert_eq!(comparison["profiles"][1]["settings"]["beam"], 3);
    assert!(
        benchmark.join("current/sample.srt").is_file()
            && benchmark.join("alternate/sample.srt").is_file()
    );
    // Only the synthetic executable is changed; committed output remains intact.
    std::fs::OpenOptions::new()
        .append(true)
        .open(&exe)
        .unwrap()
        .write_all(b"\n# changed build\n")
        .unwrap();
    assert_ne!(before, pipeline::whisper_profile(&c, &cancel).unwrap().1);
    let changed = pipeline::transcript(&c, &root, &media, false, &cancel, |_, _| {}).unwrap();
    assert_ne!(changed.path, saved.path);
    pipeline::validate_saved(&root, &saved, &cancel).unwrap();
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires local Whisper large-v3 and Silero models, Metal, FFmpeg, and macOS speech synthesis"]
fn real_whisper_batch_matches_isolated_speech_followed_by_silence() {
    let root = output();
    let config = Config {
        min_free_gib: 0,
        native_helper: std::env::var("ORGANIZER_NATIVE_HELPER")
            .expect("Set compiled Swift helper path"),
        ..Config::default()
    };
    let cancel = AtomicBool::new(false);
    assert!(
        matches!(
            crate::thermal::state(&config.native_helper, &cancel).unwrap(),
            crate::thermal::State::Nominal | crate::thermal::State::Fair
        ),
        "Run the synthetic Whisper comparison after the Mac cools"
    );
    let voice = root.join("spoken.aiff");
    let wav = root.join("spoken.wav");
    crate::process::short(
        "/usr/bin/say",
        &[
            "-o",
            voice.to_str().unwrap(),
            "This is a recording about mountain trails and hiking.",
        ],
        &cancel,
    )
    .unwrap();
    crate::process::short(
        "ffmpeg",
        &[
            "-nostdin",
            "-n",
            "-v",
            "error",
            "-i",
            voice.to_str().unwrap(),
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "pcm_s16le",
            wav.to_str().unwrap(),
        ],
        &cancel,
    )
    .unwrap();
    let silence = seed_audio(&root);
    let url = "http://127.0.0.1/synthetic/spoken.wav".to_owned();
    let speech = seed_audio_bytes(
        &root,
        crate::webdav::Media {
            key: safety::hash_bytes(url.as_bytes()),
            url,
            relative: "spoken.wav".into(),
            ..silence.clone()
        },
        &fs::read(wav).unwrap(),
    );
    assert!(pipeline::whisper_batch_supported(&config, &cancel).unwrap());
    let started = std::time::Instant::now();
    crate::whisper_worker::FORCE_CLI.set(true);
    let mut isolated = Vec::new();
    for file in [&speech, &silence] {
        isolated
            .push(pipeline::transcript(&config, &root, file, true, &cancel, |_, _| {}).unwrap());
    }
    crate::whisper_worker::FORCE_CLI.set(false);
    *crate::whisper_worker::SESSION.lock().unwrap() = Default::default();
    let isolated_time = started.elapsed();
    let started = std::time::Instant::now();
    let pooled = pipeline::transcripts(
        &config,
        &root,
        &[&speech, &silence],
        true,
        &cancel,
        |_, _, _| {},
    )
    .unwrap()
    .into_iter()
    .collect::<anyhow::Result<Vec<_>>>()
    .unwrap();
    println!(
        "Two isolated jobs: {isolated_time:.2?}; one two-file group: {:.2?}",
        started.elapsed()
    );
    let count = pooled[0].artifact.detail["cue_count"].as_u64().unwrap();
    assert!(count > 0, "Synthetic speech did not produce a transcript");
    assert_eq!(pooled[1].artifact.detail["cue_count"], 0);
    let log = fs::read_to_string(pooled[0].path.join("whisper.log")).unwrap();
    assert_eq!(
        log.lines()
            .filter(|line| line.contains("loading model from"))
            .count(),
        1
    );
    for (single, grouped) in isolated.iter().zip(&pooled) {
        pipeline::validate_saved(&root, grouped, &cancel).unwrap();
        assert_eq!(grouped.artifact.detail["model_load_group_size"], 2);
        if crate::whisper_worker::executable(
            &safety::executable_hash(&config.whisper, &cancel).unwrap(),
        )
        .is_none()
        {
            assert_eq!(single.artifact.fingerprint, grouped.artifact.fingerprint);
        }
        assert_eq!(
            single.artifact.files["transcript.txt"],
            grouped.artifact.files["transcript.txt"]
        );
        assert_eq!(
            single.artifact.files["transcript.srt"],
            grouped.artifact.files["transcript.srt"]
        );
    }
    let reused = pipeline::transcripts(
        &config,
        &root,
        &[&speech, &silence],
        false,
        &cancel,
        |_, _, _| {},
    )
    .unwrap()
    .into_iter()
    .collect::<anyhow::Result<Vec<_>>>()
    .unwrap();
    assert!(reused.iter().zip(pooled).all(|(a, b)| a.path == b.path));
    if crate::whisper_worker::executable(
        &safety::executable_hash(&config.whisper, &cancel).unwrap(),
    )
    .is_some()
    {
        let next = pipeline::transcript(&config, &root, &speech, true, &cancel, |_, _| {}).unwrap();
        assert_eq!(next.artifact.detail["retained_context"], true);
        assert_eq!(
            next.artifact.files["transcript.srt"],
            isolated[0].artifact.files["transcript.srt"]
        );
        assert!(!fs::read_to_string(next.path.join("whisper.log"))
            .unwrap()
            .contains("loading model from"));
    }
}

#[test]
#[ignore = "requires configured Whisper models, Metal, and ORGANIZER_NATIVE_HELPER"]
fn real_native_transcription_classification_and_review() {
    let root = output();
    let media = seed_audio(&root);
    let c = Config {
        min_free_gib: 0,
        native_helper: std::env::var("ORGANIZER_NATIVE_HELPER")
            .expect("Set compiled Swift helper path"),
        ..Config::default()
    };
    let cancel = AtomicBool::new(false);
    let started = std::time::Instant::now();
    let result = pipeline::whisper_preflight(&c, &cancel).unwrap();
    assert!(result.contains("Whisper --help passed"));
    println!("Whisper startup check passed in {:.2?}", started.elapsed());
    let transcript = pipeline::transcript(&c, &root, &media, false, &cancel, |_, _| {}).unwrap();
    pipeline::validate_saved(&root, &transcript, &cancel).unwrap();
    assert_eq!(
        transcript.artifact.detail["settings"]["vad_threshold"],
        serde_json::json!(c.whisper_settings.vad_threshold)
    );
    let benchmark = pipeline::benchmark(&c, &root, &media, &cancel, |_, _| {}).unwrap();
    let value: serde_json::Value = safety::read_json(&benchmark.join("benchmark.json")).unwrap();
    assert_eq!(value["not_full_transcript"], true);
    let tags = pipeline::classify(&c, &root, &media, false, &cancel, |_, _| {}).unwrap();
    pipeline::validate_saved(&root, &tags, &cancel).unwrap();
    let (id, _) = crate::review::suggestions(&root, &media, &cancel).unwrap();
    crate::review::save(
        &root,
        &media,
        &id,
        "Synthetic fixture",
        "Test only",
        &cancel,
    )
    .unwrap();
    assert_eq!(
        crate::review::latest(&root, &media, &cancel)
            .unwrap()
            .labels,
        vec!["Synthetic fixture"]
    );
    assert_eq!(
        pipeline::artifacts(&root, &media, pipeline::Stage::Transcript)
            .unwrap()
            .len(),
        1
    );
    println!("Retained native integration artifacts: {}", root.display());
}

#[test]
fn stage_storage_observation_counts_only_new_runs_and_retained_files() {
    let root = output();
    let media = seed_audio(&root);
    let existing = safety::new_run(&root, "cache", &media.key).unwrap();
    safety::write_new(&existing.join("source.video"), b"previous cache").unwrap();
    let snapshot = crate::storage_observation::Snapshot::capture(&root, &media, "ocr").unwrap();
    let run = safety::new_media_run(&root, "ocr", &media).unwrap();
    safety::write_new(&run.join("samples.jsonl"), b"12345").unwrap();
    let frames = safety::dir(&root, &run.strip_prefix(&root).unwrap().join("frames")).unwrap();
    safety::write_new(&frames.join("retained.png"), b"123").unwrap();
    let cache = safety::new_run(&root, "cache", &media.key).unwrap();
    safety::write_new(&cache.join("source.video"), b"1234567").unwrap();
    let observation = snapshot.finish().unwrap();
    assert_eq!(observation.stage_new_runs, 1);
    assert_eq!(observation.stage_retained.files, 2);
    assert_eq!(observation.stage_retained.logical, 8);
    assert_eq!(observation.cache_new_runs, 1);
    assert_eq!(observation.cache_retained.logical, 7);
    assert_eq!(
        fs::read(existing.join("source.video")).unwrap(),
        b"previous cache"
    );
    let reuse = crate::storage_observation::Snapshot::capture(&root, &media, "ocr")
        .unwrap()
        .finish()
        .unwrap();
    assert_eq!(reuse.stage_retained.logical, 0);
    assert_eq!(reuse.cache_retained.logical, 0);
    // Old terminal records must deserialize without supplemental measurements.
    let end: crate::journal::End =
        serde_json::from_str(r#"{"attempt":"legacy","state":"validated","detail":"old"}"#).unwrap();
    assert!(end.storage.is_none());
}

#[test]
fn scan_and_job_recovery_preserve_prior_records() {
    let root = output();
    let media = seed_audio(&root);
    crate::index::save_scan(&root, "synthetic", std::slice::from_ref(&media)).unwrap();
    let loaded = crate::index::load_scan(&root, "synthetic").unwrap();
    assert_eq!(loaded[0].key, media.key);
    assert_eq!(
        crate::index::changes(&loaded, &loaded).unwrap(),
        (0, 0, 1, 0)
    );
    assert_eq!(crate::index::changes(&loaded, &[]).unwrap(), (0, 0, 0, 1));
    let interrupted = crate::journal::Attempt::begin(&root, &media, "audio", false).unwrap();
    assert_eq!(
        crate::journal::report(&root).unwrap()["interrupted_or_invalid"],
        1
    );
    interrupted
        .finish("no_audio", "Synthetic no-audio result")
        .unwrap();
    assert!(crate::journal::known_no_audio(&root, &media).unwrap());
    let mut changed = media.clone();
    changed.revision = safety::hash_bytes(b"changed source");
    assert!(!crate::journal::known_no_audio(&root, &changed).unwrap());
    // A corrupt latest snapshot blocks loading and remains available for inspection.
    let corrupt = root.join("scans").join("zz-corrupt.json");
    safety::write_new(&corrupt, b"incomplete JSON").unwrap();
    assert!(crate::index::load_scan(&root, "synthetic").is_err());
    assert_eq!(fs::read(corrupt).unwrap(), b"incomplete JSON");
    assert_eq!(fs::read_dir(root.join("scans")).unwrap().count(), 2);
}

#[test]
fn photo_preview_reads_existing_labels_and_rejects_identity_changes() {
    for fault in ["", "duplicate-api", "stale-api"] {
        use serde_json::json;
        let root = output();
        let server = Server::new(b"synthetic original".to_vec(), fault);
        let dav = server.dav();
        let cancel = AtomicBool::new(false);
        let media = seed_audio_for(&root, dav.scan(&cancel, |_| {}).unwrap().remove(0));
        let config = Config {
            api_base: server.url.replace("/dav/", "/api/v1/"),
            ..Config::default()
        };
        let audio = pipeline::artifacts(&root, &media, pipeline::Stage::Audio)
            .unwrap()
            .remove(0);
        let path = safety::new_run(&root, "metadata", &media.key).unwrap();
        let classification = path.join("classification.json");
        safety::json_new(&classification, &json!({"tags":[]})).unwrap();
        let id = path.file_name().unwrap().to_str().unwrap().to_owned();
        let manifest = pipeline::Artifact {
            stage: "metadata".into(),
            key: media.key.clone(),
            revision: media.revision.clone(),
            fingerprint: "synthetic".into(),
            parent: audio.artifact.id,
            id: id.clone(),
            duration: 2.,
            files: [(
                "classification.json".into(),
                safety::hash_artifact(&classification, &cancel).unwrap(),
            )]
            .into(),
            detail: json!({}),
        };
        safety::json_new(&path.join("manifest.json"), &manifest).unwrap();
        crate::review::save(&root, &media, &id, "organ\nMusic session", "", &cancel).unwrap();

        let result = crate::photoprism::preview_for_test(&config, &root, &dav, &media, &cancel);
        if fault.is_empty() {
            let preview: serde_json::Value = safety::read_json(&result.unwrap()).unwrap();
            assert_eq!(preview["existing_labels"], json!(["Organ"]));
            assert_eq!(preview["missing_labels"], json!(["Music session"]));
            assert_eq!(preview["server_modified"], false);
        } else {
            let expected = if fault == "duplicate-api" {
                "found 2"
            } else {
                "no longer matches"
            };
            assert!(result.unwrap_err().to_string().contains(expected));
            assert!(!root.join("sync-previews").exists());
        }
        let requests = server.requests.lock().unwrap();
        assert!(requests
            .iter()
            .any(|r| r.starts_with("GET /api/v1/photos?")));
        assert!(requests
            .iter()
            .all(|r| r.starts_with("PROPFIND ") || r.starts_with("GET ")));
    }
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires FFmpeg and macOS media sandbox"]
fn real_media_detects_output_directory_rotation() {
    let root = output();
    let active = root.join("active");
    let archived = root.join("archived");
    fs::create_dir(&active).unwrap();
    let wav = active.join("output.wav");
    let mut rotated = false;
    let sandbox = crate::process::MediaSandbox {
        outputs: &[&wav],
        ..Default::default()
    };
    let args = [
        "-nostdin",
        "-n",
        "-v",
        "error",
        "-re",
        "-f",
        "lavfi",
        "-i",
        "anullsrc",
        "-t",
        "2",
        "-progress",
        "pipe:1",
        wav.to_str().unwrap(),
    ]
    .map(str::to_owned);
    let result = sandbox.run_guarded(
        "ffmpeg",
        &args,
        &AtomicBool::new(false),
        Duration::from_secs(15),
        |line| {
            if !rotated && line == "progress=continue" {
                fs::rename(&active, &archived).unwrap();
                fs::create_dir(&active).unwrap();
                rotated = true;
            }
        },
        || Ok(()),
    );
    assert!(rotated);
    let error = result.unwrap_err();
    assert!(
        format!("{error:#}").contains("Output directory identity changed"),
        "{error:#}"
    );
    assert_eq!(fs::read_dir(&active).unwrap().count(), 0);
    assert!(archived.join("output.wav").is_file());
}

#[cfg(target_os = "macos")]
#[test]
fn media_sandbox_limits_writes_and_network_to_this_job() {
    use crate::process::MediaSandbox;
    let root = output();
    let source = root.join("original.wav");
    let dest = root.join("new.wav");
    let stray = root.join("stray.wav");
    safety::write_new(&source, b"original").unwrap();
    let cancel = AtomicBool::new(false);
    let sandbox = MediaSandbox {
        outputs: &[&dest],
        bridge_port: None,
    };
    let output = sandbox.short("/bin/sh", &[
        "-c", r#"printf 'output' > "$1" || exit 1; if printf 'bad' > "$2"; then exit 2; fi; if printf 'bad' > "$3"; then exit 3; fi; exit 0"#,
        "sh", dest.to_str().unwrap(), source.to_str().unwrap(), stray.to_str().unwrap()
    ], &cancel);
    assert!(output.is_ok());
    assert_eq!(fs::read(&dest).unwrap(), b"output");
    assert_eq!(fs::read(&source).unwrap(), b"original");
    assert!(!stray.exists());
    assert!(sandbox
        .short("/bin/sh", &["-c", "exit 0"], &cancel)
        .is_err());
    assert!(MediaSandbox::default()
        .short("/bin/sh", &["-c", "/usr/bin/true & wait $!"], &cancel)
        .is_err());

    let allowed = TcpListener::bind("127.0.0.1:0").unwrap();
    let denied = TcpListener::bind("127.0.0.1:0").unwrap();
    let allowed_port = allowed.local_addr().unwrap().port();
    let denied_port = denied.local_addr().unwrap().port();
    let connect = |sandbox: MediaSandbox<'_>, port: u16| {
        sandbox.short(
            "/usr/bin/nc",
            &["-z", "-G", "1", "127.0.0.1", &port.to_string()],
            &cancel,
        )
    };
    assert!(connect(MediaSandbox::default(), allowed_port).is_err());
    let bridge = || MediaSandbox {
        bridge_port: Some(allowed_port),
        ..Default::default()
    };
    assert!(connect(bridge(), allowed_port).is_ok());
    assert!(connect(bridge(), denied_port).is_err());
}

#[cfg(unix)]
#[test]
fn lock_and_manifests_reject_linked_files() {
    use std::os::unix::fs::symlink;
    let root = output();
    let source = root.join("original.json");
    safety::write_new(&source, b"{}").unwrap();
    let manifest = root.join("manifest.json");
    fs::hard_link(&source, &manifest).unwrap();
    assert!(safety::read_json::<serde_json::Value>(&manifest).is_err());
    let lock = root.join(".organizer.lock");
    fs::hard_link(&source, &lock).unwrap();
    assert!(safety::lock_root(&root).is_err());
    symlink(&source, root.join("symlink.json")).unwrap();
    assert!(safety::read_json::<serde_json::Value>(&root.join("symlink.json")).is_err());
    assert_eq!(fs::read(source).unwrap(), b"{}");
}

#[test]
#[ignore = "requires an explicitly supplied PhotoPrism config and cached credentials"]
fn live_read_only_webdav_library_scan() {
    let path = std::env::var_os("ORGANIZER_LIVE_CONFIG").expect("Set ORGANIZER_LIVE_CONFIG");
    let config: Config = toml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let cancel = AtomicBool::new(false);
    let media = Dav::connect(&config, &cancel)
        .unwrap()
        .scan(&cancel, |_| {})
        .unwrap();
    let (bytes, unknown) = crate::library::known_source_bytes(media.iter());
    println!(
        "Read-only WebDAV scan: {} videos; {}; {unknown} sizes unknown",
        media.len(),
        crate::library::source_size(bytes),
    );
    assert!(!media.is_empty(), "Live source contains no videos");
}

#[cfg(target_os = "macos")]
#[test]
fn mounted_audio_rejects_a_same_length_source_mismatch() {
    let mount = output();
    let out = output();
    let server = Server::new(b"real".to_vec(), "");
    let dav = server.dav();
    let cancel = Arc::new(AtomicBool::new(false));
    let media = dav.scan(&cancel, |_| {}).unwrap().remove(0);
    let source = mount.join(&media.relative);
    safety::write_new(&source, b"fake").unwrap();
    let c = Config {
        mounted_source: mount.to_str().unwrap().to_owned(),
        ffmpeg: "/usr/bin/true".into(),
        ffprobe: "/usr/bin/true".into(),
        ..Config::default()
    };
    // The mount identity check runs before any conversion or output allocation.
    let result = pipeline::audio(&c, &out, &dav, &media, false, &cancel, |_, _| {}, || Ok(()));
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("Mounted original differs"));
    assert_eq!(fs::read(source).unwrap(), b"fake");
    assert!(!out.join("audio").exists());
}

#[test]
fn truncated_original_cannot_be_verified_or_cached() {
    let root = output();
    let server = Server::new(b"synthetic original".to_vec(), "truncated");
    let dav = server.dav();
    let cancel = AtomicBool::new(false);
    let media = dav.scan(&cancel, |_| {}).unwrap().remove(0);
    assert!(dav.original_hashes(&media, &cancel, |_| {}).is_err());
    let config = Config {
        min_free_gib: 0,
        ..Config::default()
    };
    assert!(crate::webdav::cached_input(&config, &root, &dav, &media, &cancel, |_| {}).is_err());
    let cache = root.join("cache").join(&media.key);
    for entry in fs::read_dir(cache).unwrap() {
        assert!(!entry.unwrap().path().join("receipt.json").exists());
    }
}

#[test]
fn review_exports_music_transcripts_from_existing_classifications() {
    let root = output();
    let cancel = AtomicBool::new(false);
    let media = seed_audio(&root);
    let audio = pipeline::artifacts(&root, &media, pipeline::Stage::Audio)
        .unwrap()
        .remove(0);
    let transcript = safety::new_run(&root, "transcripts", &media.key).unwrap();
    let text = b"Mostly speech\n";
    let srt = b"1\n00:00:00,000 --> 00:00:02,000\nMostly speech\n";
    safety::write_new(&transcript.join("transcript.txt"), text).unwrap();
    safety::write_new(&transcript.join("transcript.srt"), srt).unwrap();
    let transcript_id = transcript.file_name().unwrap().to_str().unwrap().to_owned();
    let transcript_manifest = pipeline::Artifact {
        stage: "transcripts".into(),
        key: media.key.clone(),
        revision: media.revision.clone(),
        fingerprint: "legacy-transcript".into(),
        parent: audio.artifact.id,
        id: transcript_id.clone(),
        duration: 2.,
        files: ["transcript.txt", "transcript.srt"]
            .into_iter()
            .map(|name| {
                (
                    name.into(),
                    safety::hash_artifact(&transcript.join(name), &cancel).unwrap(),
                )
            })
            .collect(),
        detail: serde_json::json!({}),
    };
    safety::json_new(&transcript.join("manifest.json"), &transcript_manifest).unwrap();
    let path = safety::new_run(&root, "metadata", &media.key).unwrap();
    safety::json_new(
        &path.join("classification.json"),
        &serde_json::json!({"tags":[]}),
    )
    .unwrap();
    let events = r#"{"start":0,"duration":0.75,"label":"music","confidence":0.24}
{"start":0.5,"duration":0.75,"label":"music","confidence":0.82}
{"start":0.75,"duration":0.75,"label":"speech","confidence":0.96}
{"start":1,"duration":0.5,"label":"background_music","confidence":0.7}
{"start":1.75,"duration":0.75,"label":"music","confidence":0.79}
{"start":1.75,"duration":0.75,"label":"background_music","confidence":0.77}
{"completed":true}
"#;
    safety::write_new(&path.join("sound-events.jsonl"), events.as_bytes()).unwrap();
    let files = ["classification.json", "sound-events.jsonl"]
        .into_iter()
        .map(|file| {
            (
                file.into(),
                safety::hash_artifact(&path.join(file), &cancel).unwrap(),
            )
        })
        .collect();
    let manifest = pipeline::Artifact {
        stage: "metadata".into(),
        key: media.key.clone(),
        revision: media.revision.clone(),
        fingerprint: "legacy".into(),
        parent: transcript_id,
        id: path.file_name().unwrap().to_str().unwrap().into(),
        duration: 2.,
        files,
        detail: serde_json::json!({}),
    };
    safety::json_new(&path.join("manifest.json"), &manifest).unwrap();

    let review = crate::review::inspect(&root, &media, &cancel).unwrap();
    let music = review.music.unwrap();
    assert_eq!(music.len(), 2);
    assert_eq!(
        (music[0].start, music[0].end, music[0].peak_confidence),
        (0.5, 1.5, 0.82)
    );
    assert_eq!((music[1].start, music[1].end), (1.75, 2.));
    assert_eq!((music[0].evidence_count, music[1].evidence_count), (2, 1));
    let exported =
        crate::review::export_music_transcript(&root, &media, &review.id, &cancel).unwrap();
    assert_eq!(
        fs::read_to_string(exported.join("transcript-with-music.txt")).unwrap(),
        "[music]\nMostly speech\n"
    );
    let revised_srt = fs::read_to_string(exported.join("transcript-with-music.srt")).unwrap();
    assert_eq!(
        pipeline::validate_srt("[music]\nMostly speech", &revised_srt, 2.).unwrap(),
        1
    );
    assert_eq!(fs::read(transcript.join("transcript.txt")).unwrap(), text);
    assert_eq!(fs::read(transcript.join("transcript.srt")).unwrap(), srt);
    assert_eq!(
        fs::read_to_string(path.join("sound-events.jsonl")).unwrap(),
        events
    );
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::PermissionsExt;
        let helper = root.join("sound-helper.sh");
        let script = format!("#!/bin/sh\nif [ \"$1\" = thermal ]; then echo nominal; exit 0; fi\nprintf '%s' '{events}'\n");
        safety::write_new(&helper, script.as_bytes()).unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        let config = Config {
            min_free_gib: 0,
            native_helper: helper.to_str().unwrap().into(),
            ..Config::default()
        };
        let fresh = pipeline::classify(&config, &root, &media, true, &cancel, |_, _| {}).unwrap();
        pipeline::validate_saved(&root, &fresh, &cancel).unwrap();
        assert_eq!(
            fs::read(fresh.path.join("transcript-with-music.txt")).unwrap(),
            fs::read(exported.join("transcript-with-music.txt")).unwrap()
        );
        let annotated = fs::read_to_string(fresh.path.join("transcript.annotated.srt")).unwrap();
        assert!(annotated.contains("Mostly speech"));
        assert!(annotated.contains("[music ends]"));
        let timeline: serde_json::Value =
            safety::read_json(&fresh.path.join("transcript.timeline.json")).unwrap();
        assert_eq!(timeline["markers"][0]["at_ms"], 500);
        assert_eq!(timeline["markers"][1]["at_ms"], 1500);
        assert!(fresh.path.starts_with(root.join("metadata/by-source")));
        crate::review::save(&root, &media, &fresh.artifact.id, "music", "", &cancel).unwrap();
        crate::review::reject(
            &root,
            &media,
            &fresh.artifact.id,
            "needs listening",
            &cancel,
        )
        .unwrap();
        assert!(crate::review::latest(&root, &media, &cancel).is_err());
        let evidence = crate::review::inspect(&root, &media, &cancel).unwrap();
        assert_eq!(evidence.history.len(), 2);
        assert!(!evidence.history[0].approved);
        assert_eq!(
            crate::review::export_music_transcript(&root, &media, &fresh.artifact.id, &cancel)
                .unwrap(),
            fresh.path
        );
    }
}

#[test]
#[ignore = "requires a locally installed Qwen model/projector, llama-server and the native helper"]
fn real_qwen_blank_frame_abstains() {
    let root = output();
    let image = root.join("blank.png");
    image::RgbImage::from_pixel(640, 640, image::Rgb([128, 128, 128]))
        .save(&image)
        .unwrap();
    let helper = std::env::var("ORGANIZER_NATIVE_HELPER").expect("Set compiled Swift helper path");
    let cancel = AtomicBool::new(false);
    let config = crate::config::VisionModel {
        backend: "llama.cpp".into(),
        ..Default::default()
    }
    .with_local_defaults();
    let model = crate::vlm::LocalModel::read(&config, &cancel).unwrap();
    let report = crate::vlm::evaluate(
        &model,
        &helper,
        &crate::thermal::Policy::default(),
        crate::vlm::Input {
            images: &[image],
            timestamps: &[0],
            contact_sheet: false,
            transcript: None,
            topic_transcript: None,
            allow_journal_retry: false,
            confirmed_short_form: false,
        },
        &cancel,
    )
    .unwrap();
    assert!(report.answer.observations.is_empty(), "{:?}", report.answer);
    assert!(report.answer.subject.is_none());
    println!("{}", serde_json::to_string(&report).unwrap());
}

#[test]
#[ignore = "requires running local oMLX, a vision model and the macOS native helper"]
fn real_omlx_blank_frame_abstains() {
    let root = output();
    let image = root.join("blank.png");
    image::RgbImage::from_pixel(640, 640, image::Rgb([128, 128, 128]))
        .save(&image)
        .unwrap();
    let helper = std::env::var("ORGANIZER_NATIVE_HELPER").expect("Set compiled Swift helper path");
    let cancel = AtomicBool::new(false);
    let config = crate::config::VisionModel {
        base_url: std::env::var("OMLX_BASE_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:8000/v1".into()),
        model_id: std::env::var("OMLX_MODEL_ID").unwrap_or_default(),
        ..Default::default()
    };
    let model = crate::vlm::LocalModel::read(&config, &cancel).unwrap();
    let report = crate::vlm::evaluate(
        &model,
        &helper,
        &crate::thermal::Policy::default(),
        crate::vlm::Input {
            images: &[image],
            timestamps: &[0],
            contact_sheet: false,
            transcript: None,
            topic_transcript: None,
            allow_journal_retry: false,
            confirmed_short_form: false,
        },
        &cancel,
    )
    .unwrap();
    assert_eq!(report.backend, "oMLX");
    assert!(report.answer.observations.is_empty(), "{:?}", report.answer);
    assert!(report.answer.subject.is_none());
    assert!(report.peak_bytes.is_none());
}

#[test]
#[ignore = "requires an Apple Vision capable native helper and FFmpeg"]
fn real_vision_analyzes_silent_video_from_cache_and_direct_stream() {
    let directory = output();
    let movie = directory.join("silent.mp4");
    let config = Config {
        min_free_gib: 0,
        native_helper: std::env::var("ORGANIZER_NATIVE_HELPER").unwrap(),
        vision_model: crate::config::VisionModel {
            disabled: true,
            ..Default::default()
        },
        ..Config::default()
    };
    let cancel = Arc::new(AtomicBool::new(false));
    crate::process::short(
        &config.ffmpeg,
        &[
            "-nostdin",
            "-n",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=blue:size=320x240:rate=20:duration=4",
            "-an",
            "-c:v",
            "libx264",
            movie.to_str().unwrap(),
        ],
        &cancel,
    )
    .unwrap();
    let bytes = fs::read(&movie).unwrap();
    let server = Server::new(bytes.clone(), "");
    let dav = server.dav();
    let media = dav.scan(&cancel, |_| {}).unwrap().remove(0);
    let root = output();
    let saved =
        crate::vision::analyze(&config, &root, &dav, &media, &cancel, false, |_, _| {}).unwrap();
    pipeline::validate_saved(&root, &saved, &cancel).unwrap();
    assert_eq!(saved.artifact.detail["frames_examined"], 6);
    let report: serde_json::Value = safety::read_json(&saved.path.join("vision.json")).unwrap();
    assert_eq!(report["sf_status"], serde_json::Value::Null);
    assert_eq!(report["classifier_available"], true);
    assert_eq!(report["ocr_available"], true);
    let frames = report["frames"].as_array().unwrap();
    assert_eq!(frames.len(), 6);
    for (frame, expected_ms) in frames.iter().zip([200, 920, 1640, 2360, 3080, 3800]) {
        assert_eq!(frame["requested_ms"], expected_ms);
        assert!(
            frame["timestamp_ms"]
                .as_u64()
                .unwrap()
                .abs_diff(expected_ms)
                <= 60
        );
    }
    assert!(!root.join("audio").exists());
    assert_eq!(fs::read(movie).unwrap(), bytes);
    let reused =
        crate::vision::analyze(&config, &root, &dav, &media, &cancel, false, |_, _| {}).unwrap();
    assert_eq!(saved.path, reused.path);
    let stream_root = output();
    let stream_config = Config {
        direct_stream: true,
        ..config
    };
    let streamed = crate::vision::analyze(
        &stream_config,
        &stream_root,
        &dav,
        &media,
        &cancel,
        false,
        |_, _| {},
    )
    .unwrap();
    let streamed_report: serde_json::Value =
        safety::read_json(&streamed.path.join("vision.json")).unwrap();
    assert_eq!(
        streamed_report["source_verification"],
        "strong-etag-conditional-range"
    );
    assert_eq!(streamed_report["frames"], report["frames"]);
    assert!(!stream_root.join("cache").exists());
    let mock = directory.join("mock-llama");
    let python = safety::resolve_executable("python3").unwrap();
    fs::write(&mock, format!("#!{}\n{}", python.display(), r#"
from http.server import HTTPServer, BaseHTTPRequestHandler
import json
import sys

key = sys.argv[sys.argv.index('--api-key') + 1]
port = int(sys.argv[sys.argv.index('--port') + 1])
assert '--offline' in sys.argv and sys.argv[sys.argv.index('--reasoning') + 1] == 'off'
assert sys.argv[sys.argv.index('--image-min-tokens') + 1] == '1024'

class Handler(BaseHTTPRequestHandler):
    def reply(self, code, body):
        self.send_response(code)
        self.end_headers()
        self.wfile.write(json.dumps(body).encode())

    def do_GET(self):
        if self.path == '/health' or self.headers.get('Authorization') == 'Bearer ' + key:
            self.reply(200, {})
        else:
            self.reply(401, {})

    def do_POST(self):
        assert self.headers.get('Authorization') == 'Bearer ' + key
        request = json.loads(self.rfile.read(int(self.headers['Content-Length'])))
        assert request['chat_template_kwargs'] == {'enable_thinking': False}
        content = request['messages'][0]['content']
        assert 'blank, obscured, or ambiguous frame is not evidence' in content[0]['text']
        images = [item for item in content if item['type'] == 'image_url']
        assert 1 <= len(images) <= 3
        assert all(item['image_url']['url'].startswith('data:image/png;base64,') for item in images)
        response_format = request['response_format']
        assert response_format['type'] == 'json_schema'
        assert response_format['json_schema']['strict']
        schema = response_format['json_schema']['schema']['properties']
        time = schema['subject_timestamp_ms']['anyOf'][0]['enum'][0]
        answer = {'observations':[{'label':'strength_training_activity','timestamp_ms':time}],
                  'subject':'strength training','subject_timestamp_ms':time}
        self.reply(200, {'choices':[{'finish_reason':'stop','message':{'content':json.dumps(answer)}}]})

HTTPServer(('127.0.0.1', port), Handler).serve_forever()
"#)).unwrap();
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(&mock, fs::Permissions::from_mode(0o700)).unwrap();
    let weights = directory.join("model.gguf");
    let projector = directory.join("proj.gguf");
    fs::write(&weights, b"GGUF test weights").unwrap();
    fs::write(&projector, b"GGUF test projector").unwrap();
    let model_config = Config {
        sf_source_folder: ".".into(),
        vision_model: crate::config::VisionModel {
            disabled: false,
            server: mock.to_str().unwrap().into(),
            weights: weights.to_str().unwrap().into(),
            projector: projector.to_str().unwrap().into(),
            contact_sheet: false,
            gpu_layers: 12,
            backend: "llama.cpp".into(),
            ..Default::default()
        },
        ..stream_config
    };
    let visual = crate::vision::analyze(
        &model_config,
        &stream_root,
        &dav,
        &media,
        &cancel,
        false,
        |_, _| {},
    )
    .unwrap();
    let report: serde_json::Value = safety::read_json(&visual.path.join("vision.json")).unwrap();
    if report["local_model_status"] == "deferred" {
        assert_eq!(report["frames"].as_array().unwrap().len(), 4);
        assert_eq!(report["local_model"], serde_json::Value::Null);
        pipeline::validate_saved(&stream_root, &visual, &cancel).unwrap();
        eprintln!("Low memory: verified Apple Vision fallback; model checks skipped.");
        return;
    }
    assert_eq!(report["local_model_status"], "complete", "{report}");
    assert_eq!(
        report["local_model"]["result"]["timestamps_ms"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let classification = pipeline::classify(
        &model_config,
        &stream_root,
        &media,
        false,
        &cancel,
        |_, _| {},
    )
    .unwrap();
    // A blank blue fixture provides no native strength-training corroboration.
    // The deliberately incorrect mock answer must not assign a strength category or tag.
    assert_eq!(
        classification.artifact.detail["primary_category"],
        "Unknown"
    );
    assert!(!classification.artifact.detail["tags"]
        .as_array()
        .unwrap()
        .iter()
        .any(|tag| tag.as_str() == Some("strength_training_activity")));
    assert_eq!(classification.artifact.detail["sf_status"], true);
    assert!(
        crate::review::inspect(&stream_root, &media, &cancel)
            .unwrap()
            .sf_status
            == Some(true)
    );
    assert!(!stream_root.join("audio").exists());
    let benchmark =
        crate::vision::benchmark(&model_config, &stream_root, &media, &cancel, |_, _| {}).unwrap();
    let benchmark: serde_json::Value = safety::read_json(&benchmark).unwrap();
    for format in benchmark["results"].as_array().unwrap() {
        assert_eq!(format["runs"]["cold"].as_array().unwrap().len(), 3);
        assert_eq!(format["runs"]["warm"].as_array().unwrap().len(), 3);
        for sample in format["runs"]["warm"].as_array().unwrap() {
            assert!(
                sample["app_and_server_peak_bytes"].as_u64().unwrap()
                    > sample["peak_bytes"].as_u64().unwrap()
            );
        }
        assert_eq!(format["predictions"][0]["primary_category"], "Unknown");
    }
    let unavailable = Config {
        vision_model: crate::config::VisionModel {
            weights: directory.join("missing.gguf").to_string_lossy().into(),
            ..model_config.vision_model.clone()
        },
        ..model_config
    };
    let fallback = crate::vision::analyze(
        &unavailable,
        &stream_root,
        &dav,
        &media,
        &cancel,
        false,
        |_, _| {},
    )
    .unwrap();
    assert_eq!(fallback.artifact.detail["local_model_status"], "failed");
    assert_eq!(fallback.artifact.detail["frames_examined"], 6);
    pipeline::validate_saved(&stream_root, &fallback, &cancel).unwrap();
}

#[test]
fn durable_batch_keeps_checkpoints_and_rejects_changed_sources() {
    let root = output();
    let config = Config::default();
    let server = Server::new(vec![0; 16], "");
    let mut media = server
        .dav()
        .scan(&AtomicBool::new(false), |_| {})
        .unwrap()
        .remove(0);
    let batch =
        crate::queue::Batch::schedule(&root, &config, true, &[pipeline::Stage::Audio], &[&media])
            .unwrap();
    let resumed = crate::queue::Batch::resume(&root, &config, &[media.clone()]).unwrap();
    assert!(resumed.force());
    assert_eq!(resumed.items().len(), 1);
    assert_eq!(resumed.stages(), [pipeline::Stage::Audio]);
    let old_revision = media.revision.clone();
    media.revision = safety::hash_bytes(b"new revision");
    assert!(crate::queue::Batch::resume(&root, &config, &[media.clone()]).is_err());
    media.revision = old_revision;
    batch.finish(&media).unwrap();
    assert!(crate::queue::Batch::resume(&root, &config, &[media]).is_err());
}

#[test]
#[ignore = "requires macOS Vision helper and generated OCR fixture directory"]
fn real_native_video_ocr_webdav_reuse() {
    let root = output();
    let fixtures = PathBuf::from(std::env::var("ORGANIZER_OCR_FIXTURES").unwrap());
    let server = Server::new(fs::read(fixtures.join("captions.mp4")).unwrap(), "");
    let dav = server.dav();
    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let media = dav.scan(&cancel, |_| {}).unwrap().remove(0);
    let config = Config {
        native_helper: std::env::var("ORGANIZER_NATIVE_HELPER").unwrap(),
        min_free_gib: 0,
        ocr_language_correction: false,
        ..Config::default()
    };
    let first =
        crate::ocr::analyze(&config, &root, &dav, &media, &cancel, false, |_, _| {}).unwrap();
    pipeline::validate_saved(&root, &first, &cancel).unwrap();
    let second =
        crate::ocr::analyze(&config, &root, &dav, &media, &cancel, false, |_, _| {}).unwrap();
    assert_eq!(first.artifact.id, second.artifact.id);
    assert!(pipeline::artifacts(&root, &media, pipeline::Stage::Vision)
        .unwrap()
        .is_empty());
    let direct = Config {
        direct_stream: true,
        ..config.clone()
    };
    let streamed =
        crate::ocr::analyze(&direct, &root, &dav, &media, &cancel, true, |_, _| {}).unwrap();
    assert_eq!(
        streamed.artifact.detail["verification"],
        "strong-etag-conditional-range"
    );
    assert!(streamed.artifact.detail["source_sha256"].is_null());
    cancel.store(true, Ordering::Relaxed);
    assert!(crate::ocr::analyze(&config, &root, &dav, &media, &cancel, true, |_, _| {}).is_err());
    assert_eq!(
        pipeline::artifacts(&root, &media, pipeline::Stage::Ocr)
            .unwrap()
            .len(),
        2
    );
    cancel.store(false, Ordering::Relaxed);
    let mut baseline: Option<(Vec<u8>, Vec<serde_json::Value>, PathBuf)> = None;
    for selected_png in [false, true] {
        let file_config = Config {
            ocr_file_extraction: true,
            ocr_selected_png_encoding: selected_png,
            ocr_keep_screenshots: true,
            sample_interval_ms: 700,
            ..config.clone()
        };
        let started = Instant::now();
        let saved =
            crate::ocr::analyze(&file_config, &root, &dav, &media, &cancel, false, |_, _| {})
                .unwrap();
        pipeline::validate_saved(&root, &saved, &cancel).unwrap();
        let samples = fs::read(saved.path.join("samples.jsonl")).unwrap();
        let frames: Vec<_> = fs::read_to_string(saved.path.join("frames.jsonl"))
            .unwrap()
            .lines()
            .map(|line| {
                let mut frame: serde_json::Value = serde_json::from_str(line).unwrap();
                let record = frame.as_object_mut().unwrap();
                record.remove("image_bytes");
                record.remove("image_sha256");
                frame
            })
            .collect();
        assert_eq!(frames.len(), 9);
        if let Some((expected_samples, expected_frames, baseline_path)) = &baseline {
            assert!(samples == *expected_samples, "OCR recognition changed");
            assert!(
                frames == *expected_frames,
                "Frame timing or retention changed"
            );
            for frame in &frames {
                let slot = frame["requested_ms"].as_u64().unwrap();
                let name = format!("frames/{slot:012}ms.png");
                let first = image::open(baseline_path.join(&name)).unwrap().to_rgba8();
                let second = image::open(saved.path.join(&name)).unwrap().to_rgba8();
                assert!(first == second, "Decoded pixels changed at {slot} ms");
            }
        } else {
            baseline = Some((samples, frames, saved.path.clone()));
        }
        let elapsed = started.elapsed();
        let reused_start = Instant::now();
        let reused =
            crate::ocr::analyze(&file_config, &root, &dav, &media, &cancel, false, |_, _| {})
                .unwrap();
        assert_eq!(reused.artifact.id, saved.artifact.id);
        println!(
            "File OCR selected_png={selected_png}: 6 s video, 9 slots, wall={elapsed:.2?}, reuse={:.2?}, screenshots={}",
            reused_start.elapsed(), saved.artifact.detail["screenshot_storage"]
        );
    }
    assert!(server
        .requests
        .lock()
        .unwrap()
        .iter()
        .all(|r| ["GET", "HEAD", "PROPFIND"].iter().any(|m| r.starts_with(m))));
}

#[test]
#[ignore = "requires macOS Vision helper, FFmpeg and generated OCR fixtures"]
fn real_video_ocr_variable_dimensions_and_mixed_search() {
    use crate::{index, ocr::Sample, pipeline::Stage, storage_observation::Snapshot};
    let root = output();
    let fixtures = PathBuf::from(std::env::var("ORGANIZER_OCR_FIXTURES").unwrap());
    let video_bytes = fs::read(fixtures.join("changing-dimensions.mkv")).unwrap();
    let server = Server::new(video_bytes.clone(), "");
    let dav = server.dav();
    let cancel = Arc::new(AtomicBool::new(false));
    let video = dav.scan(&cancel, |_| {}).unwrap().remove(0);
    let config = Config {
        native_helper: std::env::var("ORGANIZER_NATIVE_HELPER").unwrap(),
        discover_still_images: true,
        min_free_gib: 0,
        ..Config::default()
    };
    for (file, selected, retain) in [
        (false, false, false),
        (true, false, true),
        (true, true, false),
    ] {
        let config = Config {
            ocr_file_extraction: file,
            ocr_selected_png_encoding: selected,
            ocr_keep_screenshots: retain,
            ..config.clone()
        };
        let before = Snapshot::capture(&root, &video, "ocr").unwrap();
        let result =
            crate::ocr::analyze(&config, &root, &dav, &video, &cancel, false, |_, _| {}).unwrap();
        let observed = before.finish().unwrap();
        for (total, volumes) in [
            (&observed.stage_retained, &observed.stage_by_volume),
            (&observed.cache_retained, &observed.cache_by_volume),
        ] {
            assert_eq!(
                total.logical,
                volumes.values().map(|bytes| bytes.logical).sum::<u64>()
            );
            assert_eq!(
                total.allocated_reported,
                volumes
                    .values()
                    .map(|bytes| bytes.allocated_reported)
                    .sum::<u64>()
            );
        }
        assert_eq!(result.artifact.detail["normalized_canvas_px"], 960);
        let rows: Vec<Sample> =
            BufReader::new(fs::File::open(result.path.join("samples.jsonl")).unwrap())
                .lines()
                .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
                .collect();
        assert!(rows
            .iter()
            .enumerate()
            .all(|(i, s)| s.requested_ms == i as u64 * 1000));
        assert!(rows
            .iter()
            .all(|s| s.timestamp_ms.is_none_or(|at| at <= s.requested_ms)));
        assert!(rows
            .first()
            .unwrap()
            .text
            .iter()
            .any(|l| l.label.contains("ALPHA 100")));
        for (i, row) in rows.iter().enumerate() {
            let caption = if i < 2 { "ALPHA 100" } else { "ALPHA 101" };
            assert_eq!(row.status, "ok");
            assert!(row.text.iter().any(|l| l.label.contains(caption)));
        }
        let forecast = crate::storage_plan::forecast(
            &config,
            &[Stage::Ocr],
            false,
            [crate::storage_plan::Input {
                kind: video.kind,
                source_bytes: video.bytes,
                duration_seconds: Some(4.0),
                audio_duration_seconds: None,
                known_silent: false,
                bounded_probe: false,
                interval_ms: Some(1000),
                saved: [false; 5],
                observed_stage_bytes: [None; 5],
            }],
        );
        assert_eq!(forecast.ocr_slots, rows.len() as u128);
        eprintln!("file={file} selected_png={selected} retained_screenshots={retain} slots={} output={} B cache={} B screenshot_peak={}",
            rows.len(), observed.stage_retained.logical, observed.cache_retained.logical,
            result.artifact.detail["screenshot_storage"]["peak_live_bytes"]);
        let reused =
            crate::ocr::analyze(&config, &root, &dav, &video, &cancel, false, |_, _| {}).unwrap();
        assert_eq!(result.path, reused.path);
    }
    let cancelled_root = output();
    let interrupted = Arc::new(AtomicBool::new(false));
    let error = crate::ocr::analyze(
        &config,
        &cancelled_root,
        &dav,
        &video,
        &interrupted,
        false,
        |_, message| {
            if message.starts_with("Video dimensions changed") {
                interrupted.store(true, Ordering::Relaxed);
            }
        },
    )
    .expect_err("cancelled retry must fail");
    assert!(format!("{error:#}").to_ascii_lowercase().contains("cancel"));
    assert!(pipeline::artifacts(&cancelled_root, &video, Stage::Ocr)
        .unwrap()
        .is_empty());

    let image_bytes = fs::read(fixtures.join("caption-0.png")).unwrap();
    let image_server = Server::new(image_bytes.clone(), "still-image");
    let image_dav = image_server.dav();
    let image = image_dav
        .scan_media(true, &cancel, |_| {})
        .unwrap()
        .remove(0);
    assert!(image.is_still());
    let saved = crate::ocr::analyze(
        &config,
        &root,
        &image_dav,
        &image,
        &cancel,
        false,
        |_, _| {},
    )
    .unwrap();
    let reused = crate::ocr::analyze(
        &config,
        &root,
        &image_dav,
        &image,
        &cancel,
        false,
        |_, _| {},
    )
    .unwrap();
    assert_eq!(saved.path, reused.path);
    let media = [video, image];
    let search = || {
        index::search_evidence(
            &root,
            &media,
            None,
            index::Scope::Ocr,
            "ALPHA",
            None,
            None,
            [true, false, false],
            0,
            &cancel,
            |_, _| {},
        )
        .unwrap()
        .0
    };
    let hits = search();
    assert!(hits.iter().any(|h| h.source == "ocr" && h.start > 0));
    assert!(hits.iter().any(|h| h.source == "ocr_image"
        && h.time_basis == "image"
        && h.requested_start.is_none()));
    fs::write(saved.path.join("image.json"), b"corrupt").unwrap();
    assert!(search().iter().all(|h| h.time_basis != "image"));
    assert_eq!(
        fs::read(fixtures.join("changing-dimensions.mkv")).unwrap(),
        video_bytes
    );
    assert_eq!(
        fs::read(fixtures.join("caption-0.png")).unwrap(),
        image_bytes
    );
}

#[test]
fn named_whisper_preset_round_trips_without_replacing_existing_files() {
    let root = output();
    let mut config = Config {
        output: root.to_str().unwrap().into(),
        min_free_gib: 0,
        ..Config::default()
    };
    config.whisper_settings.beam = 3;
    crate::whisper_preset(&mut config, "Journal 1", true).unwrap();
    config.whisper_settings.beam = 7;
    assert!(crate::whisper_preset(&mut config, "Journal 1", true).is_err());
    assert!(crate::whisper_preset(&mut config, "../escape", true).is_err());
    crate::whisper_preset(&mut config, "Journal 1", false).unwrap();
    assert_eq!(config.whisper_settings.beam, 3);
}

#[test]
fn legacy_ocr_is_searchable_and_corrupt_saved_results_are_not_complete() {
    use crate::{
        index::{self, Scope},
        library::Processing,
        pipeline::Stage,
    };
    let root = output();
    let media = seed_audio(&root);
    let cancel = AtomicBool::new(false);
    let config = Config::default();
    let profiles = crate::reuse_preview::Profiles::default();
    let before = crate::media_row(&config, &root, &media, &profiles, &cancel).unwrap();
    assert_eq!(before.processing(), Processing::Partial);
    assert_eq!(before.saved_stages(), [false, false, false, false, false]);
    let path = safety::new_media_run(&root, Stage::Vision.folder(), &media).unwrap();
    safety::write_new(&path.join("vision.json"), b"{}").unwrap();
    safety::write_new(&path.join("ocr.jsonl"), b"{\"timestamp_ms\":0,\"text\":[{\"label\":\"Legacy_User123\",\"score\":0.9}]}\n{\"timestamp_ms\":1000,\"text\":[]}\n").unwrap();
    let saved = pipeline::commit(
        &root,
        path,
        &media,
        Stage::Vision,
        "legacy".into(),
        String::new(),
        2.,
        &["vision.json", "ocr.jsonl"],
        serde_json::json!({"frames_examined":1,"ocr_frames_examined":2}),
        &cancel,
    )
    .unwrap();
    let row = crate::media_row(&config, &root, &media, &profiles, &cancel).unwrap();
    assert_eq!(row.legacy_ocr_samples, Some(2));
    assert_eq!(row.saved_stages(), [false, false, false, false, false]);
    let query = || {
        index::search_evidence(
            &root,
            std::slice::from_ref(&media),
            None,
            Scope::Ocr,
            "legacy_user123",
            None,
            None,
            [true; 3],
            0,
            &cancel,
            |_, _| {},
        )
        .unwrap()
    };
    let (matches, total) = query();
    assert_eq!(total, 1);
    assert_eq!(matches[0].source, "ocr_legacy");
    assert_eq!(matches[0].time_basis, "legacy_sample");
    assert_eq!(matches[0].start, 0);
    fs::write(saved.path.join("ocr.jsonl"), b"damaged test output").unwrap();
    assert_eq!(query().1, 0);
    let row = crate::media_row(&config, &root, &media, &profiles, &cancel).unwrap();
    assert_eq!(row.legacy_ocr_samples, None);
    assert!(!row.saved_stages()[2]);
    let mut changed = media.clone();
    changed.revision = safety::hash_bytes(b"changed original");
    assert_eq!(
        crate::media_row(&config, &root, &changed, &profiles, &cancel)
            .unwrap()
            .processing(),
        Processing::Unprocessed
    );
}

#[test]
fn smb_required_rejects_local_test_root() {
    let path = output();
    let c = Config {
        output: path.to_string_lossy().into_owned(),
        output_require_smb: true,
        ..Config::default()
    };
    assert!(crate::root(&c).is_err());
    assert_eq!(
        crate::root(&Config {
            output_require_smb: false,
            ..c
        })
        .unwrap(),
        path
    );
}

#[test]
fn revision_scoped_ocr_intervals_and_preflight_receipts() {
    let root = output();
    let server = Server::new(vec![0; 16], "");
    let cancel = AtomicBool::new(false);
    let media = server.dav().scan(&cancel, |_| {}).unwrap().remove(0);
    let mut c = Config::default();
    let profile = crate::ocr::ToolProfile {
        helper: "synthetic".into(),
        ffmpeg: "synthetic".into(),
        ffprobe: "synthetic".into(),
        os: "synthetic".into(),
        revision: serde_json::json!({"revision": 1}),
    };
    let source = Some(safety::hash_bytes(b"source"));
    let original_fp = profile.fingerprint(&c, &media, &source).unwrap();
    let mut file = c.clone();
    file.ocr_file_extraction = true;
    let file_fp = profile.fingerprint(&file, &media, &source).unwrap();
    file.ocr_selected_png_encoding = true;
    assert_ne!(
        file_fp,
        profile.fingerprint(&file, &media, &source).unwrap()
    );
    assert!(!toml::to_string(&c)
        .unwrap()
        .contains("ocr_selected_png_encoding"));
    let stages = [pipeline::Stage::Ocr];
    let batch = crate::queue::Batch::schedule(&root, &c, false, &stages, &[&media]).unwrap();
    assert!(c.set_ocr_interval(&media, Some(99)).is_err());
    c.set_ocr_interval(&media, Some(700)).unwrap();
    assert_ne!(
        profile.fingerprint(&c, &media, &source).unwrap(),
        original_fp
    );
    assert!(crate::queue::Batch::resume(&root, &c, &[media.clone()]).is_err());
    let c: Config = toml::from_str(&toml::to_string(&c).unwrap()).unwrap();
    assert_eq!(c.ocr_interval(&media), 700);
    let mut changed = media.clone();
    changed.revision = safety::hash_bytes(b"changed");
    assert_eq!(c.ocr_interval(&changed), 1000);
    changed.kind = crate::webdav::MediaKind::StillImage;
    assert_eq!(c.ocr_interval(&changed), 1000);
    let input = crate::storage_plan::Input {
        bounded_probe: false,
        kind: media.kind,
        source_bytes: media.bytes,
        duration_seconds: Some(2.1),
        audio_duration_seconds: None,
        known_silent: false,
        interval_ms: Some(700),
        saved: [false; 5],
        observed_stage_bytes: [None; 5],
    };
    let forecast = crate::storage_plan::forecast(&c, &stages, false, [input]);
    let plan = [(media.key.clone(), media.revision.clone(), input)];
    let active = crate::queue::Batch::schedule(&root, &c, false, &stages, &[&media]).unwrap();
    let receipt = active
        .record_preflight(&c, 1 << 30, &stages, false, &plan, &forecast)
        .unwrap();
    let saved: serde_json::Value = safety::read_json(&receipt.join("forecast.json")).unwrap();
    assert_eq!(saved["forecast"]["ocr_slots"], 3);
    assert_eq!(saved["items"][0][2]["interval_ms"], 700);
    let mut totals = crate::storage_observation::Totals::default();
    totals.record("ocr", None);
    active
        .record_preflight_end(
            &receipt,
            Some(1 << 29),
            Some((1024, 2048)),
            &totals,
            1,
            0,
            false,
            false,
        )
        .unwrap();
    let observed: serde_json::Value = safety::read_json(&receipt.join("observed.json")).unwrap();
    assert_eq!(
        observed["retained"]["by_stage"]["ocr"]["unavailable_attempts"],
        1
    );
    assert!(active
        .record_preflight_end(&receipt, None, None, &totals, 0, 0, false, false)
        .is_err());
    let mut c = c;
    c.set_ocr_interval(&media, None).unwrap();
    assert_eq!(
        profile.fingerprint(&c, &media, &source).unwrap(),
        original_fp
    );
    // Empty override map must not change old config fingerprint or serialization.
    assert!(!toml::to_string(&c)
        .unwrap()
        .contains("ocr_interval_overrides"));
    drop(batch);
    assert!(crate::queue::Batch::resume(&root, &c, &[media]).is_ok());
}

#[test]
fn test_screenshot_dimension_detection() {
    use crate::{classification, vision, webdav::StillMetadata};
    for (width, height, expected) in [
        (1206, 2622, true),
        (2622, 1206, true),
        (1205, 2622, false),
        (1206, 2621, false),
        (1920, 1080, false),
        (2622, 2622, false),
    ] {
        let mut metadata = StillMetadata {
            width,
            height,
            camera_metadata: false,
            screenshot_metadata: false,
        };
        assert_eq!(vision::is_screenshot_dimensions(width, height), expected);
        assert_eq!(vision::detect_screenshot(&metadata).is_some(), expected);
        assert_eq!(
            classification::still_tags(&metadata)
                .iter()
                .any(|tag| tag.label == classification::SCREENSHOT),
            expected
        );
        metadata.camera_metadata = true;
        assert!(vision::detect_screenshot(&metadata).is_none());
        metadata.screenshot_metadata = true;
        assert!(vision::detect_screenshot(&metadata).is_none());
        metadata.camera_metadata = false;
        assert!(vision::detect_screenshot(&metadata).is_some());
    }
}

#[test]
#[ignore = "requires built native ImageIO helper and mock DAV loopback"]
fn real_still_screenshot_metadata_reuse_and_search() {
    use crate::{index, pipeline::Stage};
    use image::ImageEncoder;
    let root = output();
    let cancel = AtomicBool::new(false);
    let config = Config {
        output: root.to_str().unwrap().into(),
        native_helper: std::env::var("ORGANIZER_NATIVE_HELPER").expect("Set native helper"),
        min_free_gib: 0,
        discover_still_images: true,
        ..Config::default()
    };
    let mut media = Vec::new();
    for (width, height, expected) in [(1206, 2622, true), (2622, 1206, true), (1205, 2622, false)] {
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(
                &vec![128; (width * height) as usize],
                width,
                height,
                image::ExtendedColorType::L8,
            )
            .unwrap();
        let server = Server::serve(png.clone(), "", format!("{width}x{height}.png"));
        let dav = server.dav();
        let m = dav.scan_media(true, &cancel, |_| {}).unwrap().remove(0);
        assert!(m.is_still());

        // Simulate a legacy validated OCR result. Classification must leave it intact.
        let ocr = safety::new_media_run(&root, Stage::Ocr.folder(), &m).unwrap();
        let hash = safety::hash_bytes(&png);
        safety::json_new(
            &ocr.join("image.json"),
            &serde_json::json!({
                "source_sha256": hash, "source_bytes": png.len(), "text": []
            }),
        )
        .unwrap();
        safety::write_new(&ocr.join("ocr.txt"), b"Still image OCR\n").unwrap();
        safety::write_new(&ocr.join("image.csv"), b"text,confidence\n").unwrap();
        let old = pipeline::commit(&root, ocr, &m, Stage::Ocr, "legacy-fixture".into(),
            hash.clone(), 0., crate::still_ocr::FILES,
            serde_json::json!({"algorithm": crate::still_ocr::VERSION, "source_bytes": png.len(), "line_count": 0}), &cancel).unwrap();

        let saved =
            pipeline::classify_still(&config, &root, &dav, &m, false, &cancel, |_, _| {}).unwrap();
        let report: serde_json::Value =
            safety::read_json(&saved.path.join("classification.json")).unwrap();
        assert_eq!(report["image_metadata"]["width"], width);
        assert_eq!(report["image_metadata"]["height"], height);
        assert_eq!(report["primary_category"], "Unknown");
        let row = crate::media_row(
            &config,
            &root,
            &m,
            &crate::reuse_preview::Profiles::default(),
            &cancel,
        )
        .unwrap();
        assert_eq!(
            row.tag_names.iter().any(|tag| tag == "screenshot"),
            expected
        );
        assert!(row.compatible[4]);
        let reused =
            pipeline::classify_still(&config, &root, &dav, &m, false, &cancel, |_, _| {}).unwrap();
        assert_eq!(saved.path, reused.path);
        assert_eq!(
            pipeline::latest(&root, &m, Stage::Ocr, None, None, &cancel)
                .unwrap()
                .unwrap()
                .path,
            old.path
        );
        assert_eq!(pipeline::artifacts(&root, &m, Stage::Ocr).unwrap().len(), 1);
        pipeline::validate_saved(&root, &old, &cancel).unwrap();
        assert_eq!(
            safety::hash_artifact(
                &crate::webdav::existing_cached_input(&root, &m, &cancel)
                    .unwrap()
                    .unwrap()
                    .0,
                &cancel
            )
            .unwrap(),
            hash
        );
        assert!(server
            .requests
            .lock()
            .unwrap()
            .iter()
            .all(|request| request.starts_with("GET ") || request.starts_with("PROPFIND ")));
        media.push(m);
    }
    let (hits, count) = index::search_evidence(
        &root,
        &media,
        None,
        index::Scope::Tags,
        "screenshot",
        None,
        None,
        [true; 3],
        0,
        &cancel,
        |_, _| {},
    )
    .unwrap();
    assert_eq!(count, 2);
    assert!(hits
        .iter()
        .all(|h| h.source == "tag" && h.time_basis == "image" && h.text == "screenshot"));
    let first = &media[0];
    let review = crate::review::inspect(&root, first, &cancel).unwrap();
    assert_eq!(review.image_metadata.as_ref().unwrap().width, 1206);
    assert!(review.image_text.is_some());
    let lock = safety::lock_root(&root).unwrap();
    crate::review::save_category_locked(
        &root,
        first,
        (&review.id, review.image_ocr_id.as_deref()),
        Some("Unknown"),
        "screenshot\nreviewed capture",
        "fixture",
        &cancel,
    )
    .unwrap();
    drop(lock);
    let row = crate::media_row(
        &config,
        &root,
        first,
        &crate::reuse_preview::Profiles::default(),
        &cancel,
    )
    .unwrap();
    assert_eq!(row.approval, Some(true));
    assert!(row.tag_names.contains(&"reviewed capture".into()));
    let (_, count) = index::search_evidence(
        &root,
        &media,
        None,
        index::Scope::Tags,
        "reviewed capture",
        None,
        None,
        [true; 3],
        0,
        &cancel,
        |_, _| {},
    )
    .unwrap();
    assert_eq!(count, 1);
    crate::review::reject(&root, first, &review.id, "fixture rejection", &cancel).unwrap();
    let (_, count) = index::search_evidence(
        &root,
        &media,
        None,
        index::Scope::Tags,
        "reviewed capture",
        None,
        None,
        [true; 3],
        0,
        &cancel,
        |_, _| {},
    )
    .unwrap();
    assert_eq!(count, 0);
    assert!(crate::review::latest(&root, first, &cancel).is_err());
}

#[test]
fn cached_digest_reuse_rejects_same_length_corruption() {
    let source = b"synthetic original";
    let server = Server::new(source.to_vec(), "");
    let dav = server.dav();
    let cancel = AtomicBool::new(false);
    let m = dav.scan(&cancel, |_| {}).unwrap().remove(0);
    let root = output();
    let config = Config {
        min_free_gib: 0,
        ..Config::default()
    };
    let first = crate::webdav::cached_input(&config, &root, &dav, &m, &cancel, |_| {}).unwrap();
    assert_eq!(first.1, safety::hash_bytes(source));
    let reused = crate::webdav::cached_input(&config, &root, &dav, &m, &cancel, |_| {}).unwrap();
    assert_eq!(first, reused);
    assert_eq!(
        server
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.starts_with("GET "))
            .count(),
        1
    );

    // Only deliberately damage this disposable cached copy.
    fs::write(&first.0, vec![b'x'; source.len()]).unwrap();
    assert!(crate::webdav::existing_cached_input(&root, &m, &cancel)
        .unwrap()
        .is_none());
    let repaired = crate::webdav::cached_input(&config, &root, &dav, &m, &cancel, |_| {}).unwrap();
    assert_ne!(repaired.0, first.0);
    assert_eq!(repaired.1, safety::hash_bytes(source));
    assert_eq!(fs::read(&first.0).unwrap(), vec![b'x'; source.len()]);
    assert_eq!(fs::read(&repaired.0).unwrap(), source);
}

#[test]
fn scan_changes_preserve_counts_and_reject_duplicate_keys() {
    let root = output();
    let original = seed_audio(&root);
    let mut changed = original.clone();
    changed.revision = safety::hash_bytes(b"new revision");
    let mut added = original.clone();
    added.key = safety::hash_bytes(b"second key");
    assert_eq!(
        crate::index::changes(&[original.clone()], &[changed, added]).unwrap(),
        (1, 1, 0, 0)
    );
    assert_eq!(
        crate::index::changes(&[original.clone()], &[]).unwrap(),
        (0, 0, 0, 1)
    );
    assert!(crate::index::changes(&[original.clone(), original.clone()], &[]).is_err());
    assert!(crate::index::changes(&[], &[original.clone(), original]).is_err());
}

#[test]
#[ignore = "paired local performance benchmark on synthetic library records"]
fn benchmark_library_json_and_diff() {
    use crate::webdav::{Media, MediaKind};
    use rusqlite::{params, Connection};
    fn old_changes(old: &[Media], new: &[Media]) -> (usize, usize, usize, usize) {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE old(key TEXT PRIMARY KEY, revision TEXT); CREATE TABLE new(key TEXT PRIMARY KEY, revision TEXT);").unwrap();
        for m in old {
            db.execute("INSERT INTO old VALUES (?1,?2)", params![m.key, m.revision])
                .unwrap();
        }
        for m in new {
            db.execute("INSERT INTO new VALUES (?1,?2)", params![m.key, m.revision])
                .unwrap();
        }
        let q = |s| db.query_row(s, [], |r| r.get::<_, i64>(0)).unwrap() as usize;
        (
            q("SELECT count(*) FROM new LEFT JOIN old USING(key) WHERE old.key IS NULL"),
            q("SELECT count(*) FROM new JOIN old USING(key) WHERE new.revision != old.revision"),
            q("SELECT count(*) FROM new JOIN old USING(key) WHERE new.revision = old.revision"),
            q("SELECT count(*) FROM old LEFT JOIN new USING(key) WHERE new.key IS NULL"),
        )
    }
    let root = output();
    let old: Vec<_> = (0..6269)
        .map(|i| {
            let relative = format!("synthetic/{i:05}.mp4");
            let url = format!("http://127.0.0.1/dav/{relative}");
            Media {
                kind: MediaKind::Video,
                key: safety::hash_bytes(url.as_bytes()),
                revision: safety::hash_bytes(b"synthetic revision"),
                url,
                relative,
                etag: "\"v1\"".into(),
                modified: String::new(),
                bytes: Some(1),
                reliable: true,
            }
        })
        .collect();
    let mut new = old.clone();
    new[0].revision = safety::hash_bytes(b"modified");
    new.last_mut().unwrap().key = safety::hash_bytes(b"added");
    let path = root.join("synthetic-library.json");
    safety::json_new(&path, &old).unwrap();
    let expected = serde_json::to_value(&old).unwrap();
    let mut raw_times = Vec::new();
    let mut buffered_times = Vec::new();
    let mut sql_times = Vec::new();
    let mut map_times = Vec::new();
    for _ in 0..3 {
        let start = Instant::now();
        let raw: serde_json::Value =
            serde_json::from_reader(safety::open_artifact(&path).unwrap()).unwrap();
        raw_times.push(start.elapsed());
        let start = Instant::now();
        let buffered: serde_json::Value = safety::read_json(&path).unwrap();
        buffered_times.push(start.elapsed());
        assert_eq!(raw, expected);
        assert_eq!(buffered, expected);
        let start = Instant::now();
        let sql = old_changes(&old, &new);
        sql_times.push(start.elapsed());
        let start = Instant::now();
        let map = crate::index::changes(&old, &new).unwrap();
        map_times.push(start.elapsed());
        assert_eq!(sql, (1, 1, 6267, 1));
        assert_eq!(map, sql);
    }
    for times in [
        &mut raw_times,
        &mut buffered_times,
        &mut sql_times,
        &mut map_times,
    ] {
        times.sort_unstable();
    }
    println!("6269 synthetic records, {} bytes, median of 3: JSON raw {:.3?}, buffered {:.3?}; scan diff SQLite {:.3?}, hash maps {:.3?}",
        fs::metadata(&path).unwrap().len(), raw_times[1], buffered_times[1], sql_times[1], map_times[1]);
}

#[test]
#[ignore = "requires explicitly approved local MP4 inputs and macOS Vision"]
fn real_approved_mp4_ocr_only() -> anyhow::Result<()> {
    use anyhow::{ensure, Context};
    let source = PathBuf::from(
        std::env::var_os("ORGANIZER_OCR_PILOT_INPUT")
            .context("Set approved MP4 fixture directory")?,
    );
    let root = output();
    let cancel = Arc::new(AtomicBool::new(false));
    let config = Config {
        native_helper: std::env::var("ORGANIZER_NATIVE_HELPER")?,
        min_free_gib: 0,
        sample_interval_ms: 1000,
        ocr_language_correction: false,
        ..Config::default()
    };
    let mut count = 0;
    for name in ["20261128_230828000_iOS.mp4", "harder_to_detect.MP4"] {
        let path = source.join(name);
        let hash = safety::hash_file(&path, &cancel)?;
        let dav_server = Server::serve(fs::read(&path)?, "", "clip.mp4".into());
        let dav = dav_server.dav();
        let media = dav
            .scan(&cancel, |_| {})?
            .pop()
            .context("Missing approved clip")?;
        let out = safety::dir(&root, std::path::Path::new(name))?;
        let result = crate::ocr::analyze(&config, &out, &dav, &media, &cancel, false, |_, _| {})?;
        pipeline::validate_saved(&out, &result, &cancel)?;
        let mut samples = 0;
        let mut lines = 0;
        crate::ocr::samples(&result, &cancel, |sample| {
            ensure!(
                sample.timestamp_ms.is_some(),
                "Missing decoded sample timestamp"
            );
            samples += 1;
            lines += sample.text.len();
            Ok(())
        })?;
        ensure!(
            samples > 0 && lines > 0,
            "No recognized text on approved clip"
        );
        ensure!(
            hash == safety::hash_file(&path, &cancel)?,
            "Original changed"
        );
        println!(
            "{name}: decoder={}, samples={samples}, recognized_lines={lines}, validated",
            result.artifact.detail["profile"]["decoder"]
        );
        count += 1;
    }
    ensure!(count == 2, "Both approved clips required");
    println!("Output: {}", root.display());
    Ok(())
}

#[test]
#[ignore = "opens a synthetic MP4 in the macOS default player"]
fn real_default_player_cached_mp4() -> anyhow::Result<()> {
    let source = std::env::var("ORGANIZER_PLAYER_FIXTURE")?;
    let server = Server::serve(fs::read(source)?, "", "clip.mp4".into());
    let dav = server.dav();
    let cancel = Arc::new(AtomicBool::new(false));
    let media = dav.scan(&cancel, |_| {})?.remove(0);
    let root = output();
    let config = Config::default();
    let (cached, hash) =
        crate::webdav::cached_input(&config, &root, &dav, &media, &cancel, |_| {})?;
    server.requests.lock().unwrap().clear();
    crate::player::open_default(&config, Some(&root), &media, &cancel, |_| {})?;
    assert!(server.requests.lock().unwrap().is_empty());
    assert_eq!(safety::hash_artifact(&cached, &cancel)?, hash);
    Ok(())
}

#[test]
#[ignore = "requires FFplay and local synthetic video fixture"]
fn real_read_only_player_remote_preview_and_seek() -> anyhow::Result<()> {
    use anyhow::Context;
    let source = PathBuf::from(
        std::env::var_os("ORGANIZER_PLAYER_FIXTURE").context("Set synthetic video fixture")?,
    );
    let server = Server::serve(fs::read(&source)?, "", "clip.mp4".into());
    let dav = server.dav();
    let cancel = Arc::new(AtomicBool::new(false));
    let media = dav.scan(&cancel, |_| {})?.remove(0);
    crate::player::play(
        &Config::default(),
        None,
        &dav,
        &media,
        Some((500, false)),
        true,
        &cancel,
    )?;
    let root = output();
    let config = Config {
        min_free_gib: 0,
        ..Config::default()
    };
    let (cached, hash) =
        crate::webdav::cached_input(&config, &root, &dav, &media, &cancel, |_| {})?;
    server.requests.lock().unwrap().clear();
    crate::player::play(
        &config,
        Some(&root),
        &dav,
        &media,
        Some((500, true)),
        true,
        &cancel,
    )?;
    assert!(server
        .requests
        .lock()
        .unwrap()
        .iter()
        .all(|r| !r.starts_with("GET ")));
    assert_eq!(safety::hash_artifact(&cached, &cancel)?, hash);
    let mounted = output();
    fs::copy(source, mounted.join("clip.mp4"))?;
    let mount_config = Config {
        mounted_source: mounted.to_string_lossy().into_owned(),
        ..config.clone()
    };
    crate::player::play(&mount_config, None, &dav, &media, None, false, &cancel)?;
    let stop = cancel.clone();
    let worker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(250));
        stop.store(true, Ordering::Relaxed);
    });
    let interrupted = crate::player::play(&config, None, &dav, &media, None, false, &cancel);
    worker.join().unwrap();
    assert!(interrupted.is_err());
    assert!(server
        .requests
        .lock()
        .unwrap()
        .iter()
        .all(|r| r.starts_with("GET ") || r.starts_with("HEAD ") || r.starts_with("PROPFIND ")));
    Ok(())
}

#[test]
#[ignore = "requires a small explicitly disposable mounted disk image"]
fn real_disposable_volume_low_space_latches_output_fault() -> anyhow::Result<()> {
    use anyhow::{ensure, Context};
    use std::os::unix::fs::MetadataExt;
    let root = PathBuf::from(
        std::env::var_os("ORGANIZER_DISPOSABLE_STORAGE_ROOT")
            .context("Set disposable test mount")?,
    )
    .canonicalize()?;
    ensure!(
        root.starts_with(std::env::temp_dir().canonicalize()?) || root.starts_with("/private/tmp"),
        "Fixture must be under a temporary directory"
    );
    ensure!(
        fs::read(root.join("media-label-disposable-volume"))? == b"disposable fixture\n",
        "Disposable volume marker missing"
    );
    ensure!(
        fs::metadata(&root)?.dev() != fs::metadata(root.parent().context("Missing parent")?)?.dev(),
        "Fixture is not a separate mounted filesystem"
    );
    let free = fs2::available_space(&root)?;
    ensure!(
        (1 << 20..=128 << 20).contains(&free),
        "Disposable fixture size outside 1–128 MiB"
    );
    let lease = safety::lock_root(&root)?;
    let path = root.join("capacity-probe.bin");
    let mut file = safety::create_new(&path)?;
    let chunk = vec![0x5a; 4 << 20];
    let mut failed = false;
    for _ in 0..33 {
        if file.write_all(&chunk).is_err() {
            failed = true;
            break;
        }
        file.sync_all()?;
    }
    ensure!(
        failed && lease.faulted(),
        "Low-space guard did not stop and latch"
    );
    ensure!(
        safety::write_new(&root.join("unexpected-success.json"), b"{}\n").is_err(),
        "Faulted lease allowed new publication"
    );
    ensure!(
        !root.join("unexpected-success.json").exists(),
        "Faulted lease published success"
    );
    println!("Disposable volume initial free {free} bytes; minimum observed {:?}; partial artifact {} bytes", lease.lowest_observed_free(), fs::metadata(&path)?.len());
    Ok(())
}

fn forced_thermal_helper(root: &std::path::Path) -> anyhow::Result<(PathBuf, PathBuf)> {
    let signal = root.join("forced-state");
    fs::write(&signal, "serious")?;
    let source = root.join("thermal.swift");
    fs::write(
        &source,
        format!(
            r#"
import Foundation
let forced = (try? String(contentsOfFile: {}, encoding: .utf8)) == "serious"
switch ProcessInfo.processInfo.thermalState {{
case .critical: print("critical")
case .serious: print("serious")
case .fair: print(forced ? "serious" : "fair")
case .nominal: print(forced ? "serious" : "nominal")
@unknown default: print("unknown")
}}
"#,
            serde_json::to_string(signal.to_str().unwrap())?
        ),
    )?;
    let helper = root.join("thermal-helper");
    let module_cache = root.join("swift-cache");
    let cancel = AtomicBool::new(false);
    crate::process::short(
        "/usr/bin/swiftc",
        &[
            "-module-cache-path",
            module_cache.to_str().unwrap(),
            source.to_str().unwrap(),
            "-o",
            helper.to_str().unwrap(),
        ],
        &cancel,
    )?;
    Ok((helper, signal))
}

#[test]
#[ignore = "requires local Qwen GGUFs, llama-server and macOS Swift; simulated Serious signal retains real Critical protection"]
fn real_qwen_thermal_cpu_and_gpu_recovery() -> anyhow::Result<()> {
    use anyhow::ensure;
    let root = output();
    let image = root.join("blank.png");
    image::RgbImage::from_pixel(640, 640, image::Rgb([128, 128, 128])).save(&image)?;
    let (helper, signal) = forced_thermal_helper(&root)?;
    let cancel = AtomicBool::new(false);
    let vision = crate::config::VisionModel {
        backend: "llama.cpp".into(),
        ..Default::default()
    }
    .with_local_defaults();
    let model = crate::vlm::LocalModel::read(&vision, &cancel)?;
    let input = crate::vlm::Input {
        images: &[image],
        timestamps: &[0],
        contact_sheet: false,
        transcript: None,
        topic_transcript: None,
        allow_journal_retry: false,
        confirmed_short_form: false,
    };
    let policy = crate::thermal::Policy::default();
    let cpu = crate::vlm::evaluate(&model, helper.to_str().unwrap(), &policy, input, &cancel)?;
    println!(
        "CPU fallback: requested {:?}, reported {:?}",
        cpu.requested_gpu_layers, cpu.reported_gpu_layers
    );
    ensure!(
        cpu.thermal_cpu_fallback == Some(true)
            && cpu.requested_gpu_layers == Some(0)
            && cpu.mmproj_gpu_offload_requested == Some(false)
            && cpu.kv_gpu_offload_requested == Some(false),
        "CPU fallback controls not applied"
    );
    ensure!(
        cpu.reported_gpu_layers == Some(0) && cpu.reported_projector_gpu == Some(false),
        "CPU model and projector placement not confirmed by runtime logs"
    );
    fs::write(&signal, "recovery")?;
    let gpu = crate::vlm::evaluate(&model, helper.to_str().unwrap(), &policy, input, &cancel)?;
    println!(
        "GPU recovery: requested {:?}, reported {:?}",
        gpu.requested_gpu_layers, gpu.reported_gpu_layers
    );
    ensure!(
        gpu.requested_gpu_layers == Some(vision.gpu_layers)
            && gpu.reported_gpu_layers.is_some_and(|n| n > 0)
            && gpu.reported_projector_gpu == Some(true),
        "GPU offload not restored in runtime logs"
    );
    ensure!(
        !gpu.gpu_utilization_verified,
        "Layer offload does not establish utilization"
    );
    Ok(())
}

#[test]
#[ignore = "requires local Whisper model, Metal and Swift; simulated Serious signal retains real Critical protection"]
fn real_whisper_thermal_cpu_and_gpu_recovery() -> anyhow::Result<()> {
    use anyhow::ensure;
    let root = output();
    let (helper, signal) = forced_thermal_helper(&root)?;
    let media = seed_audio(&root);
    let cancel = AtomicBool::new(false);
    let config = Config {
        min_free_gib: 0,
        native_helper: helper.to_string_lossy().into_owned(),
        ..Config::default()
    };
    let cpu = crate::pipeline::transcript(&config, &root, &media, true, &cancel, |_, _| {})?;
    pipeline::validate_saved(&root, &cpu, &cancel)?;
    let log = fs::read_to_string(cpu.path.join("whisper.log"))?;
    ensure!(
        cpu.artifact.detail["thermal_cpu_fallback"] == true && crate::pipeline::cpu_confirmed(&log),
        "CPU fallback not confirmed by Whisper initialization log"
    );
    println!("Whisper CPU fallback verified in model initialization log");
    fs::write(signal, "recovery")?;
    let gpu = crate::pipeline::transcript(&config, &root, &media, true, &cancel, |_, _| {})?;
    pipeline::validate_saved(&root, &gpu, &cancel)?;
    let log = fs::read_to_string(gpu.path.join("whisper.log"))?;
    ensure!(
        gpu.artifact.detail["effective_gpu"] == true && crate::pipeline::gpu_confirmed(&log),
        "Metal recovery not confirmed by Whisper log"
    );
    ensure!(
        cpu.artifact.id != gpu.artifact.id,
        "Recovery must retain a separate immutable artifact"
    );
    pipeline::validate_saved(&root, &cpu, &cancel)?;
    crate::whisper_worker::release()?;
    println!("Whisper Metal recovery verified; CPU artifact preserved");
    Ok(())
}

#[test]
#[ignore = "requires a purpose-created disposable image and an external attach/detach test harness"]
fn real_disposable_volume_interrupt_and_rebind() -> anyhow::Result<()> {
    use anyhow::{ensure, Context};
    use std::os::unix::fs::MetadataExt;
    let root = PathBuf::from(
        std::env::var_os("ORGANIZER_DISPOSABLE_STORAGE_ROOT").context("Set test mount")?,
    )
    .canonicalize()?;
    let control = root.parent().context("Missing mount parent")?;
    ensure!(
        root.starts_with(std::env::temp_dir().canonicalize()?) || root.starts_with("/private/tmp"),
        "Fixture must be temporary"
    );
    ensure!(
        fs::read(root.join("media-label-disposable-volume"))? == b"disposable fixture\n",
        "Disposable marker missing"
    );
    ensure!(
        fs::metadata(&root)?.dev() != fs::metadata(control)?.dev(),
        "Fixture is not a separate filesystem"
    );
    ensure!(
        fs2::available_space(&root)? <= 128 << 20,
        "Fixture exceeds disposable capacity"
    );
    let identity = safety::OutputIdentity::capture(&root, false)?;
    let config = Config {
        output: root.to_string_lossy().into_owned(),
        output_identity: Some(identity),
        min_free_gib: 0,
        ..Config::default()
    };
    let lease = safety::lock_configured_root(&root, &config)?;
    safety::write_new(
        &root.join("completed-before-loss.json"),
        b"{\"fixture\":true}\n",
    )?;
    let mut partial = safety::create_new(&root.join("partial-before-loss.bin"))?;
    partial.write_all(b"retained partial")?;
    partial.sync_all()?;
    let wait = |name: &str| -> anyhow::Result<()> {
        let until = Instant::now() + Duration::from_secs(60);
        while !control.join(name).is_file() {
            ensure!(Instant::now() < until, "Timed out waiting for {name}");
            std::thread::sleep(Duration::from_millis(100));
        }
        Ok(())
    };
    fs::write(control.join("ready-to-detach"), b"ready")?;
    wait("detached")?;
    ensure!(
        partial.write_all(b"should fail").is_err(),
        "Write accepted after volume loss"
    );
    ensure!(
        lease.faulted(),
        "Output loss did not latch the active lease"
    );
    ensure!(
        safety::write_new(&root.join("unexpected-publication.json"), b"{}\n").is_err(),
        "Faulted lease accepted publication"
    );
    ensure!(
        !root.join("unexpected-publication.json").exists(),
        "Publisher wrote to fallback filesystem"
    );
    drop(partial);
    drop(lease);
    fs::write(control.join("released"), b"released")?;
    wait("reattached")?;
    ensure!(
        fs::read(root.join("completed-before-loss.json"))? == b"{\"fixture\":true}\n",
        "Completed file changed during disconnect"
    );
    ensure!(
        fs::read(root.join("partial-before-loss.bin"))? == b"retained partial",
        "Partial file changed during disconnect"
    );
    let binding = safety::OutputIdentity::capture(&root, false)?;
    let changed = config.output_identity.as_ref() != Some(&binding);
    if changed {
        ensure!(
            safety::lock_configured_root(&root, &config).is_err(),
            "Changed identity accepted without rebinding"
        );
    }
    let config = Config {
        output_identity: Some(binding),
        ..config
    };
    let _lease = safety::lock_configured_root(&root, &config)?;
    safety::write_new(
        &root.join("completion-after-rebind.json"),
        b"{\"fixture\":true}\n",
    )?;
    println!("Disposable mounted volume loss latched; existing completed/partial bytes preserved, explicit verified rebind permitted recovery (identity changed: {changed})");
    Ok(())
}

#[test]
fn content_index_tracks_video_tags_visuals_and_deleted_media() {
    use crate::pipeline::Stage;
    let root = output();
    let cancel = AtomicBool::new(false);
    let media = seed_audio(&root);
    let audio = pipeline::artifacts(&root, &media, Stage::Audio)
        .unwrap()
        .remove(0);
    let vision_dir = safety::new_media_run(&root, Stage::Vision.folder(), &media).unwrap();
    safety::json_new(&vision_dir.join("vision.json"), &serde_json::json!({"evidence":{"tags":{"piano_visible":[250,750]},"subject":"practice","subject_timestamp_ms":750}})).unwrap();
    let vision = pipeline::commit(
        &root,
        vision_dir,
        &media,
        Stage::Vision,
        "vision-test".into(),
        String::new(),
        2.,
        &["vision.json"],
        serde_json::json!({}),
        &cancel,
    )
    .unwrap();
    let classification_dir =
        safety::new_media_run(&root, Stage::Classification.folder(), &media).unwrap();
    safety::json_new(
        &classification_dir.join("classification.json"),
        &serde_json::json!({"tags":[]}),
    )
    .unwrap();
    let classification = pipeline::commit(
        &root,
        classification_dir,
        &media,
        Stage::Classification,
        "classification-test".into(),
        audio.artifact.id,
        2.,
        &["classification.json"],
        serde_json::json!({"vision_id":vision.artifact.id,"tags":["instrument"]}),
        &cancel,
    )
    .unwrap();
    let search = |scope, query, media: &[crate::webdav::Media]| {
        index::search_evidence(
            &root,
            media,
            None,
            scope,
            query,
            None,
            None,
            [true; 3],
            0,
            &cancel,
            |_, _| {},
        )
        .unwrap()
    };
    let (hits, count) = search(
        index::Scope::Visuals,
        "piano_visible",
        std::slice::from_ref(&media),
    );
    assert_eq!(count, 2);
    assert_eq!(
        hits.iter().map(|hit| hit.start).collect::<Vec<_>>(),
        vec![250, 750]
    );
    assert!(hits.iter().all(|hit| hit.time_basis == "video_sample"));
    assert_eq!(
        search(
            index::Scope::Tags,
            "instrument",
            std::slice::from_ref(&media)
        )
        .1,
        1
    );
    let mut another = media.clone();
    another.relative = "another.wav".into();
    another.url = "http://127.0.0.1/synthetic/another.wav".into();
    another.key = safety::hash_bytes(another.url.as_bytes());
    assert_eq!(
        search(
            index::Scope::Visuals,
            "piano_visible",
            &[media.clone(), another.clone()]
        )
        .1,
        2
    );
    assert_eq!(
        search(
            index::Scope::Tags,
            "instrument",
            std::slice::from_ref(&another)
        )
        .1,
        0
    );
    let config = Config::default();
    let batch =
        crate::queue::Batch::schedule(&root, &config, true, &[Stage::Classification], &[&media])
            .unwrap();
    assert_eq!(
        batch
            .completed_stage(&media, Stage::Classification)
            .unwrap(),
        None
    );
    batch
        .finish_stage(&media, Stage::Classification, &classification)
        .unwrap();
    assert_eq!(
        batch
            .completed_stage(&media, Stage::Classification)
            .unwrap(),
        Some(classification.artifact.id)
    );
}
