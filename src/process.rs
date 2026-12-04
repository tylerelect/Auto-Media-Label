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
        use std::os::unix::fs::MetadataExt;
        let mut parents = std::collections::BTreeMap::new();
        for output in self.outputs {
            let path = output.parent().context("Missing output directory")?;
            if !parents.contains_key(path) {
                parents.insert(path.to_owned(), crate::safety::pinned_directory(path)?);
            }
        }
        Ok(move || {
            for (path, pinned) in &parents {
                let named = crate::safety::pinned_directory(path)
                    .with_context(|| format!("Output directory changed: {}", path.display()))?
                    .metadata()?;
                let original = pinned.metadata()?;
                ensure!(
                    original.dev() == named.dev() && original.ino() == named.ino(),
                    "Output directory changed: {}",
                    path.display()
                );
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
        Ok(cmd)
    }
}
/// One persistent OCR helper per fallback attempt. The channel carries one
/// request, avoiding both unbounded image queues and per-frame process startup.
pub(crate) struct RawOcrWorker {
    child: std::process::Child,
    input: Option<mpsc::SyncSender<(u32, u32, Vec<u8>)>>,
    events: mpsc::Receiver<Line>,
}
impl RawOcrWorker {
    pub fn start(exe: &str, mode: &str, cancel: &AtomicBool) -> Result<Self> {
        check_cancel(cancel)?;
        let mut cmd =
            MediaSandbox::default().command(exe, &["ocr-raw-stream".into(), mode.into()])?;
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
        let (input, requests) = mpsc::sync_channel::<(u32, u32, Vec<u8>)>(1);
        let (events_tx, events) = mpsc::sync_channel::<Line>(32);
        let writer_events = events_tx.clone();
        thread::spawn(move || {
            use std::io::Write;
            while let Ok((w, h, pixels)) = requests.recv() {
                let sent = stdin
                    .write_all(&w.to_be_bytes())
                    .and_then(|_| stdin.write_all(&h.to_be_bytes()))
                    .and_then(|_| stdin.write_all(&pixels))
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
        self.input
            .as_ref()
            .context("Closed OCR worker")?
            .try_send((width, height, pixels))
            .map_err(|_| anyhow::anyhow!("OCR worker is busy or closed"))?;
        let started = Instant::now();
        let mut tail = String::new();
        loop {
            check_cancel(cancel)?;
            ensure!(
                started.elapsed() < Duration::from_secs(120),
                "OCR recognition timed out"
            );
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
