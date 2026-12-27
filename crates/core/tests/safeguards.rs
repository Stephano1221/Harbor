mod common;

use common::Sandbox;
use harbor_core::{
    Action, Home, Mode, Outcome, RestorePolicy, VersionRecord,
    config::{Compare, Links, Removal},
};
use std::fs;

#[test]
fn out_of_range_old_copy_is_matched_and_unrelated_extras_are_left_alone() {
    let mut s = Sandbox::new();
    s.job.options.scan.max_bytes = 4;
    s.job.options.plan.removal = Removal::Delete;
    s.job.options.plan.remove_untracked = true;
    s.job.options.transfer.verify_after = true;
    s.put("item", "new");
    s.seed("item", "older version");
    s.seed("unrelated", "too large");
    let r = s.backup();
    assert_eq!(r.stats.updates, 1);
    assert_eq!(r.stats.verified, 1);
    assert_eq!(s.get("item"), b"new");
    assert_eq!(s.get("unrelated"), b"too large");
    assert_eq!(s.home.versions(&s.job, "", 5, 0).unwrap().len(), 1);
}

#[test]
fn permanent_cleanup_preserves_changed_destination_across_runs() {
    let mut s = Sandbox::new();
    s.job.options.plan.removal = Removal::Delete;
    s.job.options.safety.max_delete_percent = 100;
    s.put("original", "old");
    s.put("stay", "safe");
    s.backup();
    fs::remove_file(s.source.join("original")).unwrap();
    s.seed("original", "replacement");
    for _ in 0..2 {
        let r = s.backup();
        assert_eq!(r.outcome, Outcome::Warning);
        assert_eq!(r.stats.preserved, 1);
        assert_eq!(s.plan()[0].action, Action::Preserve);
        assert_eq!(s.get("original"), b"replacement");
    }
    s.job.options.safety.protect_modified = false;
    s.backup();
    assert!(!s.destination.join("original").exists());
}

#[test]
fn a_stale_scan_hash_cannot_authorize_a_permanent_deletion() {
    let mut s = Sandbox::new();
    s.job.options.plan.removal = Removal::Delete;
    s.job.options.safety.max_delete_percent = 100;
    s.put("obsolete", "saved");
    s.put("stay", "ok");
    s.backup();
    fs::remove_file(s.source.join("obsolete")).unwrap();
    s.seed("obsolete", "other");
    assert_eq!(s.ok(Mode::Preview).stats.preserved, 1);
    // Simulate a share reusing the identity and timestamps of the old
    // contents by giving this test entry an obsolete cached digest.
    let db = rusqlite::Connection::open(
        s.home
            .path()
            .join("index")
            .join(format!("{}.sqlite3", s.job.id)),
    )
    .unwrap();
    let changed = db
        .execute(
            "UPDATE cache SET digest=(SELECT digest FROM managed WHERE k='obsolete')
        WHERE side=1 AND k='obsolete'",
            [],
        )
        .unwrap();
    drop(db);
    let r = s.run(Mode::Backup);
    if changed == 0 {
        // Filesystems without a usable identity never reuse a cached hash.
        assert_eq!(r.stats.preserved, 1);
    } else {
        assert_eq!(r.outcome, Outcome::Failed);
        assert!(r.message.contains("changed before deletion"), "{r:?}");
        assert_eq!(r.stats.removals, 1);
    }
    assert_eq!(s.get("obsolete"), b"other");
}

#[test]
fn missing_proof_and_externally_changed_rename_candidates_are_preserved() {
    for comparison in [Compare::Cached, Compare::Metadata] {
        let mut s = Sandbox::new();
        s.job.options.plan.comparison = comparison;
        s.job.options.plan.removal = Removal::Delete;
        s.job.options.safety.max_delete_percent = 100;
        s.put("vanished", "original");
        s.backup();
        fs::remove_file(s.source.join("vanished")).unwrap();
        if comparison == Compare::Cached {
            s.seed("vanished", "new data");
        }
        let keep = s.get("vanished");
        s.put("other", &keep);
        let r = s.backup();
        assert_eq!(r.stats.moves, 0);
        assert_eq!(r.stats.preserved, 1);
        assert_eq!(s.get("vanished"), keep);
        assert_eq!(s.get("other"), keep);
    }
}

