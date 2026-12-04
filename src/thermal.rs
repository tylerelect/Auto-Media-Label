use crate::process::MediaSandbox;
use anyhow::{ensure, Result};
use std::sync::atomic::AtomicBool;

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
    let output = MediaSandbox::default().short(helper, &["thermal"], cancel)?;
    ensure!(
        output.stderr.is_empty(),
        "Thermal monitor returned an error"
    );
    State::parse(&output.stdout)
}

#[cfg(test)]
mod tests {
    use super::State;

    #[test]
    fn parses_system_pressure_and_rejects_bad_output() {
        assert_eq!(State::parse("nominal\n").unwrap(), State::Nominal);
        assert_eq!(State::parse("serious\n").unwrap(), State::Serious);
        assert_eq!(State::parse("critical\n").unwrap(), State::Critical);
        assert_eq!(State::parse("unknown\n").unwrap(), State::Unknown);
        assert!(State::parse("GPU 90C").is_err());
    }
}
