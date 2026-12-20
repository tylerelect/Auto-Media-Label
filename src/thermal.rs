use crate::process::MediaSandbox;
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::sync::atomic::AtomicBool;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Policy {
    pub allow_cpu_fallback: bool,
    pub serious_seconds: u64,
    pub recovery_seconds: u64,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            allow_cpu_fallback: true,
            serious_seconds: 10,
            recovery_seconds: 10,
        }
    }
}
impl Policy {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (10..=300).contains(&self.serious_seconds)
                && (10..=300).contains(&self.recovery_seconds),
            "Thermal cooldown/recovery must be 10–300 seconds"
        );
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Nominal,
    Fair,
    Serious,
    Critical,
    Unknown,
}

impl State {
    fn parse(value: &str) -> Result<Self> {
        match value.trim() {
            "nominal" => Ok(Self::Nominal),
            "fair" => Ok(Self::Fair),
            "serious" => Ok(Self::Serious),
            "critical" => Ok(Self::Critical),
            "unknown" => Ok(Self::Unknown),
            _ => anyhow::bail!("Invalid macOS thermal state"),
        }
    }
}

pub fn state(helper: &str, cancel: &AtomicBool) -> Result<State> {
    let output = MediaSandbox::default().run(
        helper,
        &["thermal".into()],
        cancel,
        std::time::Duration::from_secs(2),
    )?;
    ensure!(
        output.stderr.is_empty(),
        "Thermal monitor returned an error"
    );
    State::parse(&output.stdout)
}

/// A dispatch decision, not a claim about utilization or GPU temperature.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Decision {
    Preferred,
    CpuFallback,
    Hold,
}

#[derive(Default)]
struct Controller {
    paused: bool,
    serious_since: Option<std::time::Duration>,
    safe_since: Option<std::time::Duration>,
    last_sample: Option<std::time::Duration>,
    last_signal: Option<State>,
}

impl Controller {
    fn update(
        &mut self,
        state: State,
        now: std::time::Duration,
        allow_cpu: bool,
        policy: &Policy,
    ) -> Decision {
        use std::time::Duration;
        // The helper has a two-second deadline; a longer gap cannot prove continuous pressure or recovery.
        if self
            .last_sample
            .is_some_and(|previous| now.saturating_sub(previous) > Duration::from_secs(5))
        {
            self.serious_since = None;
            self.safe_since = None;
        }
        self.last_sample = Some(now);
        self.last_signal = Some(state);
        let recovery = Duration::from_secs(policy.recovery_seconds);
        let serious = Duration::from_secs(policy.serious_seconds);
        match state {
            State::Nominal | State::Fair => {
                self.serious_since = None;
                if !self.paused {
                    return Decision::Preferred;
                }
                let since = *self.safe_since.get_or_insert(now);
                if now.saturating_sub(since) >= recovery {
                    self.paused = false;
                    self.safe_since = None;
                    Decision::Preferred
                } else {
                    Decision::Hold
                }
            }
            State::Serious => {
                self.paused = true;
                self.safe_since = None;
                let since = *self.serious_since.get_or_insert(now);
                if allow_cpu && policy.allow_cpu_fallback && now.saturating_sub(since) >= serious {
                    self.serious_since = Some(now);
                    Decision::CpuFallback
                } else {
                    Decision::Hold
                }
            }
            State::Critical | State::Unknown => {
                self.paused = true;
                self.serious_since = None;
                self.safe_since = None;
                Decision::Hold
            }
        }
    }
}

fn controller() -> &'static (std::time::Instant, std::sync::Mutex<Controller>) {
    use std::{
        sync::{Mutex, OnceLock},
        time::Instant,
    };
    static SHARED: OnceLock<(Instant, Mutex<Controller>)> = OnceLock::new();
    SHARED.get_or_init(|| (Instant::now(), Mutex::new(Controller::default())))
}

/// Most recent sample from the shared processing controller; the UI never polls hardware itself.
pub fn latest_sample() -> Option<(State, std::time::Duration)> {
    let (start, controller) = controller();
    let state = controller.try_lock().ok()?;
    Some((
        state.last_signal?,
        start.elapsed().saturating_sub(state.last_sample?),
    ))
}

#[derive(Debug)]
pub struct Interrupted(State);

impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Active work stopped for thermal protection ({:?})",
            self.0
        )
    }
}

impl std::error::Error for Interrupted {}

fn active_decision(signal: State, cpu_fallback: bool) -> Result<()> {
    match signal {
        State::Nominal | State::Fair => Ok(()),
        State::Serious if cpu_fallback => Ok(()),
        _ => Err(Interrupted(signal).into()),
    }
}

/// Process guards abort a partial unit so the child and its pipes close before cooling.
pub fn check_active(
    helper: &str,
    policy: &Policy,
    cancel: &AtomicBool,
    cpu_fallback: bool,
) -> Result<()> {
    let signal = state(helper, cancel).unwrap_or(State::Unknown);
    crate::safety::check_cancel(cancel)?;
    let (start, state) = controller();
    state
        .lock()
        .map_err(|_| anyhow::anyhow!("Thermal controller lock failed"))?
        .update(signal, start.elapsed(), false, policy);
    active_decision(signal, cpu_fallback)
}

