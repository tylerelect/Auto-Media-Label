//! Persistent local Whisper worker client. Validates job boundaries, cancellation and generated outputs before publication.

use crate::{
    pipeline::{cpu_confirmed, gpu_confirmed},
    process::MediaSandbox,
    safety,
};
use anyhow::{ensure, Context, Result};
use std::{
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Stdio},
    sync::{atomic::AtomicBool, mpsc, Mutex},
    thread,
    time::{Duration, Instant},
};

#[cfg(test)]
thread_local! { pub(crate) static FORCE_CLI: std::cell::Cell<bool> = const { std::cell::Cell::new(false) }; }

pub fn executable(cli_hash: &str) -> Option<PathBuf> {
    #[cfg(test)]
    if FORCE_CLI.get() {
        return None;
    }
    let name = format!("whisper-worker-v2-{cli_hash}");
    let host = std::env::current_exe().ok()?;
    let parent = host.parent()?;
    [
        parent.join("../Resources/native").join(&name),
        parent.join("native").join(&name),
        #[cfg(debug_assertions)]
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(&name),
    ]
    .into_iter()
    .find_map(|p| p.canonicalize().ok())
}

enum Event {
    Log(String),
    Files(Vec<u8>, Vec<u8>, Vec<u8>),
}

fn receive(pipe: impl Read, marker: &str, send: mpsc::SyncSender<Event>) -> Result<()> {
    let mut pipe = BufReader::new(pipe);
    loop {
        let mut line = String::new();
        let bytes = (&mut pipe).take(1024 * 1024).read_line(&mut line)?;
        ensure!(
            bytes > 0 && line.ends_with('\n'),
            "Incomplete Whisper worker response"
        );
        if let Some(lengths) = line.strip_prefix(marker) {
            let sizes: Vec<_> = lengths.split_whitespace().collect();
            ensure!(sizes.len() == 3, "Missing Whisper output sizes");
            let read_file = |size: &str, pipe: &mut BufReader<_>| -> Result<Vec<u8>> {
                let size = size.parse::<usize>()?;
                ensure!(size <= 64 * 1024 * 1024, "Whisper output exceeds 64 MiB");
                let mut bytes = vec![0; size];
                pipe.read_exact(&mut bytes)?;
                Ok(bytes)
            };
            send.send(Event::Files(
                read_file(sizes[0], &mut pipe)?,
                read_file(sizes[1], &mut pipe)?,
                read_file(sizes[2], &mut pipe)?,
            ))?;
        } else {
            send.send(Event::Log(line))?;
        }
    }
}

struct Worker {
    key: String,
    child: Child,
    input: ChildStdin,
    events: mpsc::Receiver<Event>,
    backend: Option<String>,
    last_used: Instant,
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Worker {
    fn start(exe: &Path, args: &[String], key: &str) -> Result<Self> {
        let marker = safety::id();
        let mut startup = vec![marker.clone()];
        startup.extend_from_slice(args);
        let mut child = MediaSandbox::default()
            .command(exe.to_str().context("Invalid worker path")?, &startup)?
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let (send, events) = mpsc::sync_channel(64);
        thread::spawn(move || {
            let _ = receive(output, &marker, send);
        });
        Ok(Self {
            key: key.to_owned(),
            child,
            input,
            events,
            backend: None,
            last_used: Instant::now(),
        })
    }
}

#[derive(Default)]
pub struct Session {
    worker: Option<Worker>,
}

pub struct Profile<'a> {
    pub exe: &'a Path,
    pub args: &'a [String],
    pub key: &'a str,
}

impl Session {
    pub fn transcribe(
        &mut self,
        profile: Profile,
        wav: &str,
        cancel: &AtomicBool,
        mut progress: impl FnMut(f32),
        mut guard: impl FnMut() -> Result<()>,
    ) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>, String, bool)> {
        ensure!(
            !wav.contains(['\n', '\r']),
            "Unsupported newline in WAV path"
        );
        safety::check_cancel(cancel)?;
        guard()?;
        let mut cached = self.worker.take();
        if let Some(worker) = &mut cached {
            if worker.key != profile.key
                || worker.last_used.elapsed() >= Duration::from_secs(115)
                || worker.child.try_wait()?.is_some()
            {
                cached = None;
            }
        }
        let reused = cached.is_some();
        let mut worker = match cached.take() {
            Some(worker) => worker,
            None => Worker::start(profile.exe, profile.args, profile.key)?,
        };
        safety::check_cancel(cancel)?;
        guard()?;
        writeln!(worker.input, "{wav}")?;
        worker.input.flush()?;
        let started = Instant::now();
        let mut checked = Instant::now();
        let mut log = String::new();
        loop {
            safety::check_cancel(cancel)?;
            ensure!(
                started.elapsed() < Duration::from_secs(86400),
                "Whisper worker timed out"
            );
            if checked.elapsed() >= Duration::from_secs(1) {
                guard()?;
                checked = Instant::now();
            }
            match worker.events.recv_timeout(Duration::from_millis(100)) {
                Ok(Event::Log(line)) => {
                    ensure!(
                        log.len() + line.len() <= 16 * 1024 * 1024,
                        "Whisper log exceeded 16 MiB"
                    );
                    if let Some(percent) = line
                        .trim()
                        .strip_prefix("progress = ")
                        .and_then(|v| v.strip_suffix('%'))
                        .and_then(|v| v.parse::<u8>().ok())
                    {
                        progress(f32::from(percent.min(99)) / 100.);
                    }
                    log.push_str(&line);
                }
                Ok(Event::Files(txt, srt, evidence)) => {
                    if gpu_confirmed(&log) {
                        worker.backend = log
                            .lines()
                            .find(|line| {
                                line.starts_with("whisper_backend_init_gpu:")
                                    && line.to_lowercase().contains("using")
                            })
                            .map(str::to_owned);
                    } else if cpu_confirmed(&log) {
                        worker.backend = log
                            .lines()
                            .find(|line| cpu_confirmed(line))
                            .map(str::to_owned);
                    } else if let Some(backend) = &worker.backend {
                        log = format!("{backend} (retained context)\n{log}");
                    }
                    // Cancellation or directory replacement can occur while the
                    // final response is in the pipe. Do not accept it or retain
                    // the worker until both checks pass.
                    safety::check_cancel(cancel)?;
                    guard()?;
                    worker.last_used = Instant::now();
                    self.worker = Some(worker);
                    return Ok((txt, srt, evidence, log, reused));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(_) => {
                    anyhow::bail!("Whisper worker exited before returning transcripts: {log}")
                }
            }
        }
    }
}

pub static SESSION: Mutex<Session> = Mutex::new(Session { worker: None });

pub fn release() -> Result<()> {
    SESSION
        .lock()
        .map_err(|_| anyhow::anyhow!("Whisper worker lock failed"))?
        .worker
        .take();
    Ok(())
}