#[test]
fn cleanup_checks_saved_link_target_and_kind() {
    let mut s = Sandbox::new();
    s.job.options.scan.links = Links::Preserve;
    s.job.options.plan.removal = Removal::Delete;
    s.job.options.safety.max_delete_percent = 100;
    s.put("keeper", "safe");
    let src = s.source.join("shortcut");
    let dst = s.destination.join("shortcut");
    if let Err(err) = harbor_platform::create_link("keeper".as_ref(), &src, false) {
        eprintln!("Symlink privilege unavailable: {err:#}");
        return;
    }
    s.backup();
    fs::remove_file(&src).unwrap();
    fs::remove_file(&dst).unwrap();
    harbor_platform::create_link("unexpected".as_ref(), &dst, false).unwrap();
    assert_eq!(s.backup().stats.preserved, 1);
    assert_eq!(
        fs::read_link(&dst).unwrap(),
        std::path::Path::new("unexpected")
    );
    fs::remove_file(&dst).unwrap();
    s.seed("shortcut", "external");
    assert_eq!(s.backup().stats.preserved, 1);
    assert_eq!(s.get("shortcut"), b"external");
    fs::remove_file(&dst).unwrap();
    harbor_platform::create_link("keeper".as_ref(), &dst, false).unwrap();
    assert_eq!(s.backup().stats.removals, 1);
    assert!(dst.symlink_metadata().is_err());
    assert_eq!(s.get("keeper"), b"safe");
}

#[test]
fn no_content_verification_is_never_green() {
    let s = Sandbox::new();
    s.seed("unrelated", "do not touch");
    let r = s.ok(Mode::Verify);
    assert_eq!(r.outcome, Outcome::Warning);
    assert_eq!(r.stats.verified, 0);
}

#[test]
fn empty_source_guard_includes_removing_empty_directories() {
    let mut s = Sandbox::new();
    s.job.options.plan.removal = Removal::Archive;
    s.job.options.plan.remove_empty_dirs = true;
    fs::create_dir(s.source.join("folder")).unwrap();
    s.backup();
    fs::remove_dir(s.source.join("folder")).unwrap();
    let r = s.run(Mode::Backup);
    assert_eq!(r.outcome, Outcome::Failed);
    assert!(s.destination.join("folder").is_dir());
}

#[test]
fn data_owned_by_nested_backups_never_enters_the_mirror() {
    let s = Sandbox::new();
    s.put("archives/.harbor-data/history/file.txt", "private");
    s.put("archives/public", "public");
    let r = s.backup();
    assert_eq!(r.stats.completed, 1);
    assert!(!s.destination.join("archives/.harbor-data").exists());
    assert_eq!(s.get("archives/public"), b"public");
}

#[test]
fn multiple_missing_destination_parents_are_created_only_by_backup() {
    let mut s = Sandbox::new();
    let root = s.destination.join("nested").join("child");
    s.job.destination = root.to_str().unwrap().to_owned();
    s.put("a", "value");
    s.ok(Mode::Preview);
    assert!(!s.destination.exists());
    s.backup();
    assert_eq!(fs::read(root.join("a")).unwrap(), b"value");
}

#[test]
fn restore_rejects_another_jobs_private_storage_and_profile_descendants() {
    let s = Sandbox::new();
    s.put("state/surprise", "old");
    s.backup();
    s.put("state/surprise", "new");
    s.backup();
    let v = &s.home.versions(&s.job, "surprise", 1, 0).unwrap()[0];
    let other = s.destination.join(".harbor-data").join("another-job");
    fs::create_dir(&other).unwrap();
    assert!(s.home.restore(&s.job, &v.key, &other).is_err());
    assert!(!other.join("state").exists());
    // The chosen parent itself is outside the profile, but the restored
    // relative path would resolve directly into the profile.
    let outside_archive = s.root.path().join("recovery-parent");
    fs::create_dir(&outside_archive).unwrap();
    let home = harbor_core::Home::open(outside_archive.join("state")).unwrap();
    assert!(home.restore(&s.job, &v.key, &outside_archive).is_err());
    assert!(!home.path().join("surprise").exists());
}

