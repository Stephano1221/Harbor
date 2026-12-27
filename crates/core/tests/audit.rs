mod common;

use common::Sandbox;
use harbor_core::{Action, Mode, Outcome, config::Compare};
use std::fs;

#[test]
fn checks_offline_source_and_detects_missing_and_corrupt_files() {
    let f = Sandbox::new();
    f.put("docs/moved", "abcd");
    f.put("docs/corrupt", "1234");
    f.put("empty", b"");
    f.backup();
    fs::rename(&f.source, f.root.path().join("offline")).unwrap();
    let r = f.ok(Mode::Audit);
    assert_eq!((r.stats.verified, r.stats.cache_hits), (3, 0));
    f.seed("docs/corrupt", "abcd");
    fs::remove_file(f.destination.join("docs/moved")).unwrap();
    let r = f.run(Mode::Audit);
    assert_eq!(r.outcome, Outcome::Failed);
    assert_eq!(r.stats.differences, 2);
    assert_eq!(r.stats.verified, 1);
    assert_eq!(f.plan()[0].action, Action::Different);
    assert_eq!(f.plan()[1].action, Action::Missing);
    assert_eq!(f.get("docs/corrupt"), b"abcd");
    assert_eq!(f.run(Mode::Audit).stats.differences, 2);
    f.seed("docs/corrupt", "1234");
    f.seed("docs/moved", "abcd");
    assert_eq!(f.ok(Mode::Audit).stats.verified, 3);
}

#[test]
fn another_destination_cannot_reuse_the_baseline() {
    let mut f = Sandbox::new();
    f.put("a", "test");
    f.backup();
    let other = f.root.path().join("second");
    fs::create_dir(&other).unwrap();
    f.job.destination = other.to_str().unwrap().to_owned();
    assert_eq!(f.run(Mode::Audit).outcome, Outcome::Failed);
    f.backup();
    f.job.destination = f.destination.to_str().unwrap().to_owned();
    assert_eq!(f.ok(Mode::Audit).stats.verified, 1);
}

#[test]
fn preview_and_a_failed_live_check_cannot_overwrite_the_baseline() {
    let mut f = Sandbox::new();
    f.put("a", "first");
    f.backup();
    f.put("a", "second");
    f.ok(Mode::Preview);
    let failed = f.run(Mode::Verify);
    assert_eq!(failed.outcome, Outcome::Failed);
    assert_eq!(f.ok(Mode::Audit).stats.verified, 1);
    f.job.options.safety.max_copy_bytes = 1;
    assert_eq!(f.run(Mode::Backup).outcome, Outcome::Failed);
    assert_eq!(f.ok(Mode::Audit).stats.verified, 1);
    let results = f.home.latest_results(std::slice::from_ref(&f.job)).unwrap();
    assert_eq!(results.len(), 3);
    assert!(results.contains(&failed));
    assert_eq!(f.home.report(failed.id).unwrap(), Some(failed));
}

#[test]
fn metadata_only_backup_refuses_unsupported_integrity_claim() {
    let mut f = Sandbox::new();
    f.job.options.plan.comparison = Compare::Metadata;
    f.put("a", "test");
    f.backup();
    let check = f.run(Mode::Audit);
    assert_eq!(check.outcome, Outcome::Failed);
    assert!(check.message.contains("metadata comparison"));
    f.job.options.plan.comparison = Compare::Hash;
    f.backup();
    assert_eq!(f.ok(Mode::Audit).stats.verified, 1);
}

#[test]
fn stale_editor_cannot_overwrite_other_edits() {
    let f = Sandbox::new();
    f.home.save_draft(None, f.job.clone()).unwrap();
    let mut other = f.job.clone();
    other.enabled = false;
    f.home.save_job(other.clone()).unwrap();
    assert!(f.home.save_draft(Some(f.job.clone()), f.job).is_err());
    assert_eq!(f.home.load().unwrap().jobs, vec![other]);
}
