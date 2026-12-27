use crate::error::{Error, ErrorCode, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Default, Debug)]
pub struct AbortSignal(Arc<AtomicBool>);

impl AbortSignal {
    pub fn new() -> AbortSignal {
        AbortSignal::default()
    }

    pub fn abort(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn aborted(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Clone, Default, Debug)]
pub struct WaitOptions {
    pub timeout_ms: Option<u64>,
    pub signal: Option<AbortSignal>,
}

impl WaitOptions {
    pub fn timeout(ms: u64) -> WaitOptions {
        WaitOptions { timeout_ms: Some(ms), signal: None }
    }
}

pub(crate) fn resolve_timeout(timeout: Option<u64>, fallback: u64) -> Result<u64> {
    let value = timeout.unwrap_or(fallback);
    if value > 2_147_483_647 {
        return Err(Error::invalid("timeoutMs must be an integer between 0 and 2147483647."));
    }
    Ok(value)
}

pub(crate) struct Deadline {
    end: Option<Instant>,
    signal: Option<AbortSignal>,
}

impl Deadline {
    pub fn new(options: &WaitOptions, default: u64) -> Result<Deadline> {
        let timeout = resolve_timeout(options.timeout_ms, default)?;
        Ok(Deadline { end: (timeout > 0).then(|| Instant::now() + Duration::from_millis(timeout)), signal: options.signal.clone() })
    }

    pub fn started(options: &WaitOptions, default: u64) -> Result<Deadline> {
        let deadline = Deadline::new(options, default)?;
        deadline.check()?;
        Ok(deadline)
    }

    pub fn check(&self) -> Result<()> {
        if self.signal.as_ref().is_some_and(AbortSignal::aborted) {
            return Err(Error::relapse(ErrorCode::Aborted, "Operation aborted."));
        }
        if self.end.is_some_and(|end| Instant::now() >= end) {
            return Err(Error::relapse(ErrorCode::Timeout, "Operation timed out."));
        }
        Ok(())
    }

    pub fn remaining(&self) -> Option<Duration> {
        self.end.map(|end| end.saturating_duration_since(Instant::now()).max(Duration::from_millis(1)))
    }

    pub fn recv<T>(&self, receiver: &Receiver<T>) -> Result<T> {
        loop {
            self.check()?;
            let slice = self.remaining().map_or(Duration::from_millis(50), |left| left.min(Duration::from_millis(50)));
            match receiver.recv_timeout(slice) {
                Ok(value) => return Ok(value),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Err(Error::relapse(ErrorCode::Disconnected, "Channel is closed.")),
            }
        }
    }
}
