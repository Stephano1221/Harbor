mod common;
use common::Sandbox;
use harbor_core::{config::*, *};
use std::{
    fs::{self, File, FileTimes},
    time::{Duration, SystemTime},
};

#[test]
fn removing_job_clears_only_its_index_after_commit() {
    let s = Sandbox::new();
    s.home.save_job(s.job.clone()).unwrap();
    s.put("file", "data");
    s.backup();
    let id = s.job.id;
    let dir = s.home.path().join("index");
    let other = dir.join(format!("{}.sqlite3", Job::default().id));
    fs::write(&other, "other").unwrap();
    let lock = File::open(s.home.path().join("locks").join(format!("{id}.lock"))).unwrap();
    lock.lock().unwrap();
    let remove = || {
        s.home.update(|cfg| {
            cfg.jobs.clear();
            Ok(())
        })
    };
    assert!(remove().is_err());
    assert_eq!(s.home.load().unwrap().jobs.len(), 1);
    assert!(s.home.plan_run(id).unwrap().is_some());
    drop(lock);
    for suffix in ["-wal", "-shm", "-journal"] {
        fs::write(dir.join(format!("{id}.sqlite3{suffix}")), "").unwrap();
    }
    remove().unwrap();
    assert!(s.home.load().unwrap().jobs.is_empty());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
    assert_eq!(fs::read(other).unwrap(), b"other");
    assert_eq!(s.get("file"), b"data");
    s.home.save_job(s.job.clone()).unwrap();
    assert_eq!(s.home.plan_run(id).unwrap(), None);
    remove().unwrap();
}

#[test]
fn progress_counts_noop_planning_independent_verification_and_cleanup() {
    let mut s = Sandbox::new();
    s.put("a/vanished", "12345");
    s.put("b/stay", "stay");
    s.job.options.plan.removal = Removal::Archive;
    s.job.options.plan.remove_empty_dirs = true;
    s.job.options.safety.max_delete_percent = 100;
    s.backup();
    let (_, last, total) = s.home.latest_plan_with_total(s.job.id, 3, 3).unwrap();
    assert_eq!(total, 4); // Two directories and two files.
    assert_eq!(last.len(), 1);
    let progress = |job: &Job, mode| {
        let ctl = Control::default();
        let result = s.home.run(job, mode, ctl.clone()).unwrap();
        assert!(result.successful(), "{result:?}");
        ctl.progress()
    };
    let plan = progress(&s.job, Mode::Preview);
    assert_eq!(
        (plan.phase, plan.processed, plan.total),
        (Phase::Plan, 2, 2)
    );
    let check = progress(&s.job, Mode::Verify);
    assert_eq!(
        (check.phase, check.processed, check.total),
        (Phase::Verify, 2, 2)
    );
    let mut verified = s.job.clone();
    verified.options.transfer.verify_after = true;
    let check = progress(&verified, Mode::Backup);
    assert_eq!(
        (check.phase, check.processed, check.total),
        (Phase::Verify, 2, 2)
    );
    fs::remove_file(s.source.join("a/vanished")).unwrap();
    fs::remove_dir(s.source.join("a")).unwrap();
    let cleanup = progress(&s.job, Mode::Backup);
    assert_eq!(
        (cleanup.phase, cleanup.processed, cleanup.total),
        (Phase::Cleanup, 2, 2)
    );
    assert_eq!((cleanup.bytes, cleanup.total_bytes), (5, 5));
}

#[test]
fn preview_is_read_only_then_copy_verify_and_reuse_index() {
    let f = Sandbox::new();
    f.put("folder/日本語 & tea.txt", "hello");
    f.put("empty", b"");
    fs::create_dir(f.source.join("empty-dir")).unwrap();
    let preview = f.ok(Mode::Preview);
    assert!(!f.destination.exists());
    assert_eq!((preview.stats.copies, preview.stats.folders), (2, 2));
    assert_eq!(f.plan().len(), 4);
    assert_eq!(f.home.plan_run(f.job.id).unwrap(), Some(preview.id));
    let r = f.backup();
    assert_eq!(r.stats.completed, 2);
    assert_eq!(r.stats.verified, 2);
    assert_eq!(f.get("folder/日本語 & tea.txt"), b"hello");
    assert_eq!(f.get("empty"), b"");
    assert!(f.destination.join("empty-dir").is_dir());
    let second = f.backup();
    assert_eq!(second.stats.unchanged, 2);
    assert_eq!(second.stats.completed, 0);
    assert!(f.plan().is_empty());
    let third = f.backup();
    if harbor_platform::identity(&f.source.join("empty")).is_some() {
        assert!(third.stats.cache_hits >= 4);
    }
    assert_eq!(f.ok(Mode::Verify).stats.verified, 2);
    f.seed("folder/日本語 & tea.txt", "HELLO");
    let verify = f.run(Mode::Verify);
    assert_eq!(verify.outcome, Outcome::Failed);
    assert_eq!(verify.stats.differences, 1);
    assert_eq!(verify.message, "1 verified, 1 difference");
    assert_eq!(verify.stats.cache_hits, 0);
    assert_eq!(f.plan()[0].action, Action::Different);
    assert_eq!(f.get("folder/日本語 & tea.txt"), b"HELLO");
    assert!(f.home.active().unwrap().is_empty());
    assert_eq!(
        f.home.history(Some(f.job.id), 2, 0).unwrap()[0].id,
        verify.id
    );
}

