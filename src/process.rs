//! Subprocess ownership, bounded transport, cancellation and macOS sandbox policy. Only approved local outputs and loopback bridge connections are allowed.

use crate::safety::check_cancel;
use anyhow::{bail, ensure, Context, Result};
use std::{
    io::{BufRead, BufReader, Read},
    path::Path,
    process::{Command, Stdio},
    sync::{atomic::AtomicBool, mpsc},
    thread,
    time::{Duration, Instant},
};
#[derive(Debug)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}
type Line = std::result::Result<(bool, String), String>;
const MAX_PNG: usize = 128 * 1024 * 1024;

fn read_png(stream: &mut impl Read) -> Result<Option<Vec<u8>>> {
    let mut signature = [0; 8];
    if stream.read(&mut signature[..1])? == 0 {
        return Ok(None);
    }
    stream.read_exact(&mut signature[1..])?;
    ensure!(
        &signature == b"\x89PNG\r\n\x1a\n",
        "Invalid PNG stream signature"
    );
    let mut data = signature.to_vec();
    loop {
        let mut header = [0; 8];
        stream.read_exact(&mut header)?;
        let len = u32::from_be_bytes(header[..4].try_into()?) as usize;
        let end = data
            .len()
            .checked_add(12)
            .and_then(|n| n.checked_add(len))
            .context("PNG length overflow")?;
        ensure!(end <= MAX_PNG, "PNG frame exceeds 128 MiB");
        if data.len() == 8 {
            ensure!(&header[4..] == b"IHDR" && len == 13, "PNG missing IHDR");
        }
        data.extend_from_slice(&header);
        let offset = data.len();
        data.resize(end, 0);
        stream.read_exact(&mut data[offset..])?;
        if &header[4..] == b"IEND" {
            ensure!(len == 0, "Invalid PNG IEND");
            return Ok(Some(data));
        }
    }
}

// Bound both individual lines and the queue; never allocate an unlimited child-output line.
fn drain<R: Read>(stream: R, is_stdout: bool, tx: mpsc::SyncSender<Line>) {
    let mut r = BufReader::new(stream);
    loop {
        let mut bytes = vec![];
        match r
            .by_ref()
            .take(1024 * 1024 + 1)
            .read_until(b'\n', &mut bytes)
        {
            Ok(0) => break,
            Ok(_) if bytes.len() > 1024 * 1024 => {
                let _ = tx.send(Err("Child output line exceeded 1 MiB".into()));
                break;
            }
            Ok(_) => {
                if bytes.last() == Some(&b'\n') {
                    bytes.pop();
                }
                if bytes.last() == Some(&b'\r') {
                    bytes.pop();
                }
                match String::from_utf8(bytes) {
                    Ok(s) => {
                        if tx.send(Ok((is_stdout, s))).is_err() {
                            break;
                        }
                    }
                    Err(_) => {
                        let _ = tx.send(Err("Child output was not UTF-8".into()));
                        break;
                    }
                }
            }
            Err(e) => {
                let _ = tx.send(Err(format!("Child pipe read failed: {e}")));
                break;
            }
        }
    }
}
pub fn run<F: FnMut(&str)>(
    exe: &str,
    args: &[String],
    cancel: &AtomicBool,
    timeout: Duration,
    on_line: F,
) -> Result<Output> {
    let mut cmd = Command::new(exe);
    cmd.args(args);
    run_command(cmd, exe, cancel, timeout, on_line, || Ok(()), None)
}