#[test]
fn restore_detects_archived_damage_even_after_log_rotation() {
    let mut s = Sandbox::new();
    s.job.options.logging.keep_runs = 1;
    s.put("one.txt", "alpha");
    s.backup();
    s.put("one.txt", "bravo");
    s.backup();
    s.ok(Mode::Verify);
    let v = &s.home.versions(&s.job, "one", 1, 0).unwrap()[0];
    let archive = s
        .destination
        .join(".harbor-data")
        .join(s.job.id.to_string())
        .join("history")
        .join(&v.key);
    let folder = s.root.path().join("recovery");
    fs::create_dir(&folder).unwrap();
    fs::write(&archive, "error").unwrap();
    let error = s.home.restore(&s.job, &v.key, &folder).unwrap_err();
    assert!(error.to_string().contains("recorded"));
    assert!(!folder.join("one.txt").exists());
    fs::write(&archive, "alpha").unwrap();
    let output = s.home.restore(&s.job, &v.key, &folder).unwrap();
    assert_eq!(fs::read(output).unwrap(), b"alpha");
}

#[test]
fn missing_profile_recovery_is_explicit_and_cannot_bypass_a_known_record() {
    let mut s = Sandbox::new();
    s.job.options.logging.keep_runs = 1;
    s.put("docs/original", "first");
    s.backup();
    s.put("docs/original", "second");
    s.backup();
    s.ok(Mode::Verify); // rotate the log that created the version
    let v = &s.home.versions(&s.job, "", 10, 0).unwrap()[0];
    assert_eq!(v.record, VersionRecord::Stored);
    let folder = s.root.path().join("recovered");
    fs::create_dir(&folder).unwrap();
    let fallback = RestorePolicy::AllowUnrecorded;
    let other = Home::open(s.root.path().join("second-profile")).unwrap();
    assert_eq!(
        other.versions(&s.job, "", 1, 0).unwrap()[0].record,
        VersionRecord::Unavailable
    );
    assert!(other.restore(&s.job, &v.key, &folder).is_err());
    assert!(!folder.join("docs").exists());
    let out = other
        .restore_with_policy(&s.job, &v.key, &folder, fallback)
        .unwrap();
    assert_eq!(fs::read(&out).unwrap(), b"first");

    let archive = s
        .destination
        .join(".harbor-data")
        .join(s.job.id.to_string())
        .join("history")
        .join(&v.key);
    let recovery = s.root.path().join("empty");
    fs::create_dir(&recovery).unwrap();
    fs::write(&archive, "bad!!").unwrap();
    for key in [
        v.key.clone(),
        v.key.replace("original", "ORIGINAL"),
        v.key.replace("docs/", "docs\\"),
        v.key.to_uppercase(),
    ] {
        assert!(
            s.home
                .restore_with_policy(&s.job, &key, &recovery, fallback)
                .is_err()
        );
    }
    fs::rename(&archive, archive.with_file_name("changed")).unwrap();
    let renamed = &s.home.versions(&s.job, "", 1, 0).unwrap()[0];
    assert_eq!(renamed.record, VersionRecord::Unexpected);
    assert!(
        s.home
            .restore_with_policy(&s.job, &renamed.key, &recovery, fallback)
            .is_err()
    );
    assert_eq!(fs::read_dir(&recovery).unwrap().count(), 0);
}

#[test]
fn a_new_profile_never_trims_unrecorded_versions() {
    let mut s = Sandbox::new();
    s.put("file", "first");
    s.backup();
    s.put("file", "second");
    s.backup();
    let prior = s.home.versions(&s.job, "", 1, 0).unwrap().remove(0);
    let new = Home::open(s.root.path().join("new-profile")).unwrap();
    s.job.options.plan.versions_per_file = 1;
    for value in ["third", "fourth"] {
        s.put("file", value);
        assert!(
            new.run(&s.job, Mode::Backup, Default::default())
                .unwrap()
                .successful()
        );
    }
    let remaining = new.versions(&s.job, "", 10, 0).unwrap();
    assert_eq!(remaining.len(), 2);
    assert_eq!(remaining[0].record, VersionRecord::Stored);
    assert_eq!(remaining[1].key, prior.key);
    let restore = s.root.path().join("restored");
    fs::create_dir(&restore).unwrap();
    let path = s.home.restore(&s.job, &prior.key, &restore).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"first");
}