#[test]
fn cache_does_not_trust_a_backdated_change() {
    let f = Sandbox::new();
    f.put("record", "abc");
    f.backup();
    let p = f.source.join("record");
    let time = p.metadata().unwrap().modified().unwrap();
    std::thread::sleep(Duration::from_millis(30));
    f.put("record", "xyz");
    File::options()
        .write(true)
        .open(&p)
        .unwrap()
        .set_times(FileTimes::new().set_modified(time))
        .unwrap();
    assert_eq!(f.backup().stats.updates, 1);
    assert_eq!(f.get("record"), b"xyz");
}

#[test]
fn archive_restore_no_clobber_and_retention() {
    let mut f = Sandbox::new();
    f.job.options.plan.versions_per_file = 2;
    for data in ["old", "next", "third", "current"] {
        f.put("photos/item", data);
        f.backup();
    }
    let versions = f.home.versions(&f.job, "Photos", 10, 0).unwrap();
    assert_eq!(versions.len(), 2);
    let (last, total) = f.home.versions_with_total(&f.job, "Photos", 1, 1).unwrap();
    assert_eq!(total, 2);
    assert_eq!(last[0].key, versions[1].key);
    let restore = f.root.path().join("restored");
    fs::create_dir(&restore).unwrap();
    let path = f.home.restore(&f.job, &versions[0].key, &restore).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"third");
    assert!(f.home.restore(&f.job, &versions[1].key, &restore).is_err());
    assert_eq!(fs::read(path).unwrap(), b"third");
    let key = format!("{}/../escape", versions[0].key.split('/').next().unwrap());
    assert!(f.home.restore(&f.job, &key, &restore).is_err());
    assert_eq!(f.get("photos/item"), b"current");
}

#[test]
fn retention_still_applies_when_no_new_versions_are_saved() {
    let mut f = Sandbox::new();
    for data in ["a", "ab", "abc"] {
        f.put("item", data);
        f.backup();
    }
    assert_eq!(f.home.versions(&f.job, "item", 10, 0).unwrap().len(), 2);
    f.job.options.plan.version_updates = false;
    f.job.options.plan.versions_per_file = 1;
    f.put("item", "abcd");
    f.backup();
    assert_eq!(f.home.versions(&f.job, "item", 10, 0).unwrap().len(), 1);
}

#[test]
fn empty_folder_cleanup_is_independent_of_untracked_file_removal() {
    for removal in [Removal::Archive, Removal::Delete] {
        let mut f = Sandbox::new();
        f.put("keep", "source");
        fs::create_dir(f.source.join("shared")).unwrap();
        fs::create_dir_all(f.destination.join("shared")).unwrap();
        fs::create_dir_all(f.destination.join("extra/nested")).unwrap();
        f.seed("occupied/personal", "untracked");
        f.job.options.plan.removal = removal;
        f.job.options.plan.remove_untracked = false;
        f.job.options.plan.remove_empty_dirs = true;
        f.job.options.safety.protect_modified = true;
        f.backup();
        assert!(!f.destination.join("extra").exists());
        assert!(f.destination.join("shared").is_dir());
        assert_eq!(f.get("occupied/personal"), b"untracked");
    }
}

#[test]
fn archive_removed_files_and_recognize_renames() {
    let mut f = Sandbox::new();
    f.job.options.plan.removal = Removal::Archive;
    f.job.options.safety.max_delete_percent = 100;
    f.job.options.plan.remove_empty_dirs = true;
    f.put("a/old", "move");
    f.put("a/gone", "archive");
    f.seed("unrelated", "personal");
    f.backup();
    fs::rename(f.source.join("a/old"), f.source.join("renamed")).unwrap();
    fs::remove_file(f.source.join("a/gone")).unwrap();
    fs::remove_dir(f.source.join("a")).unwrap();
    let r = f.backup();
    assert_eq!(
        (r.stats.moves, r.stats.removals, r.stats.transferred),
        (1, 1, 0)
    );
    assert_eq!(f.get("renamed"), b"move");
    assert_eq!(f.get("unrelated"), b"personal");
    assert!(!f.destination.join("a").exists());
    assert_eq!(f.home.versions(&f.job, "gone", 10, 0).unwrap().len(), 1);
    assert!(
        f.plan()
            .iter()
            .any(|s| s.action == Action::Move && s.from.as_deref() == Some("a/old"))
    );
}