/// Hold new work on unavailable telemetry and never fall back at Critical.
/// Each invocation is a safe dispatch boundary; no preemption is implied.
pub fn dispatch(
    helper: &str,
    policy: &Policy,
    cancel: &AtomicBool,
    allow_cpu: bool,
    mut paused: impl FnMut(),
) -> Result<Decision> {
    use std::time::Duration;
    policy.validate()?;
    let (start, controller) = controller();
    let mut notified = false;
    loop {
        crate::safety::check_cancel(cancel)?;
        let signal = state(helper, cancel).unwrap_or(State::Unknown);
        crate::safety::check_cancel(cancel)?;
        let decision = controller
            .lock()
            .map_err(|_| anyhow::anyhow!("Thermal controller lock failed"))?
            .update(signal, start.elapsed(), allow_cpu, policy);
        if decision != Decision::Hold {
            return Ok(decision);
        }
        if !notified {
            paused();
            notified = true;
        }
        // Keep cancellation responsive during the cooling interval.
        for _ in 0..10 {
            crate::safety::check_cancel(cancel)?;
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Controller, Decision, Policy, State};
    use std::time::Duration;

    #[test]
    fn cooling_critical_unknown_and_recovery() {
        let mut c = Controller::default();
        let t = Duration::from_secs;
        let policy = Policy::default();
        assert_eq!(
            c.update(State::Nominal, t(0), true, &policy),
            Decision::Preferred
        );
        assert_eq!(
            c.update(State::Serious, t(1), true, &policy),
            Decision::Hold
        );
        for now in [4, 7] {
            assert_eq!(
                c.update(State::Serious, t(now), true, &policy),
                Decision::Hold
            );
        }
        assert_eq!(
            c.update(State::Serious, t(10), true, &policy),
            Decision::Hold
        );
        assert_eq!(
            c.update(State::Serious, t(11), true, &policy),
            Decision::CpuFallback
        );
        assert_eq!(
            c.update(State::Critical, t(12), true, &policy),
            Decision::Hold
        );
        assert_eq!(
            c.update(State::Unknown, t(30), true, &policy),
            Decision::Hold
        );
        assert_eq!(c.update(State::Fair, t(31), true, &policy), Decision::Hold);
        assert_eq!(
            c.update(State::Serious, t(35), true, &policy),
            Decision::Hold
        );
        assert_eq!(
            c.update(State::Serious, t(50), false, &policy),
            Decision::Hold
        );
        assert_eq!(c.update(State::Fair, t(51), true, &policy), Decision::Hold);
        for now in [54, 57, 60] {
            assert_eq!(c.update(State::Fair, t(now), true, &policy), Decision::Hold);
        }
        assert_eq!(
            c.update(State::Nominal, t(61), true, &policy),
            Decision::Preferred
        );
    }

    #[test]
    fn configured_delay_and_disabled_fallback() {
        let mut c = Controller::default();
        let t = Duration::from_secs;
        let mut p = Policy {
            allow_cpu_fallback: false,
            serious_seconds: 30,
            recovery_seconds: 20,
        };
        assert_eq!(c.update(State::Serious, t(0), true, &p), Decision::Hold);
        for now in (5..=60).step_by(5) {
            assert_eq!(c.update(State::Serious, t(now), true, &p), Decision::Hold);
        }
        p.allow_cpu_fallback = true;
        assert_eq!(
            c.update(State::Serious, t(61), true, &p),
            Decision::CpuFallback
        );
        assert_eq!(c.update(State::Fair, t(62), true, &p), Decision::Hold);
        for now in [67, 72, 77, 81] {
            assert_eq!(c.update(State::Nominal, t(now), true, &p), Decision::Hold);
        }
        assert_eq!(
            c.update(State::Nominal, t(82), true, &p),
            Decision::Preferred
        );
        p.serious_seconds = 0;
        assert!(p.validate().is_err());
    }
    #[test]
    fn missing_samples_cannot_establish_sustained_pressure_or_recovery() {
        let mut c = Controller::default();
        let p = Policy::default();
        let t = Duration::from_secs;
        assert_eq!(c.update(State::Serious, t(0), true, &p), Decision::Hold);
        assert_eq!(c.update(State::Serious, t(30), true, &p), Decision::Hold);
        assert_eq!(c.update(State::Nominal, t(31), true, &p), Decision::Hold);
        assert_eq!(c.update(State::Nominal, t(61), true, &p), Decision::Hold);
        for now in [64, 67, 70] {
            assert_eq!(c.update(State::Nominal, t(now), true, &p), Decision::Hold);
        }
        assert_eq!(
            c.update(State::Nominal, t(71), true, &p),
            Decision::Preferred
        );
    }
    #[test]
    fn active_units_stop_on_unsafe_pressure() {
        use super::{active_decision, Interrupted};
        for signal in [State::Critical, State::Unknown] {
            assert!(active_decision(signal, true)
                .unwrap_err()
                .is::<Interrupted>());
        }
        assert!(active_decision(State::Serious, false).is_err());
        assert!(active_decision(State::Serious, true).is_ok());
        assert!(active_decision(State::Fair, false).is_ok());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn simulated_critical_pressure_stops_a_running_child() {
        let timeout = Duration::from_secs(10);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let started = std::time::Instant::now();
        let error = crate::process::MediaSandbox::default()
            .run_guarded(
                "/bin/sleep",
                &["8".into()],
                &cancel,
                timeout,
                |_| {},
                || super::active_decision(State::Critical, false),
            )
            .unwrap_err();
        assert!(error.is::<super::Interrupted>());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn parses_system_pressure_and_rejects_bad_output() {
        assert_eq!(State::parse("nominal\n").unwrap(), State::Nominal);
        assert_eq!(State::parse("serious\n").unwrap(), State::Serious);
        assert_eq!(State::parse("critical\n").unwrap(), State::Critical);
        assert_eq!(State::parse("unknown\n").unwrap(), State::Unknown);
        assert!(State::parse("GPU 90C").is_err());
    }
}
