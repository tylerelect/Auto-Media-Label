//! Synthetic integration tests use the same stage entry points as the GUI worker.
use crate::{config::Config, pipeline, safety, stream::Bridge, webdav::Dav};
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
    time::Duration,
};

struct Server {
    url: String,
    requests: Arc<Mutex<Vec<String>>>,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Server {
    fn new(blob: Vec<u8>, fault: &'static str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/dav/", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (records, done) = (requests.clone(), stop.clone());
        let worker = thread::spawn(move || {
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
                let mut words = header.split_whitespace();
                let method = words.next().unwrap();
                let path = words.next().unwrap();
                assert!(
                    ["PROPFIND", "GET", "HEAD"].contains(&method),
                    "Unexpected mutation: {method}"
                );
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
                    let item = format!("<d:response><d:href>/dav/organ%20%25.wav</d:href><d:propstat><d:prop><d:resourcetype/><d:getetag>\"v1\"</d:getetag><d:getcontentlength>{}</d:getcontentlength><d:getcontenttype>video/mp4</d:getcontenttype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>", blob.len());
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
fn output() -> PathBuf {
    let p = std::env::temp_dir().join(format!("organizer-integration-{}", safety::id()));
    fs::create_dir(&p).unwrap();
    p.canonicalize().unwrap()
}
#[test]
fn dav_scan_bridge_and_revision_validation() {
    let blob = b"synthetic source bytes".to_vec();
    let server = Server::new(blob.clone(), "");
    let dav = server.dav();
    dav.probe().unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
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
                dav.range_get(&media.unwrap()[0], Some((0, 2)), false)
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
        ("--beam-size", "8"),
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
        let saved =
            pipeline::audio(&config, &dest, &dav, &media, false, &cancel, |_, _| {}).unwrap();
        pipeline::validate_saved(&dest, &saved, &cancel).unwrap();
        assert!((saved.artifact.duration - 1.).abs() < 0.25);
        let hash = safety::hash_file(&saved.path.join("audio.wav"), &cancel).unwrap();
        let reused =
            pipeline::audio(&config, &dest, &dav, &media, false, &cancel, |_, _| {}).unwrap();
        assert_eq!(saved.path, reused.path);
        let forced =
            pipeline::audio(&config, &dest, &dav, &media, true, &cancel, |_, _| {}).unwrap();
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
fn library_search_matches_verified_transcript_and_ocr_text() {
    let root = output();
    let media = seed_audio(&root);
    let cancel = AtomicBool::new(false);
    use pipeline::Stage;
    let audio = pipeline::artifacts(&root, &media, Stage::Audio)
        .unwrap()
        .pop()
        .unwrap();
    let transcript = safety::new_media_run(&root, Stage::Transcript.folder(), &media).unwrap();
    let transcript_text = transcript.join("transcript.txt");
    safety::write_new(&transcript_text, "First line\nVoice Äudio\n".as_bytes()).unwrap();
    safety::write_new(
        &transcript.join("transcript.srt"),
        b"1\n00:00:00,000 --> 00:00:02,000\nFirst line\nVoice \xc3\x84udio\n",
    )
    .unwrap();
    pipeline::commit(
        &root,
        transcript,
        &media,
        Stage::Transcript,
        "test".into(),
        audio.artifact.id,
        2.,
        &["transcript.txt", "transcript.srt"],
        serde_json::json!({}),
        &cancel,
    )
    .unwrap();
    let vision = safety::new_media_run(&root, Stage::Vision.folder(), &media).unwrap();
    let ocr = vision.join("ocr.jsonl");
    safety::json_new(
        &vision.join("vision.json"),
        &serde_json::json!({"ocr":{"file":"ocr.jsonl"}}),
    )
    .unwrap();
    safety::write_new(
        &ocr,
        "{\"timestamp_ms\":0,\"text\":[{\"label\":\"On-screen Café\",\"score\":0.9}]}\n".as_bytes(),
    )
    .unwrap();
    pipeline::commit(
        &root,
        vision,
        &media,
        Stage::Vision,
        "test".into(),
        String::new(),
        2.,
        &["vision.json", "ocr.jsonl"],
        serde_json::json!({"frames_examined":1}),
        &cancel,
    )
    .unwrap();
    for (query, expected) in [
        ("voice äudio", true),
        ("screen café", true),
        ("timestamp_ms", false),
    ] {
        assert_eq!(
            crate::library::matches_saved_text(&root, &media, query, &cancel).unwrap(),
            expected
        );
    }
    let mut app = crate::App::empty(
        Config {
            output: root.to_str().unwrap().into(),
            ..Config::default()
        },
        "test".into(),
        String::new(),
    );
    app.rows = crate::rows(&root, std::slice::from_ref(&media));
    app.text_query = "SCREEN CAFÉ".into();
    app.search_saved_text();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while app.rx.is_some() {
        app.poll();
        assert!(std::time::Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    let (keys, unreadable) = app.text_matches.unwrap();
    assert_eq!(keys, [media.key.clone()].into_iter().collect());
    assert_eq!(unreadable, 0);
    fs::write(&transcript_text, "Tampered transcript\n").unwrap();
    assert!(crate::library::matches_saved_text(&root, &media, "screen café", &cancel).unwrap());
    assert!(crate::library::matches_saved_text(&root, &media, "tampered", &cancel).is_err());
    fs::write(
        &ocr,
        fs::read_to_string(&ocr).unwrap().replace("Café", "Bait"),
    )
    .unwrap();
    assert!(crate::library::matches_saved_text(&root, &media, "bait", &cancel).is_err());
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
    c.whisper_settings.gpu = false; // Explicit CPU selection for this synthetic executable.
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
        ..Config::default()
    };
    let cancel = AtomicBool::new(false);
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
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("Output directory changed"));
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
fn live_read_only_webdav_collection_probe() {
    let path = std::env::var_os("ORGANIZER_LIVE_CONFIG").expect("Set ORGANIZER_LIVE_CONFIG");
    let config: Config = toml::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let cancel = AtomicBool::new(false);
    Dav::connect(&config, &cancel).unwrap().probe().unwrap();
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
    let result = pipeline::audio(&c, &out, &dav, &media, false, &cancel, |_, _| {});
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
        let script = format!("#!/bin/sh\nprintf '%s' '{events}'\n");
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
    assert_eq!(report["local_model_status"], "disabled");
    assert_eq!(report["ocr"]["frames_examined"], 4);
    let timeline = fs::read_to_string(saved.path.join("ocr.jsonl")).unwrap();
    let timestamps: Vec<_> = timeline
        .lines()
        .map(|line| {
            let sample: serde_json::Value = serde_json::from_str(line).unwrap();
            assert_eq!(sample["text"], serde_json::json!([]));
            sample["timestamp_ms"].as_u64().unwrap()
        })
        .collect();
    assert_eq!(timestamps, [0, 1000, 2000, 3000]);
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
    assert_eq!(
        fs::read_to_string(streamed.path.join("ocr.jsonl")).unwrap(),
        timeline
    );
    assert!(!stream_root.join("cache").exists());
    let short_movie = directory.join("single-frame.mp4");
    crate::process::short(
        &stream_config.ffmpeg,
        &[
            "-nostdin",
            "-n",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=blue:size=320x240:rate=4",
            "-frames:v",
            "1",
            "-c:v",
            "libx264",
            short_movie.to_str().unwrap(),
        ],
        &cancel,
    )
    .unwrap();
    let short_server = Server::new(fs::read(short_movie).unwrap(), "");
    let short_dav = short_server.dav();
    let short_media = short_dav.scan(&cancel, |_| {}).unwrap().remove(0);
    let short = crate::vision::analyze(
        &stream_config,
        &output(),
        &short_dav,
        &short_media,
        &cancel,
        false,
        |_, _| {},
    )
    .unwrap();
    assert_eq!(short.artifact.detail["ocr_frames_examined"], 1);
    if std::env::var_os("ORGANIZER_TEST_QWEN").is_some() {
        let local_config = Config {
            vision_model: Default::default(),
            ..stream_config.clone()
        };
        let local = crate::vision::analyze(
            &local_config,
            &stream_root,
            &dav,
            &media,
            &cancel,
            false,
            |_, _| {},
        )
        .unwrap();
        let report: serde_json::Value = safety::read_json(&local.path.join("vision.json")).unwrap();
        assert_eq!(
            report["local_model_status"], "complete",
            "{}",
            report["local_model"]
        );
        let result = &report["local_model"]["result"];
        assert_eq!(result["timestamps_ms"].as_array().unwrap().len(), 3);
        assert_eq!(result["answer"]["observations"], serde_json::json!([]));
        assert!(result["answer"]["subject"].is_null());
        println!(
            "Qwen blank-video check passed, peak process footprint: {} bytes",
            result["peak_bytes"]
        );
    }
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
        eprintln!("Low memory: verified Apple Vision fallback. Local model checks skipped.");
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
    assert_eq!(
        classification.artifact.detail["primary_category"],
        "SF – strength training"
    );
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
        assert_eq!(
            format["predictions"][0]["primary_category"],
            "SF – strength training"
        );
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