#[test]
fn deletion_guard_and_exclusion_protect_destination() {
    let mut f = Sandbox::new();
    f.job.options.plan.removal = Removal::Delete;
    f.put("important", "protect");
    f.put("filtered.tmp", "skip");
    f.backup();
    f.job.options.scan.exclude = vec!["*.tmp".into()];
    fs::remove_file(f.source.join("important")).unwrap();
    let r = f.run(Mode::Backup);
    assert_eq!(r.outcome, Outcome::Failed);
    assert_eq!(f.get("important"), b"protect");
    f.put("new", "different");
    assert_eq!(f.run(Mode::Backup).outcome, Outcome::Failed);
    assert!(!f.destination.join("new").exists());
    f.job.options.safety.max_delete_percent = 100;
    f.backup();
    assert!(!f.destination.join("important").exists());
    assert_eq!(f.get("filtered.tmp"), b"skip");
}

#[test]
fn age_size_filter_and_hidden_globs() {
    let mut f = Sandbox::new();
    f.put("sub/a.txt", "abc");
    f.put("sub/b.txt", "long");
    f.put("sub/empty.txt", "");
    f.put("root.txt", "abc");
    f.put("private/a.txt", "abc");
    f.put("sub/a.bin", "abc");
    f.job.options.scan.include = vec!["*.TXT".into()];
    f.job.options.scan.exclude = vec!["private".into()];
    f.job.options.scan.min_bytes = 1;
    f.job.options.scan.max_bytes = 3;
    let r = f.backup();
    assert_eq!(r.stats.completed, 2);
    assert_eq!(f.get("sub/a.txt"), b"abc");
    assert!(!f.destination.join("sub/a.bin").exists());
    assert!(!f.destination.join("private").exists());
    assert_eq!(f.get("root.txt"), b"abc");
}

#[test]
fn preserve_newer_then_force_refresh() {
    let mut f = Sandbox::new();
    f.job.options.safety.preserve_newer = true;
    f.put("a", b"source");
    f.seed("a", b"other");
    File::options()
        .write(true)
        .open(f.destination.join("a"))
        .unwrap()
        .set_times(FileTimes::new().set_modified(SystemTime::now() + Duration::from_secs(7200)))
        .unwrap();
    let r = f.backup();
    assert_eq!(r.stats.preserved, 1);
    assert_eq!(r.outcome, Outcome::Warning);
    assert_eq!(f.get("a"), b"other");
    f.job.options.safety.preserve_newer = false;
    f.backup();
    assert_eq!(f.get("a"), b"source");
    f.job.options.plan.force = true;
    assert_eq!(f.backup().stats.updates, 1);
}

#[test]
fn canaries_and_blocked_patterns_refuse_new_writes() {
    let mut f = Sandbox::new();
    f.put("file", "data");
    f.job.options.source_device.marker = "safe".into();
    f.job.options.source_device.marker_hash = blake3::hash(b"fixed").to_hex().to_string();
    assert_eq!(f.run(Mode::Backup).outcome, Outcome::Failed);
    f.put("safe", "changed");
    assert_eq!(f.run(Mode::Backup).outcome, Outcome::Failed);
    f.put("safe", "fixed");
    f.job.options.safety.blocked_patterns = vec!["*.locked".into()];
    f.put("folder/ransom.locked", "test");
    assert_eq!(f.run(Mode::Backup).outcome, Outcome::Failed);
    assert!(!f.destination.exists());
    f.job.options.safety.blocked_patterns.clear();
    f.backup();
}

#[test]
fn cannot_copy_to_source_or_state_or_claim_unowned_private_directory() {
    let mut f = Sandbox::new();
    f.put("a", "b");
    f.job.destination = f.source.join("child").to_string_lossy().into_owned();
    assert!(
        f.home
            .run(&f.job, Mode::Backup, Control::default())
            .is_err()
    );
    assert!(!f.source.join("child").exists());
    f.job.destination = f.home.path().join("child").to_string_lossy().into_owned();
    assert_eq!(f.run(Mode::Backup).outcome, Outcome::Failed);
    f.job.destination = f.destination.to_string_lossy().into_owned();
    f.seed(".harbor-data/do-not-touch", "precious");
    assert_eq!(f.run(Mode::Preview).outcome, Outcome::Failed);
    assert_eq!(f.run(Mode::Backup).outcome, Outcome::Failed);
    assert!(!f.destination.join("a").exists());
    assert_eq!(f.get(".harbor-data/do-not-touch"), b"precious");
}

