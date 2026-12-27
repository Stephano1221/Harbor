use crate::Control;
use anyhow::Result;
use parking_lot::Mutex;
use std::time::{Duration, Instant};

/// One reservation clock shared across all transfer workers. Waiting outside
/// the lock permits cancellation and avoids serializing reads or writes.
pub(crate) struct Limit {
    rate: u64,
    next: Mutex<Instant>,
}

impl Limit {
    pub fn new(kib: u64) -> Self {
        Self {
            rate: kib * 1024,
            next: Mutex::new(Instant::now()),
        }
    }
    pub fn charge(&self, bytes: usize, ctl: &Control) -> Result<()> {
        if self.rate == 0 {
            return ctl.checkpoint();
        }
        let end = {
            let mut next = self.next.lock();
            *next = (*next).max(Instant::now())
                + Duration::from_secs_f64(bytes as f64 / self.rate as f64);
            *next
        };
        ctl.wait(end.saturating_duration_since(Instant::now()))
    }
    /// Short reservations keep low rates responsive on tiny links.
    pub fn buffer_size(&self, normal: usize) -> usize {
        if self.rate == 0 {
            normal
        } else {
            normal.min((self.rate / 4).max(1024) as usize)
        }
    }
}

impl Default for Limit {
    fn default() -> Self {
        Self::new(0)
    }
}
