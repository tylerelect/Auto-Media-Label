//! Optional local, single-resource HTTP range bridge. WebDAV credentials never reach FFmpeg.
//! Every upstream GET is conditional on the scanned strong ETag; no silent cache fallback.
use crate::{
    safety,
    webdav::{Dav, Media},
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    io::{BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub struct Bridge {
    pub url: String,
    pub port: u16,
    stop: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
impl Bridge {
    pub fn start(dav: &Dav, m: &Media, cancel: Arc<AtomicBool>) -> Result<Self> {
        ensure!(m.reliable&&m.bytes.is_some_and(|n|n>0),"Direct streaming requires a strong ETag and known nonzero source size; choose retained download or a trusted mount explicitly");
        dav.verify(m)?;
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let token = safety::id();
        let port = listener.local_addr()?.port();
        let url = format!("http://127.0.0.1:{port}/{token}");
        let stop = Arc::new(AtomicBool::new(false));
        let failed = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicUsize::new(0));
        let (s, f) = (stop.clone(), failed.clone());
        let dav = dav.clone();
        let m = m.clone();
        let worker = thread::spawn(move || {
            while !s.load(Ordering::Relaxed) && !cancel.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut socket, _)) => {
                        if active.load(Ordering::Relaxed) >= 8 {
                            let _=socket.write_all(b"HTTP/1.1 503 Service Unavailable\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
                            continue;
                        }
                        active.fetch_add(1, Ordering::Relaxed);
                        let (a, s, f, c, d, m, t) = (
                            active.clone(),
                            s.clone(),
                            f.clone(),
                            cancel.clone(),
                            dav.clone(),
                            m.clone(),
                            token.clone(),
                        );
                        thread::spawn(move || {
                            let result = serve(&mut socket, &d, &m, &t, &s, &c);
                            if result.is_err()
                                && !s.load(Ordering::Relaxed)
                                && !c.load(Ordering::Relaxed)
                            {
                                f.store(true, Ordering::Relaxed);
                            }
                            a.fetch_sub(1, Ordering::Relaxed);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(20))
                    }
                    Err(_) => {
                        f.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            }
            while active.load(Ordering::Relaxed) > 0 {
                thread::sleep(Duration::from_millis(20));
            }
        });
        Ok(Self {
            url,
            port,
            stop,
            failed,
            worker: Some(worker),
        })
    }
    pub fn finish(mut self) -> Result<()> {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(w) = self.worker.take() {
            w.join()
                .map_err(|_| anyhow::anyhow!("Range bridge worker panicked"))?;
        }
        self.check()
    }
    pub fn check(&self) -> Result<()> {
        ensure!(
            !self.failed.load(Ordering::Relaxed),
            "Direct stream encountered a failed request; no result accepted"
        );
        Ok(())
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
    }
}
fn parse_range(value: &str, size: u64) -> Result<(u64, u64)> {
    ensure!(size > 0, "Cannot range an empty resource");
    let spec = value.strip_prefix("bytes=").context("Invalid range unit")?;
    let (a, b) = spec.split_once('-').context("Invalid range syntax")?;
    ensure!(
        !a.is_empty() && !b.contains(','),
        "Only single forward byte ranges are supported"
    );
    let a: u64 = a.parse()?;
    let b = if b.is_empty() {
        size - 1
    } else {
        b.parse::<u64>()?.min(size - 1)
    };
    ensure!(a <= b && a < size, "Unsatisfiable range");
    Ok((a, b))
}
fn serve(
    socket: &mut TcpStream,
    dav: &Dav,
    m: &Media,
    token: &str,
    stop: &AtomicBool,
    cancel: &AtomicBool,
) -> Result<()> {
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(Duration::from_secs(10)))?;
    socket.set_write_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(socket.try_clone()?);
    let mut header = Vec::new();
    let header_started = Instant::now();
    loop {
        if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        ensure!(
            header_started.elapsed() < Duration::from_secs(10),
            "HTTP request header timed out"
        );
        ensure!(header.len() < 16384, "HTTP request too large");
        let mut byte = [0u8; 1];
        reader.read_exact(&mut byte)?;
        header.push(byte[0]);
        if header.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let text = std::str::from_utf8(&header)?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next().context("Missing request")?.split_whitespace();
    let method = first.next().unwrap_or("");
    let target = first.next().unwrap_or("");
    if !["GET", "HEAD"].contains(&method) || target != format!("/{token}") {
        let _ = socket
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return Ok(());
    }
    let mut range = None;
    for line in lines.filter(|l| !l.is_empty()) {
        let (name, value) = line.split_once(':').context("Malformed HTTP header")?;
        if name.eq_ignore_ascii_case("range") {
            ensure!(range.is_none(), "Duplicate Range header");
            range = Some(value.trim());
        }
    }
    let size = m.bytes.context("Unknown source size")?;
    let partial = range.is_some();
    let (a, b) = match range {
        Some(r) => match parse_range(r, size) {
            Ok(v) => v,
            Err(_) => {
                write!(socket,"HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{size}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
                return Ok(());
            }
        },
        None => (0, size - 1),
    };
    let count = b - a + 1;
    // Fetch bounded conditional ranges. A long OCR pause must not keep an
    // upstream HTTP response open until its total-request deadline expires.
    // Each connection buffers at most 4 MiB and retains no file on disk.
    const CHUNK: u64 = 4 * 1024 * 1024;
    let head = method == "HEAD";
    let first_end = b.min(a.saturating_add(CHUNK - 1));
    let mut upstream = Some(dav.range_get(
        m,
        if head && !partial {
            None
        } else {
            Some((a, if head { b } else { first_end }))
        },
        head,
    )?);
    let status = if partial {
        "206 Partial Content"
    } else {
        "200 OK"
    };
    write!(socket,"HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\nContent-Length: {count}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n")?;
    if partial {
        write!(socket, "Content-Range: bytes {a}-{b}/{size}\r\n")?;
    }
    socket.write_all(b"\r\n")?;
    if head {
        return Ok(());
    }
    socket.set_write_timeout(Some(Duration::from_secs(1)))?;
    let mut offset = a;
    while offset <= b {
        if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        let end = b.min(offset.saturating_add(CHUNK - 1));
        let length = (end - offset + 1) as usize;
        let mut response = match upstream.take() {
            Some(r) => r,
            None => dav.range_get(m, Some((offset, end)), false)?,
        };
        let mut data = vec![0u8; length];
        let mut read = 0;
        while read < length {
            if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            let n = response.read(&mut data[read..])?;
            ensure!(n > 0, "Truncated upstream range");
            read += n;
        }
        drop(response);
        let mut written = 0;
        let mut last_progress = Instant::now();
        while written < data.len() {
            if stop.load(Ordering::Relaxed) || cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            match socket.write(&data[written..]) {
                Ok(0) => return Ok(()),
                Ok(n) => {
                    written += n;
                    last_progress = Instant::now();
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::BrokenPipe
                            | std::io::ErrorKind::ConnectionReset
                            | std::io::ErrorKind::ConnectionAborted
                    ) =>
                {
                    return Ok(())
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::Interrupted
                    ) =>
                {
                    ensure!(
                        last_progress.elapsed() < Duration::from_secs(180),
                        "Decoder stopped consuming range data"
                    );
                }
                Err(e) => return Err(e.into()),
            }
        }
        offset = end + 1;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=4-", 10).unwrap(), (4, 9));
        assert_eq!(parse_range("bytes=0-100", 10).unwrap(), (0, 9));
        for v in [
            "bytes=-4",
            "bytes=10-",
            "bytes=3-2",
            "bytes=0-1,4-5",
            "items=0-1",
        ] {
            assert!(parse_range(v, 10).is_err());
        }
    }
}
