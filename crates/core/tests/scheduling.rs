mod common;
use common::Sandbox;
use harbor_core::{config::*, *};
use std::{
    fs, thread,
    time::{Duration, Instant},
};

fn wait(s: &Scheduler, mut f: impl FnMut() -> bool) {
    let since = Instant::now();
    while !f() {
        assert!(
            since.elapsed() < Duration::from_secs(20),
            "Timed out: {:?}",
            s.status()
        );
        thread::sleep(Duration::from_millis(100));
    }
}
fn setup(trigger: Trigger) -> Sandbox {
    let mut f = Sandbox::new();
    f.job.options.schedule = Schedule {
        trigger,
        boot_delay_secs: 0,
        start_delay_secs: 0,
        resume_delay_secs: 0,
        settle_secs: 0,
        debounce_secs: 1,
        rescan_secs: 3600,
        ..Default::default()
    };
    f.home.save_job(f.job.clone()).unwrap();
    f.home
        .update(|config| {
            config.preferences.probe_secs = 1;
            Ok(())
        })
        .unwrap();
    f
}

#[test]
fn changes_are_coalesced_and_another_scheduler_stands_by() {
    let f = setup(Trigger::Realtime);
    f.put("file", "first");
    let s = Scheduler::start(f.home.clone()).unwrap();
    wait(&s, || {
        f.destination.join("file").exists() && s.status().jobs.iter().any(|v| v.watching)
    });
    let other = Scheduler::start(f.home.clone()).unwrap();
    wait(&other, || !other.status().message.is_empty());
    assert!(!other.status().leader);
    for data in ["v2", "v3", "v4", "final"] {
        f.put("file", data);
    }
    wait(&s, || {
        fs::read(f.destination.join("file")).is_ok_and(|d| d == b"final")
    });
    wait(&s, || {
        s.status()
            .jobs
            .iter()
            .any(|v| v.message == "Watching for changes")
    });
    assert_eq!(f.home.history(None, 100, 0).unwrap().len(), 2);
    s.shutdown();
    wait(&other, || other.status().leader);
    other.shutdown();
}

#[test]
fn replacing_a_watched_root_reattaches_to_the_new_directory() {
    let f = setup(Trigger::Realtime);
    f.put("initial", "original folder");
    let scheduler = Scheduler::start(f.home.clone()).unwrap();
    let settled = || {
        f.home.active().unwrap().is_empty()
            && scheduler
                .status()
                .jobs
                .iter()
                .any(|j| j.message == "Watching for changes")
    };
    wait(&scheduler, || {
        f.destination.join("initial").exists() && settled()
    });
    let replacement = f.root.path().join("replacement");
    fs::create_dir(&replacement).unwrap();
    fs::write(replacement.join("new"), "new folder").unwrap();
    fs::rename(&f.source, f.root.path().join("previous")).unwrap();
    fs::rename(&replacement, &f.source).unwrap();
    wait(&scheduler, || {
        f.destination.join("new").exists() && settled()
    });
    assert_eq!(f.get("new"), b"new folder");

    // With a one-hour reconciliation period, a third file only arrives
    // promptly if the OS watch is now attached to the replacement.
    f.put("sub/late", "later change");
    wait(&scheduler, || {
        f.destination.join("sub/late").exists() && settled()
    });
    assert_eq!(f.get("sub/late"), b"later change");
    assert_eq!(f.get("initial"), b"original folder");
    scheduler.shutdown();
}

#[test]
fn reconnect_runs_after_offline_transition() {
    let f = setup(Trigger::Connect);
    fs::remove_dir(&f.source).unwrap();
    let s = Scheduler::start(f.home.clone()).unwrap();
    wait(&s, || {
        s.status().jobs.iter().any(|v| v.connected == Some(false))
    });
    f.put("later", "arrived");
    wait(&s, || f.destination.join("later").exists());
    wait(&s, || f.home.active().unwrap().is_empty());
    assert_eq!(f.get("later"), b"arrived");
    let reports = f.home.history(None, 10, 0).unwrap();
    assert_eq!(reports.len(), 1);
    assert!(reports[0].automatic && reports[0].successful());
    s.shutdown();
}

