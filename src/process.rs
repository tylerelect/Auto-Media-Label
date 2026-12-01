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
type LineSink<'a> = &'a mut dyn FnMut(&str) -> Result<()>;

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