/// Media tools may only create or write the explicitly named new outputs.
/// For range streaming, FFmpeg can connect only to the bridge's ephemeral port.
#[derive(Default)]
pub struct MediaSandbox<'a> {
    pub outputs: &'a [&'a Path],
    pub bridge_port: Option<u16>,
}
impl MediaSandbox<'_> {
    pub fn run(
        &self,
        exe: &str,
        args: &[String],
        cancel: &AtomicBool,
        timeout: Duration,
    ) -> Result<Output> {
        self.run_guarded(exe, args, cancel, timeout, |_| {}, || Ok(()))
    }

    pub fn short(&self, exe: &str, args: &[&str], cancel: &AtomicBool) -> Result<Output> {
        self.run(
            exe,
            &args.iter().map(|arg| (*arg).into()).collect::<Vec<_>>(),
            cancel,
            Duration::from_secs(45),
        )
    }

    pub fn run_guarded<F: FnMut(&str), G: FnMut() -> Result<()>>(
        &self,
        exe: &str,
        args: &[String],
        cancel: &AtomicBool,
        timeout: Duration,
        on_line: F,
        guard: G,
    ) -> Result<Output> {
        let guard = self.guard_directories(guard)?;
        let _reservation = crate::safety::reserve_external(self.outputs)?;
        run_command(
            self.command(exe, args)?,
            exe,
            cancel,
            timeout,
            on_line,
            guard,
            None,
        )
    }

    pub fn stream_stdout(
        &self,
        exe: &str,
        args: &[String],
        cancel: &AtomicBool,
        timeout: Duration,
        sink: &mut dyn FnMut(&str) -> Result<()>,
        guard: impl FnMut() -> Result<()>,
    ) -> Result<Output> {
        let guard = self.guard_directories(guard)?;
        let _reservation = crate::safety::reserve_external(self.outputs)?;
        run_command(
            self.command(exe, args)?,
            exe,
            cancel,
            timeout,
            |_| {},
            guard,
            Some(sink),
        )
    }

    /// Stream raw video frames and their showinfo metadata in presentation order.
    /// Separate bounded pipe readers avoid deadlocks; no media is written by FFmpeg.
    pub fn stream_frames(
        &self,
        exe: &str,
        args: &[String],
        frame_bytes: usize,
        png: bool,
        cancel: &AtomicBool,
        timeout: Duration,
        mut sink: impl FnMut(&str, &str, Vec<u8>) -> Result<()>,
        mut guard: impl FnMut() -> Result<()>,
    ) -> Result<()> {
        ensure!(
            (1..=128 * 1024 * 1024).contains(&frame_bytes),
            "Unsupported decoded frame size"
        );
        check_cancel(cancel)?;
        guard()?;
        let _reservation = crate::safety::reserve_external(self.outputs)?;
        let mut cmd = self.command(exe, args)?;
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for key in [
            "http_proxy",
            "https_proxy",
            "all_proxy",
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
        ] {
            cmd.env_remove(key);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().context("Start FFmpeg raw frame decoder")?;
        let mut stdout = child.stdout.take().unwrap();
        let stderr = child.stderr.take().unwrap();
        let (ftx, frx) = mpsc::sync_channel::<Result<Vec<u8>>>(1);
        let (ltx, lrx) = mpsc::sync_channel::<Line>(128);
        thread::spawn(move || loop {
            if png {
                match read_png(&mut stdout) {
                    Ok(Some(data)) => {
                        if ftx.send(Ok(data)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => break,
                    Err(error) => {
                        let _ = ftx.send(Err(error));
                        break;
                    }
                }
                continue;
            }
            let mut data = vec![0; frame_bytes];
            match stdout.read(&mut data[..1]) {
                Ok(0) => break,
                Ok(_) => {
                    let result = stdout
                        .read_exact(&mut data[1..])
                        .map(|_| data)
                        .context("Truncated raw video frame");
                    let failed = result.is_err();
                    if ftx.send(result).is_err() || failed {
                        break;
                    }
                }
                Err(e) => {
                    let _ = ftx.send(Err(e.into()));
                    break;
                }
            }
        });
        thread::spawn(move || drain(stderr, false, ltx));
        let start = Instant::now();
        let mut last_guard = start;
        let mut infos = std::collections::VecDeque::<String>::new();
        let mut frame = None;
        let mut frames_closed = false;
        let mut logs_closed = false;
        let mut exit = None;
        let mut tail = String::new();
        let mut time_base: Option<String> = None;
        let result = (|| -> Result<()> {
            loop {
                check_cancel(cancel)?;
                ensure!(start.elapsed() < timeout, "FFmpeg raw decode timed out");
                if last_guard.elapsed() >= Duration::from_secs(1) {
                    guard()?;
                    last_guard = Instant::now();
                }
                for _ in 0..128 {
                    match lrx.try_recv() {
                        Ok(line) => {
                            let (_, line) = line.map_err(anyhow::Error::msg)?;
                            if line.contains("Parsed_showinfo")
                                && line.contains("config in time_base:")
                            {
                                let tb = line
                                    .split_once("config in time_base:")
                                    .unwrap()
                                    .1
                                    .split(',')
                                    .next()
                                    .unwrap()
                                    .trim();
                                ensure!(
                                    time_base.as_deref().is_none_or(|old| old == tb),
                                    "FFmpeg time base changed"
                                );
                                time_base = Some(tb.into());
                            } else if line.contains("Parsed_showinfo")
                                && line.contains("pts_time:")
                                && line.contains(" n:")
                            {
                                infos.push_back(line);
                                ensure!(infos.len() <= 64, "FFmpeg frame metadata outran pixels");
                            } else {
                                tail = line.chars().take(2000).collect();
                            }
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            logs_closed = true;
                            break;
                        }
                    }
                }
                if frame.is_none() && !frames_closed {
                    match frx.try_recv() {
                        Ok(data) => frame = Some(data?),
                        Err(mpsc::TryRecvError::Empty) => {}
                        Err(mpsc::TryRecvError::Disconnected) => frames_closed = true,
                    }
                }
                if frame.is_some() && !infos.is_empty() {
                    sink(
                        time_base.as_deref().context("Missing FFmpeg time base")?,
                        &infos.pop_front().unwrap(),
                        frame.take().unwrap(),
                    )?;
                    continue;
                }
                if exit.is_none() {
                    exit = child.try_wait()?;
                }
                if let Some(status) = &exit {
                    ensure!(
                        status.success(),
                        "FFmpeg raw decoder exited {status}: {tail}"
                    );
                    if frames_closed && logs_closed {
                        ensure!(
                            frame.is_none() && infos.is_empty(),
                            "Unpaired frame timestamps or pixels"
                        );
                        return Ok(());
                    }
                }
                ensure!(
                    !(logs_closed && infos.is_empty() && frame.is_some()),
                    "Raw frame lacks a timestamp"
                );
                ensure!(
                    !(frames_closed && !infos.is_empty()),
                    "Timestamp lacks a raw frame"
                );
                thread::sleep(Duration::from_millis(2));
            }
        })();
        if result.is_err() {
            #[cfg(unix)]
            unsafe {
                libc::kill(-(child.id() as i32), libc::SIGKILL);
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        result?;
        guard()?;
        check_cancel(cancel)
    }

    fn guard_directories<G: FnMut() -> Result<()>>(
        &self,
        mut guard: G,
    ) -> Result<impl FnMut() -> Result<()>> {
        let mut parents = std::collections::BTreeMap::new();
        for output in self.outputs {
            let path = output.parent().context("Missing output directory")?;
            if !parents.contains_key(path) {
                let pinned = crate::safety::pinned_directory(path)?;
                crate::safety::check_directory_identity(path, &pinned)?;
                parents.insert(path.to_owned(), pinned);
            }
        }
        Ok(move || {
            for (path, pinned) in &parents {
                crate::safety::check_directory_identity(path, pinned)?;
            }
            guard()
        })
    }

    pub(crate) fn command(&self, exe: &str, args: &[String]) -> Result<Command> {
        ensure!(
            cfg!(target_os = "macos"),
            "Media tool sandbox requires macOS"
        );
        let mut profile = String::from(
            "(version 1)(allow default)(deny file-write*)(deny network*)(deny process-fork)",
        );
        let mut definitions = Vec::new();
        for (i, path) in self.outputs.iter().enumerate() {
            let parent = path
                .parent()
                .context("Output must have a parent directory")?;
            ensure!(
                parent.is_absolute() && parent.canonicalize()? == parent,
                "Sandbox output parent is not canonical"
            );
            ensure!(
                matches!(std::fs::symlink_metadata(path), Err(e) if e.kind() == std::io::ErrorKind::NotFound),
                "Sandbox output already exists or cannot be checked"
            );
            let key = format!("OUTPUT{i}");
            profile.push_str(&format!(
                "(allow file-write-create file-write-data (literal (param \"{key}\")))"
            ));
            definitions.push(format!(
                "{key}={}",
                path.to_str().context("Non-UTF8 sandbox output path")?
            ));
        }
        if let Some(port) = self.bridge_port {
            profile.push_str("(allow network-outbound (remote ip (param \"BRIDGE\")))");
            definitions.push(format!("BRIDGE=localhost:{port}"));
        }
        let mut cmd = Command::new("/usr/bin/sandbox-exec");
        cmd.args(["-p", &profile]);
        for definition in definitions {
            cmd.args(["-D", &definition]);
        }
        cmd.arg(crate::safety::resolve_executable(exe)?).args(args);
        if let Some(cap) = crate::safety::artifact_cap(self.outputs)? {
            use std::os::unix::process::CommandExt;
            let cap: libc::rlim_t = cap
                .try_into()
                .context("Artifact limit exceeds platform range")?;
            // Child only; never alter the parent process's limits. Do not raise an inherited limit.
            unsafe {
                cmd.pre_exec(move || {
                    let mut limit = std::mem::MaybeUninit::<libc::rlimit>::uninit();
                    if libc::getrlimit(libc::RLIMIT_FSIZE, limit.as_mut_ptr()) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    let mut limit = limit.assume_init();
                    limit.rlim_cur = limit.rlim_cur.min(cap);
                    limit.rlim_max = limit.rlim_max.min(cap);
                    if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        Ok(cmd)
    }
}

/// Warm Apple's compiler caches using only the bundled helper's generated image.
/// Media decoding and recognition always continue under the strict MediaSandbox.
#[cfg(target_os = "macos")]
pub fn warm_synthetic_ocr(exe: &Path, cancel: &AtomicBool) -> Result<Output> {
    let mut cmd = Command::new("/usr/bin/sandbox-exec");
    cmd.args([
        "-p",
        "(version 1)(allow default)(deny file-write*)(deny network*)(deny process-fork)\
         (allow file-write* (subpath (param \"CACHE\")) (subpath (param \"TEMP\")))",
    ]);
    for (key, variable, leaf) in [
        ("CACHE", "DARWIN_USER_CACHE_DIR", "C"),
        ("TEMP", "DARWIN_USER_TEMP_DIR", "T"),
    ] {
        let directory = short("/usr/bin/getconf", &[variable], cancel)?;
        let directory = Path::new(directory.stdout.trim()).canonicalize()?;
        ensure!(
            directory.starts_with("/private/var/folders") && directory.ends_with(leaf),
            "Unexpected macOS compiler cache directory"
        );
        cmd.args(["-D", &format!("{key}={}", directory.display())]);
    }
    cmd.arg(exe).arg("ocr-smoke");
    let deadline = std::time::Instant::now() + Duration::from_secs(45);
    let mut retry = Command::new("/usr/bin/sandbox-exec");
    retry.args(cmd.get_args());
    match run_command(
        cmd,
        "Synthetic Vision OCR cache warmup",
        cancel,
        Duration::from_secs(45),
        |_| {},
        || Ok(()),
        None,
    ) {
        Ok(output) => Ok(output),
        Err(error) => {
            // Retry once in a fresh process after compiler initialization.
            crate::safety::check_cancel(cancel)?;
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            anyhow::ensure!(
                !remaining.is_zero(),
                "Synthetic Vision OCR warmup: {error:#}"
            );
            run_command(
                retry,
                "Synthetic Vision OCR cache warmup retry",
                cancel,
                remaining,
                |_| {},
                || Ok(()),
                None,
            )
            .with_context(|| format!("Initial warmup failed: {error:#}"))
        }
    }
}

/// Encode only selected raw frames using one sandboxed FFmpeg process per
/// frame layout. One request in flight, bounded PNG output, cancellable wait.
enum PngEvent {
    Image(Vec<u8>),
    Error(String),
}
pub(crate) struct PngEncoder {
    child: std::process::Child,
    input: Option<mpsc::SyncSender<Vec<u8>>>,
    events: mpsc::Receiver<PngEvent>,
    pub dimensions: (u32, u32),
    frame_bytes: usize,
}
impl PngEncoder {
    pub fn start(exe: &str, width: u32, height: u32, cancel: &AtomicBool) -> Result<Self> {
        check_cancel(cancel)?;
        let frame_bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|n| n.checked_mul(4))
            .context("PNG encoder dimensions overflow")?;
        ensure!(
            width > 0 && height > 0 && width <= 16384 && height <= 16384 && frame_bytes <= MAX_PNG,
            "Unsupported PNG encoder dimensions"
        );
        let dimensions = format!("{width}x{height}");
        let args = [
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-xerror",
            "-protocol_whitelist",
            "pipe",
            "-f",
            "rawvideo",
            "-pixel_format",
            "bgra",
            "-video_size",
            &dimensions,
            "-framerate",
            "1",
            "-probesize",
            "32",
            "-analyzeduration",
            "0",
            "-i",
            "pipe:0",
            "-an",
            "-threads:v",
            "1",
            "-c:v",
            "png",
            "-pix_fmt",
            "rgba",
            "-f",
            "image2pipe",
            "-flush_packets",
            "1",
            "pipe:1",
        ]
        .map(str::to_owned);
        let mut cmd = MediaSandbox::default().command(exe, &args)?;
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().context("Start selected-frame PNG encoder")?;
        let mut stdin = child.stdin.take().expect("piped PNG input");
        let mut stdout = child.stdout.take().expect("piped PNG output");
        let stderr = child.stderr.take().expect("piped PNG diagnostics");
        let (input, requests) = mpsc::sync_channel::<Vec<u8>>(1);
        let (tx, events) = mpsc::sync_channel::<PngEvent>(2);
        let write_tx = tx.clone();
        thread::spawn(move || {
            use std::io::Write;
            while let Ok(frame) = requests.recv() {
                if let Err(error) = stdin.write_all(&frame).and_then(|_| stdin.flush()) {
                    let _ = write_tx.send(PngEvent::Error(format!("PNG encoder input: {error}")));
                    break;
                }
            }
        });
        let image_tx = tx.clone();
        thread::spawn(move || loop {
            match read_png(&mut stdout) {
                Ok(Some(image)) => {
                    if image_tx.send(PngEvent::Image(image)).is_err() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    let _ =
                        image_tx.send(PngEvent::Error(format!("PNG encoder output: {error:#}")));
                    break;
                }
            }
        });
        thread::spawn(move || {
            // Error-only FFmpeg stderr. Reject any bytes, even on exit 0.
            let mut reader = BufReader::new(stderr);
            let mut data = Vec::new();
            match reader.by_ref().take(4097).read_until(b'\n', &mut data) {
                Ok(0) => (),
                Ok(_) => {
                    let _ = tx.send(PngEvent::Error(format!(
                        "PNG encoder diagnostic: {}",
                        String::from_utf8_lossy(&data)
                    )));
                }
                Err(error) => {
                    let _ = tx.send(PngEvent::Error(format!(
                        "PNG encoder diagnostic pipe: {error}"
                    )));
                }
            }
        });
        Ok(Self {
            child,
            input: Some(input),
            events,
            dimensions: (width, height),
            frame_bytes,
        })
    }
    pub fn encode(&mut self, pixels: Vec<u8>, cancel: &AtomicBool) -> Result<Vec<u8>> {
        check_cancel(cancel)?;
        ensure!(
            pixels.len() == self.frame_bytes,
            "Unexpected PNG input frame length"
        );
        self.input
            .as_ref()
            .context("Closed PNG encoder")?
            .try_send(pixels)
            .map_err(|_| anyhow::anyhow!("PNG encoder busy or closed"))?;
        let started = Instant::now();
        loop {
            check_cancel(cancel)?;
            ensure!(
                started.elapsed() < Duration::from_secs(120),
                "Selected-frame PNG encoding timed out"
            );
            match self.events.recv_timeout(Duration::from_millis(25)) {
                Ok(PngEvent::Image(image)) => {
                    check_cancel(cancel)?;
                    ensure!(
                        image.len() >= 33
                            && (
                                u32::from_be_bytes(image[16..20].try_into()?),
                                u32::from_be_bytes(image[20..24].try_into()?)
                            ) == self.dimensions,
                        "PNG encoder dimensions mismatch"
                    );
                    return Ok(image);
                }
                Ok(PngEvent::Error(error)) => bail!("{error}"),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    bail!("PNG encoder closed before response")
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(status) = self.child.try_wait()? {
                        bail!("PNG encoder exited {status}");
                    }
                }
            }
        }
    }
    pub fn finish(mut self, cancel: &AtomicBool) -> Result<()> {
        self.input.take();
        let started = Instant::now();
        loop {
            check_cancel(cancel)?;
            ensure!(
                started.elapsed() < Duration::from_secs(10),
                "PNG encoder shutdown timed out"
            );
            match self.events.recv_timeout(Duration::from_millis(25)) {
                Ok(PngEvent::Image(_)) => bail!("Unexpected extra PNG encoder frame"),
                Ok(PngEvent::Error(error)) => bail!("{error}"),
                Err(mpsc::RecvTimeoutError::Timeout) => (),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if let Some(status) = self.child.try_wait()? {
                        ensure!(status.success(), "PNG encoder exited {status}");
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
}
impl Drop for PngEncoder {
    fn drop(&mut self) {
        self.input.take();
        if self.child.try_wait().ok().flatten().is_none() {
            #[cfg(unix)]
            unsafe {
                libc::kill(-(self.child.id() as i32), libc::SIGKILL);
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// One persistent OCR helper per fallback attempt. The channel carries one
/// request, avoiding both unbounded image queues and per-frame process startup.
enum OcrInput {
    Raw(u32, u32, Vec<u8>),
    Image(String),
}
pub(crate) struct RawOcrWorker {
    child: std::process::Child,
    input: Option<mpsc::SyncSender<OcrInput>>,
    events: mpsc::Receiver<Line>,
}
impl RawOcrWorker {
    pub fn start(exe: &str, mode: &str, cancel: &AtomicBool) -> Result<Self> {
        Self::start_protocol(exe, mode, "ocr-raw-stream", cancel)
    }
    pub fn start_images(exe: &str, mode: &str, cancel: &AtomicBool) -> Result<Self> {
        Self::start_protocol(exe, mode, "ocr-image-stream", cancel)
    }
    fn start_protocol(exe: &str, mode: &str, protocol: &str, cancel: &AtomicBool) -> Result<Self> {
        check_cancel(cancel)?;
        let mut cmd = MediaSandbox::default().command(exe, &[protocol.into(), mode.into()])?;
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut child = cmd.spawn().context("Start persistent OCR helper")?;
        let mut stdin = child.stdin.take().expect("piped OCR input");
        let stdout = child.stdout.take().expect("piped OCR output");
        let stderr = child.stderr.take().expect("piped OCR diagnostics");
        let (input, requests) = mpsc::sync_channel::<OcrInput>(1);
        let (events_tx, events) = mpsc::sync_channel::<Line>(32);
        let writer_events = events_tx.clone();
        thread::spawn(move || {
            use std::io::Write;
            while let Ok(request) = requests.recv() {
                let sent = match request {
                    OcrInput::Raw(w, h, pixels) => stdin
                        .write_all(&w.to_be_bytes())
                        .and_then(|_| stdin.write_all(&h.to_be_bytes()))
                        .and_then(|_| stdin.write_all(&pixels)),
                    OcrInput::Image(path) => stdin
                        .write_all(path.as_bytes())
                        .and_then(|_| stdin.write_all(b"\n")),
                }
                .and_then(|_| stdin.flush());
                if let Err(e) = sent {
                    let _ = writer_events.send(Err(format!("OCR frame pipe: {e}")));
                    break;
                }
            }
        });
        let stdout_tx = events_tx.clone();
        thread::spawn(move || drain(stdout, true, stdout_tx));
        thread::spawn(move || drain(stderr, false, events_tx));
        Ok(Self {
            child,
            input: Some(input),
            events,
        })
    }

    pub fn recognize(
        &mut self,
        width: u32,
        height: u32,
        pixels: Vec<u8>,
        cancel: &AtomicBool,
        guard: impl FnMut() -> Result<()>,
    ) -> Result<String> {
        check_cancel(cancel)?;
        ensure!(
            width > 0
                && height > 0
                && width <= 16384
                && height <= 16384
                && pixels.len() <= 128 * 1024 * 1024
                && (width as usize)
                    .checked_mul(height as usize)
                    .and_then(|n| n.checked_mul(4))
                    == Some(pixels.len()),
            "Invalid OCR frame layout"
        );
        self.request(OcrInput::Raw(width, height, pixels), cancel, guard)
    }
    pub fn recognize_file(
        &mut self,
        path: &Path,
        cancel: &AtomicBool,
        guard: impl FnMut() -> Result<()>,
    ) -> Result<String> {
        let path = path.to_str().context("Non-UTF8 screenshot path")?;
        ensure!(path.len() <= 16_384, "Screenshot path too long");
        self.request(OcrInput::Image(serde_json::to_string(path)?), cancel, guard)
    }
    fn request(
        &mut self,
        input: OcrInput,
        cancel: &AtomicBool,
        mut guard: impl FnMut() -> Result<()>,
    ) -> Result<String> {
        check_cancel(cancel)?;
        self.input
            .as_ref()
            .context("Closed OCR worker")?
            .try_send(input)
            .map_err(|_| anyhow::anyhow!("OCR worker is busy or closed"))?;
        let started = Instant::now();
        let mut last_guard = started;
        let mut tail = String::new();
        loop {
            check_cancel(cancel)?;
            ensure!(
                started.elapsed() < Duration::from_secs(120),
                "OCR recognition timed out"
            );
            if last_guard.elapsed() >= Duration::from_secs(1) {
                guard()?;
                last_guard = Instant::now();
            }
            match self.events.recv_timeout(Duration::from_millis(25)) {
                Ok(Ok((true, line))) => {
                    check_cancel(cancel)?;
                    return Ok(line);
                }
                Ok(Ok((false, line))) => tail = line.chars().take(2000).collect(),
                Ok(Err(e)) => bail!("{e}"),
                Err(mpsc::RecvTimeoutError::Disconnected) => bail!("OCR helper closed: {tail}"),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(status) = self.child.try_wait()? {
                        bail!("OCR helper exited {status}: {tail}");
                    }
                }
            }
        }
    }

    /// Close input after the last request and require a clean helper exit.
    pub fn finish(mut self, cancel: &AtomicBool) -> Result<()> {
        self.input.take();
        let started = Instant::now();
        loop {
            check_cancel(cancel)?;
            ensure!(
                started.elapsed() < Duration::from_secs(10),
                "OCR helper shutdown timed out"
            );
            match self.events.recv_timeout(Duration::from_millis(25)) {
                Ok(Ok((true, _))) => bail!("Unexpected extra OCR response"),
                Ok(Err(e)) => bail!("{e}"),
                Ok(Ok((false, _))) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if let Some(status) = self.child.try_wait()? {
                        ensure!(status.success(), "OCR helper exited {status}");
                        return Ok(());
                    }
                    thread::sleep(Duration::from_millis(10));
                }
            }
        }
    }
}
impl Drop for RawOcrWorker {
    fn drop(&mut self) {
        self.input.take();
        // A cancelled or failed recognition never leaves a child running.
        if self.child.try_wait().ok().flatten().is_none() {
            #[cfg(unix)]
            unsafe {
                libc::kill(-(self.child.id() as i32), libc::SIGKILL);
            }
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

type LineSink<'a> = &'a mut dyn FnMut(&str) -> Result<()>;

/// Common bounded subprocess loop; cancellation kills the isolated process group and rejects partial output.
fn run_command<F: FnMut(&str), G: FnMut() -> Result<()>>(
    mut cmd: Command,
    exe: &str,
    cancel: &AtomicBool,
    timeout: Duration,
    mut on_line: F,
    mut guard: G,
    mut stdout_sink: Option<LineSink<'_>>,
) -> Result<Output> {
    check_cancel(cancel)?;
    guard()?;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // Tools are local-only; don't allow inherited proxy configuration to redirect loopback traffic.
    for key in [
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
    ] {
        cmd.env_remove(key);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Cannot execute {exe}; check dependency path"))?;
    let (tx, rx) = mpsc::sync_channel::<Line>(256);
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let a = tx.clone();
    thread::spawn(move || drain(stdout, true, a));
    thread::spawn(move || drain(stderr, false, tx));
    let start = Instant::now();
    let mut last_guard = start;
    let mut out = Output {
        stdout: String::new(),
        stderr: String::new(),
        truncated: false,
    };
    let mut record = |line: Line, out: &mut Output| -> Result<()> {
        let (is_stdout, line) = line.map_err(anyhow::Error::msg)?;
        if is_stdout {
            if let Some(sink) = &mut stdout_sink {
                return sink(&line);
            }
        }
        on_line(&line);
        let s = if is_stdout {
            &mut out.stdout
        } else {
            &mut out.stderr
        };
        if s.len().saturating_add(line.len() + 1) > 32 * 1024 * 1024 {
            out.truncated = true;
            bail!("Child output exceeds 32 MiB; not accepted");
        }
        s.push_str(&line);
        s.push('\n');
        Ok(())
    };
    let mut exited = None;
    let mut closed = false;
    let result = (|| -> Result<()> {
        loop {
            for _ in 0..256 {
                match rx.try_recv() {
                    Ok(line) => record(line, &mut out)?,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        closed = true;
                        break;
                    }
                }
            }
            check_cancel(cancel)?;
            if start.elapsed() > timeout {
                bail!("{exe} timed out; partial outputs retained");
            }
            if last_guard.elapsed() >= Duration::from_secs(1) {
                guard()?;
                last_guard = Instant::now();
            }
            if exited.is_none() {
                if let Some(s) = child.try_wait()? {
                    exited = Some((s, Instant::now()));
                }
            }
            if let Some((status, at)) = &exited {
                if closed {
                    if !status.success() {
                        let tail = out
                            .stderr
                            .chars()
                            .rev()
                            .take(2000)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<String>();
                        bail!("{exe} exited {status}: {tail}");
                    }
                    return Ok(());
                }
                if at.elapsed() > Duration::from_secs(5) {
                    bail!("Child exited but output pipes remained open; result rejected");
                }
            }
            thread::sleep(Duration::from_millis(20));
        }
    })();
    if result.is_err() {
        // Group was created for this child only. Kill descendants as well on Unix, including macOS.
        #[cfg(unix)]
        unsafe {
            // Only explicit cancellation allows a short graceful exit. A
            // failed output lease or thermal guard must stop writes immediately.
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                libc::kill(-(child.id() as i32), libc::SIGTERM);
                thread::sleep(Duration::from_millis(250));
            }
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
        if exited.is_none() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    result?;
    guard()?;
    check_cancel(cancel)?;
    Ok(out)
}
pub fn short(exe: &str, args: &[&str], cancel: &AtomicBool) -> Result<Output> {
    run(
        exe,
        &args.iter().map(|x| x.to_string()).collect::<Vec<_>>(),
        cancel,
        Duration::from_secs(45),
        |_| {},
    )
}
#[cfg(all(test, unix))]
mod tests {
    use super::*;
    #[test]
    fn output_and_error() {
        let c = AtomicBool::new(false);
        let o = short(
            "/bin/sh",
            &["-c", "printf 'hello\\n'; printf 'diagnostic\\n' >&2"],
            &c,
        )
        .unwrap();
        assert_eq!(o.stdout, "hello\n");
        assert_eq!(o.stderr, "diagnostic\n");
        assert!(short("/bin/sh", &["-c", "exit 7"], &c).is_err());
    }
    #[test]
    fn timeout() {
        let c = AtomicBool::new(false);
        let now = Instant::now();
        assert!(run(
            "/bin/sh",
            &["-c".into(), "sleep 20".into()],
            &c,
            Duration::from_millis(200),
            |_| {}
        )
        .is_err());
        assert!(now.elapsed() < Duration::from_secs(5));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod selected_png_native_tests {
    use super::*;
    /// Uses the actual sandboxed FFmpeg helper; no originals or output paths.
    #[test]
    #[ignore = "requires macOS sandbox and installed FFmpeg"]
    fn real_selected_png_encoder_roundtrip_and_cancel() {
        let cancel = AtomicBool::new(false);
        let ffmpeg = std::env::var("ORGANIZER_FFMPEG").unwrap_or_else(|_| "ffmpeg".into());
        let mut worker = PngEncoder::start(&ffmpeg, 96, 54, &cancel).unwrap();
        for pixel in [[17u8, 23, 199, 255], [88u8, 11, 42, 128]] {
            let raw = pixel.repeat(96 * 54);
            let png = worker.encode(raw, &cancel).unwrap();
            let image = image::load_from_memory(&png).unwrap().to_rgba8();
            assert_eq!(image.dimensions(), (96, 54));
            assert!(image
                .pixels()
                .all(|p| p.0 == [pixel[2], pixel[1], pixel[0], pixel[3]]));
        }
        worker.finish(&cancel).unwrap();
        let mut worker = PngEncoder::start(&ffmpeg, 96, 54, &cancel).unwrap();
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(worker.encode(vec![0; 96 * 54 * 4], &cancel).is_err());
        drop(worker);
    }
}

#[cfg(all(test, unix))]
mod descendant_tests {
    use super::*;
    #[test]
    fn timeout_kills_descendants_after_parent_exits() {
        let marker = std::env::temp_dir().join(format!("organizer-child-{}", crate::safety::id()));
        let script = format!(
            "(sleep 0.6; printf survived > '{}') & exit 0",
            marker.display()
        );
        let result = run(
            "/bin/sh",
            &["-c".into(), script],
            &AtomicBool::new(false),
            Duration::from_millis(200),
            |_| {},
        );
        assert!(result.is_err());
        thread::sleep(Duration::from_millis(700));
        assert!(
            !marker.exists(),
            "Descendant continued writing after cancellation"
        );
    }
}
