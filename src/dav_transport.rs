//! Interruptible HTTP transport for synchronous WebDAV workers.
//! A request owns its runtime; cancellation drops the pending HTTP future and
//! response instead of leaving a detached blocking request reading the source.
use anyhow::{bail, Context, Result};
use reqwest::{Client, RequestBuilder, Response};
use std::{
    future::Future,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tokio::runtime::{Builder, Runtime};

const POLL: Duration = Duration::from_millis(100);
const HEADER_LIMIT: Duration = Duration::from_secs(30);
const BODY_IDLE_LIMIT: Duration = Duration::from_secs(15);

#[derive(Debug)]
pub struct Deadline;
impl std::fmt::Display for Deadline {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WebDAV request stalled or exceeded its deadline")
    }
}
impl std::error::Error for Deadline {}

fn check(cancel: &AtomicBool, stop: Option<&AtomicBool>) -> Result<()> {
    crate::safety::check_cancel(cancel)?;
    if stop.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
        bail!("WebDAV stream stopped");
    }
    Ok(())
}

async fn wait<F: Future>(
    future: F,
    limit: Duration,
    cancel: &AtomicBool,
    stop: Option<&AtomicBool>,
) -> Result<F::Output> {
    let start = Instant::now();
    // Keep the SAME future across timer ticks: recreating a request or body
    // read would lose progress and could send duplicate requests.
    let mut future = std::pin::pin!(future);
    loop {
        check(cancel, stop)?;
        let remaining = limit.checked_sub(start.elapsed()).ok_or(Deadline)?;
        if let Ok(value) = tokio::time::timeout(POLL.min(remaining), future.as_mut()).await {
            check(cancel, stop)?;
            return Ok(value);
        }
    }
}

struct Driver(Option<Runtime>);
impl Driver {
    fn new() -> Result<Self> {
        Ok(Self(Some(
            Builder::new_current_thread().enable_all().build()?,
        )))
    }
    fn runtime(&self) -> &Runtime {
        self.0.as_ref().expect("live HTTP runtime")
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        // A platform DNS resolver may still have a blocking OS call in flight.
        // Do not make cancellation wait for that OS call; HTTP futures are
        // dropped first. No detached worker owns an output file or credentials.
        if let Some(runtime) = self.0.take() {
            runtime.shutdown_background();
        }
    }
}

pub struct Session {
    pub client: Client,
    driver: Driver,
}
impl Session {
    pub fn new(total_timeout: Duration) -> Result<Self> {
        let driver = Driver::new()?;
        let client = driver.runtime().block_on(async {
            Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(10))
                .timeout(total_timeout)
                .build()
        })?;
        Ok(Self { client, driver })
    }
    pub fn send(
        self,
        request: RequestBuilder,
        cancel: &AtomicBool,
        stop: Option<&AtomicBool>,
    ) -> Result<Body> {
        let response = self
            .driver
            .runtime()
            .block_on(wait(
                async { request.send().await },
                HEADER_LIMIT,
                cancel,
                stop,
            ))?
            .map_err(reqwest::Error::without_url)
            .context("WebDAV response headers failed")?;
        Ok(Body {
            response,
            _client: self.client,
            driver: self.driver,
        })
    }
}

pub struct Body {
    // Fields are dropped in declaration order: response and client before runtime.
    pub response: Response,
    _client: Client,
    driver: Driver,
}
impl Body {
    pub fn chunk(
        &mut self,
        cancel: &AtomicBool,
        stop: Option<&AtomicBool>,
    ) -> Result<Option<Vec<u8>>> {
        let response = &mut self.response;
        let chunk = self
            .driver
            .runtime()
            .block_on(wait(response.chunk(), BODY_IDLE_LIMIT, cancel, stop))?
            .map_err(reqwest::Error::without_url)
            .context("WebDAV response body failed")?;
        Ok(chunk.map(|bytes| bytes.to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_future_has_deadline_and_pre_cancel_wins() {
        let driver = Driver::new().unwrap();
        let cancel = AtomicBool::new(false);
        let error = driver
            .runtime()
            .block_on(wait(
                std::future::pending::<()>(),
                Duration::from_millis(40),
                &cancel,
                None,
            ))
            .unwrap_err();
        assert!(error.is::<Deadline>());
        cancel.store(true, Ordering::Relaxed);
        let error = driver
            .runtime()
            .block_on(wait(
                std::future::ready(()),
                Duration::from_secs(1),
                &cancel,
                None,
            ))
            .unwrap_err();
        assert!(error.to_string().contains("Cancelled"));
        cancel.store(false, Ordering::Relaxed);
        let stop = AtomicBool::new(true);
        assert!(driver
            .runtime()
            .block_on(wait(
                std::future::ready(()),
                Duration::from_secs(1),
                &cancel,
                Some(&stop),
            ))
            .is_err());
    }
}
