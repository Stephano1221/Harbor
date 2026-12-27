use crate::{Control, Job, Level, Mode, Phase, Roots, ledger::Journal};
use anyhow::Result;
use std::{io, path::Path, time::Duration};
use uuid::Uuid;

pub(crate) struct Run<'a> {
    pub job: &'a Job,
    pub roots: &'a Roots,
    /// Live source, or its VSS path for this run.
    pub source: &'a Path,
    pub mode: Mode,
    pub id: Uuid,
    pub ctl: &'a Control,
    pub log: &'a Journal,
}

impl Run<'_> {
    pub fn retry<T>(&self, phase: Phase, path: &str, work: impl FnMut() -> Result<T>) -> Result<T> {
        retry(self.job, self.ctl, self.log, phase, path, work)
    }
}

/// A scan or audit can encounter a sharing violation before any transfer
/// starts. Only retry transient reads. A failed copy is retried from its
/// staging boundary, including revalidation of source and destination.
pub(crate) fn retry<T>(
    job: &Job,
    ctl: &Control,
    log: &Journal,
    phase: Phase,
    path: &str,
    mut work: impl FnMut() -> Result<T>,
) -> Result<T> {
    let t = &job.options.transfer;
    let mut delay = t.retry_delay_ms;
    let mut retries = 0;
    loop {
        ctl.checkpoint()?;
        let err = match work() {
            Ok(value) => return Ok(value),
            Err(e) => e,
        };
        if retries >= t.retries || ctl.cancelled() || (phase != Phase::Copy && !transient(&err)) {
            return Err(err);
        }
        retries += 1;
        ctl.path(path);
        if job.options.logging.log_retries {
            log.add(
                phase,
                Level::Warning,
                path,
                format!("Retry {retries} in {delay} ms: {err:#}"),
            )?;
            // Expose blocked paths in the live log during the wait.
            log.flush()?;
        }
        ctl.wait(Duration::from_millis(delay))?;
        delay = delay.saturating_mul(2).min(t.max_retry_delay_ms);
    }
}

fn transient(err: &anyhow::Error) -> bool {
    use io::ErrorKind::*;
    let Some(io) = err.downcast_ref::<io::Error>() else {
        return false;
    };
    #[cfg(windows)]
    if matches!(io.raw_os_error(), Some(32 | 33)) {
        // ERROR_SHARING_VIOLATION or ERROR_LOCK_VIOLATION.
        return true;
    }
    matches!(
        io.kind(),
        Interrupted
            | WouldBlock
            | TimedOut
            | ConnectionReset
            | ConnectionAborted
            | NotConnected
            | NetworkDown
            | NetworkUnreachable
            | ResourceBusy
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;
    #[test]
    fn only_transient_io_errors_are_retried_for_reads() {
        let error = |kind| {
            Err::<(), _>(io::Error::from(kind))
                .context("read file")
                .unwrap_err()
        };
        assert!(transient(&error(io::ErrorKind::TimedOut)));
        assert!(!transient(&error(io::ErrorKind::PermissionDenied)));
        assert!(!transient(&error(io::ErrorKind::NotFound)));
        assert!(!transient(&anyhow::anyhow!("File changed after planning")));
    }
}
