#![cfg(windows)]
mod common;

use common::Sandbox;
use harbor_core::{Control, Level, Mode, Outcome, Phase};
use std::{
    fs::{File, OpenOptions},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    thread,
    time::{Duration, Instant},
};

fn lock(path: &Path) -> File {
    OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(path)
        .unwrap()
}

// Synchronize on the actual retry warning instead of guessing when a busy
// test machine will reach the locked file.
fn wait_for_retry(s: &Sandbox, phase: Phase) {
    let start = Instant::now();
    loop {
        if let Some(active) = s.home.active().unwrap().first()
            && s.home
                .events(active.run, Some(Level::Warning), 10, 0)
                .unwrap()
                .iter()
                .any(|e| e.phase == phase && e.path == "locked" && e.message.contains("Retry 1"))
        {
            return;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "No retry for {phase:?}"
        );
        thread::sleep(Duration::from_millis(15));
    }
}

#[test]
fn transient_scan_and_audit_sharing_violations_recover() {
    let mut s = Sandbox::new();
    s.job.options.transfer.retries = 5;
    s.job.options.transfer.retry_delay_ms = 100;
    s.put("locked", "good bytes");
    thread::scope(|scope| {
        let input = lock(&s.source.join("locked"));
        let handle = scope.spawn(|| s.run(Mode::Backup));
        wait_for_retry(&s, Phase::Scan);
        drop(input);
        let report = handle.join().unwrap();
        assert_eq!(report.outcome, Outcome::Warning);
        assert_eq!(report.stats.verified, 1);
        assert_eq!(s.get("locked"), b"good bytes");

        let output = lock(&s.destination.join("locked"));
        let handle = scope.spawn(|| s.run(Mode::Audit));
        wait_for_retry(&s, Phase::Verify);
        drop(output);
        let report = handle.join().unwrap();
        assert_eq!(report.outcome, Outcome::Warning);
        assert_eq!(report.stats.verified, 1);
        assert_eq!(report.stats.differences, 0);
    });
}

#[test]
fn persistent_lock_exhausts_retries_without_publishing_other_files() {
    let mut s = Sandbox::new();
    s.job.options.transfer.retries = 2;
    s.job.options.transfer.retry_delay_ms = 5;
    s.put("locked", "source");
    s.put("free", "also changed");
    s.seed("free", "previous");
    let _input = lock(&s.source.join("locked"));
    let report = s.run(Mode::Backup);
    assert_eq!(report.outcome, Outcome::Failed);
    let warnings = s
        .home
        .events(report.id, Some(Level::Warning), 10, 0)
        .unwrap();
    assert_eq!(warnings.len(), 2);
    assert!(warnings[0].message.contains("Retry 1 in 5 ms"));
    assert!(warnings[1].message.contains("Retry 2 in 10 ms"));
    assert_eq!(s.get("free"), b"previous");
    assert!(!s.destination.join("locked").exists());
}

#[test]
fn cancel_interrupts_lock_wait() {
    let mut s = Sandbox::new();
    s.job.options.transfer.retries = 1;
    s.job.options.transfer.retry_delay_ms = 10_000;
    s.put("locked", "sample");
    let _input = lock(&s.source.join("locked"));
    let ctl = Control::default();
    thread::scope(|scope| {
        let worker = scope.spawn(|| s.home.run(&s.job, Mode::Backup, ctl.clone()).unwrap());
        wait_for_retry(&s, Phase::Scan);
        let t = Instant::now();
        ctl.cancel();
        assert_eq!(worker.join().unwrap().outcome, Outcome::Cancelled);
        assert!(t.elapsed() < Duration::from_secs(5));
    });
    assert!(!s.destination.exists());
}