#[test]
fn interval_respects_global_pause_and_disabled_jobs() {
    let f = setup(Trigger::Interval);
    f.home
        .update(|c| {
            c.preferences.paused = true;
            Ok(())
        })
        .unwrap();
    f.put("file", "data");
    let s = Scheduler::start(f.home.clone()).unwrap();
    wait(&s, || {
        s.status()
            .jobs
            .iter()
            .any(|v| v.connected == Some(true) && v.pending)
    });
    assert!(!f.destination.exists());
    f.home
        .update(|c| {
            c.preferences.paused = false;
            Ok(())
        })
        .unwrap();
    wait(&s, || {
        f.destination.join("file").exists() && f.home.active().unwrap().is_empty()
    });
    f.home
        .update(|c| {
            c.jobs[0].enabled = false;
            Ok(())
        })
        .unwrap();
    wait(&s, || s.status().jobs.is_empty());
    assert_eq!(f.home.history(None, 10, 0).unwrap().len(), 1);
    s.shutdown();
}

#[test]
fn shared_queue_serializes_even_when_slots_are_free() {
    let mut f = setup(Trigger::Interval);
    f.put("payload", vec![5; 512 * 1024]);
    f.job.options.transfer.limit_kib_s = 256;
    f.job.options.schedule.priority = 10;
    let mut second = f.job.clone();
    second.id = Uuid::new_v4();
    second.name = "Secondary".into();
    second.destination = f.root.path().join("other").to_string_lossy().into_owned();
    second.options.schedule.priority = 1;
    f.home
        .update(|c| {
            c.jobs = vec![f.job.clone(), second];
            Ok(())
        })
        .unwrap();
    let s = Scheduler::start(f.home.clone()).unwrap();
    wait(&s, || {
        assert!(f.home.active().unwrap().len() <= 1);
        f.home
            .history(None, 10, 0)
            .unwrap()
            .iter()
            .filter(|r| r.successful())
            .count()
            == 2
    });
    let runs = f.home.history(None, 2, 0).unwrap();
    assert!(runs[1].ended.unwrap() <= runs[0].started);
    s.shutdown();
}

#[test]
fn realtime_restart_catches_changes_made_while_closed() {
    let f = setup(Trigger::Realtime);
    f.put("file", "first");
    let first = Scheduler::start(f.home.clone()).unwrap();
    wait(&first, || {
        f.destination.join("file").exists()
            && first
                .status()
                .jobs
                .iter()
                .any(|j| j.message == "Watching for changes")
    });
    first.shutdown();
    f.put("file", "changed offline");
    let second = Scheduler::start(f.home.clone()).unwrap();
    wait(&second, || {
        fs::read(f.destination.join("file")).is_ok_and(|b| b == b"changed offline")
            && f.home.active().unwrap().is_empty()
    });
    second.shutdown();
    assert_eq!(f.home.history(None, 10, 0).unwrap().len(), 2);
}

#[test]
fn automatic_canary_failure_has_a_report_and_does_not_mutate() {
    let mut f = setup(Trigger::Interval);
    f.job.options.source_device.marker = "marker".to_owned();
    f.job.options.source_device.marker_hash = blake3::hash(b"original").to_hex().to_string();
    f.home.save_job(f.job.clone()).unwrap();
    f.put("marker", "changed");
    f.put("file", "new");
    let s = Scheduler::start(f.home.clone()).unwrap();
    wait(&s, || {
        f.home
            .history(None, 1, 0)
            .unwrap()
            .first()
            .is_some_and(|r| r.outcome == Outcome::Failed)
    });
    s.shutdown();
    let failed = &f.home.history(None, 1, 0).unwrap()[0];
    assert!(failed.automatic && failed.message.contains("Canary changed"));
    assert!(!f.destination.exists());
}

#[test]
fn unrelated_queues_can_run_concurrently() {
    let mut f = setup(Trigger::Interval);
    f.put("payload", vec![5; 256 * 1024]);
    f.job.options.transfer.limit_kib_s = 128;
    let mut second = f.job.clone();
    second.id = Uuid::new_v4();
    second.name = "Other queue".into();
    second.destination = f.root.path().join("other").to_string_lossy().into_owned();
    second.options.schedule.queue = "other".into();
    f.home
        .update(|c| {
            c.jobs = vec![f.job.clone(), second];
            Ok(())
        })
        .unwrap();
    let s = Scheduler::start(f.home.clone()).unwrap();
    wait(&s, || f.home.active().unwrap().len() == 2);
    wait(&s, || {
        f.home
            .history(None, 2, 0)
            .unwrap()
            .iter()
            .filter(|r| r.successful())
            .count()
            == 2
    });
    let logs = f.home.history(None, 2, 0).unwrap();
    assert!(logs[0].started < logs[1].ended.unwrap());
    s.shutdown();
}
