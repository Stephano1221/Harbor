use crate::{Phase, Progress, rate::Limit};
use anyhow::{Result, ensure};
use parking_lot::Mutex;
use std::io::{self, Read};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Inner {
    cancel: AtomicBool,
    pause: AtomicBool,
    progress: Mutex<Progress>,
    deadline: Mutex<Option<Instant>>,
}

/// Cheap cloneable cancellation, pause and live progress channel. A checkpoint
/// can be called from a scanner, hash loop or transfer without involving a GUI.
#[derive(Clone, Default)]
pub struct Control(Arc<Inner>, Arc<Limit>);

impl Control {
    pub fn cancel(&self) {
        self.0.cancel.store(true, Ordering::Release);
    }
    pub fn cancelled(&self) -> bool {
        self.0.cancel.load(Ordering::Acquire)
    }
    pub fn pause(&self, paused: bool) {
        self.0.pause.store(paused, Ordering::Release);
    }
    pub fn paused(&self) -> bool {
        self.0.pause.load(Ordering::Acquire)
    }
    pub fn progress(&self) -> Progress {
        let mut p = self.0.progress.lock().clone();
        p.paused = self.paused();
        p
    }

    pub(crate) fn configure(mut self, minutes: u32, read_kib_s: u64) -> Self {
        *self.0.deadline.lock() = if minutes == 0 {
            None
        } else {
            Instant::now().checked_add(Duration::from_secs(minutes as u64 * 60))
        };
        self.1 = Arc::new(Limit::new(read_kib_s));
        self
    }

    pub(crate) fn read(&self, file: &mut impl Read, buf: &mut [u8]) -> Result<usize> {
        self.checkpoint()?;
        let size = self.1.buffer_size(buf.len());
        let n = loop {
            match file.read(&mut buf[..size]) {
                Err(e) if e.kind() == io::ErrorKind::Interrupted => self.checkpoint()?,
                r => break r?,
            }
        };
        self.1.charge(n, self)?;
        Ok(n)
    }

    pub(crate) fn read_exact(&self, file: &mut impl Read, mut buf: &mut [u8]) -> Result<()> {
        while !buf.is_empty() {
            let n = self.read(file, buf)?;
            ensure!(n > 0, "File ended before the scanned size");
            buf = &mut buf[n..];
        }
        Ok(())
    }
    pub(crate) fn checkpoint(&self) -> Result<()> {
        loop {
            ensure!(!self.cancelled(), "Cancelled");
            ensure!(
                self.0.deadline.lock().is_none_or(|d| Instant::now() < d),
                "Backup exceeded its time limit"
            );
            if !self.paused() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(80));
        }
    }
    pub(crate) fn wait(&self, duration: Duration) -> Result<()> {
        let start = Instant::now();
        while start.elapsed() < duration {
            self.checkpoint()?;
            thread::sleep(
                duration
                    .saturating_sub(start.elapsed())
                    .min(Duration::from_millis(80)),
            );
        }
        self.checkpoint()
    }
    pub(crate) fn phase(&self, phase: Phase, total: u64, bytes: u64) {
        *self.0.progress.lock() = Progress {
            phase,
            total,
            total_bytes: bytes,
            ..Default::default()
        };
    }
    pub(crate) fn path(&self, p: &str) {
        self.0.progress.lock().path = p.to_owned();
    }
    pub(crate) fn advance(&self, n: u64, bytes: u64) {
        let mut p = self.0.progress.lock();
        p.processed += n;
        p.bytes += bytes;
    }
    /// An unsuccessful attempt contributes no published bytes. Other
    /// workers may have made progress while this one was copying.
    pub(crate) fn rollback_staged(&self, bytes: u64) {
        let mut progress = self.0.progress.lock();
        progress.bytes = progress.bytes.saturating_sub(bytes);
    }
}