#[test]
fn delta_copy_growth_shrink_and_final_verify() {
    let mut f = Sandbox::new();
    let t = &mut f.job.options.transfer;
    t.delta_min_mib = 0;
    t.retain_basis = true;
    t.block_kib = 4;
    t.verify_after = true;
    let mut bytes = vec![1u8; 4096 * 32];
    f.put("large", &bytes);
    f.backup();
    bytes[5000] = 9;
    f.put("large", &bytes);
    let r = f.backup();
    assert_eq!(
        (r.stats.transferred, r.stats.reused, r.stats.verified),
        (4096, 4096 * 31, 1)
    );
    bytes.truncate(12345);
    f.put("large", &bytes);
    f.backup();
    assert_eq!(f.get("large"), bytes);
    bytes.resize(17124, 53);
    f.put("large", &bytes);
    f.backup();
    assert_eq!(f.get("large"), bytes);
    assert_eq!(f.plan()[0].action, Action::Update);
}

#[test]
fn history_limits_and_atomic_config_updates() {
    let mut f = Sandbox::new();
    f.job.options.logging.keep_runs = 2;
    f.home.save_job(f.job.clone()).unwrap();
    assert_eq!(f.home.load().unwrap().jobs[0], f.job);
    assert!(
        f.home
            .update(|c| {
                c.jobs[0].options.safety.max_delete_percent = 201;
                Ok(())
            })
            .is_err()
    );
    assert_eq!(f.home.load().unwrap().jobs[0], f.job);
    f.put("file", "data");
    let first = f.backup();
    assert!(!f.home.events(first.id, None, 50, 0).unwrap().is_empty());
    f.backup();
    f.ok(Mode::Preview);
    assert_eq!(f.home.history(Some(f.job.id), 100, 0).unwrap().len(), 2);
    assert!(f.home.events(first.id, None, 50, 0).unwrap().is_empty());
}

#[cfg(windows)]
#[test]
fn metadata_only_changes_are_repaired_and_noop_does_not_touch_directories() {
    use std::os::windows::fs::FileTimesExt;
    let mut s = Sandbox::new();
    s.job.options.transfer.permissions = true;
    s.put("sub/record", "body");
    s.backup();
    let src = s.source.join("sub/record");
    let dst = s.destination.join("sub/record");
    let before = s.destination.join("sub");
    let initial = harbor_platform::identity(&before);
    let repeat = s.backup();
    assert_eq!(repeat.stats.completed, 0);
    assert_eq!(repeat.stats.metadata, 0);
    assert_eq!(harbor_platform::identity(&before), initial);
    let past = SystemTime::UNIX_EPOCH + Duration::from_secs(1_650_000_000);
    File::options()
        .write(true)
        .open(&src)
        .unwrap()
        .set_times(FileTimes::new().set_created(past))
        .unwrap();
    let repaired = s.backup();
    assert_eq!(repaired.stats.completed, 0);
    assert_eq!(repaired.stats.metadata, 1);
    assert_eq!(dst.metadata().unwrap().created().unwrap(), past);
    assert_eq!(
        harbor_platform::permissions_bytes(&src).unwrap(),
        harbor_platform::permissions_bytes(&dst).unwrap()
    );
}

#[test]
fn duplicate_rename_candidates_are_consumed_once_in_each_comparison_mode() {
    for comparison in [Compare::Cached, Compare::Metadata] {
        let mut s = Sandbox::new();
        s.job.options.plan.comparison = comparison;
        s.job.options.plan.removal = Removal::Archive;
        s.job.options.safety.max_delete_percent = 100;
        for i in 0..8 {
            s.put(&format!("a{i}"), "same");
        }
        s.put("unique", "diff");
        s.backup();
        for i in 0..8 {
            fs::rename(
                s.source.join(format!("a{i}")),
                s.source.join(format!("b{i}")),
            )
            .unwrap();
        }
        s.put("b8", "same");
        fs::rename(s.source.join("unique"), s.source.join("other")).unwrap();
        let r = s.backup();
        assert_eq!((r.stats.moves, r.stats.completed), (9, 1));
        assert_eq!(s.get("other"), b"diff");
        for i in 0..9 {
            assert_eq!(s.get(&format!("b{i}")), b"same");
        }
        assert_eq!(s.ok(Mode::Verify).stats.verified, 10);
    }
}
