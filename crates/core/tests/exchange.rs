mod common;
use common::Sandbox;
use harbor_core::{Config, Job, Uuid};
use std::fs;

#[test]
fn preserve_newer_belongs_to_safety() {
    use harbor_core::config::Options;

    assert!(Options::default().safety.preserve_newer);
    let options: Options = toml::from_str("[safety]\npreserve_newer = false").unwrap();
    assert!(!options.safety.preserve_newer);
    assert!(toml::from_str::<Options>("[plan]\npreserve_newer = false").is_err());
}

#[test]
fn exports_work_for_cli_migration_and_disabled_editor_drafts() {
    let f = Sandbox::new();
    let mut second = f.job.clone();
    second.id = Uuid::new_v4();
    second.name = "Project 2".into();
    second.options.schedule.trigger = harbor_core::config::Trigger::Realtime;
    second.options.scan.exclude.push("scratch/**".into());
    f.home.save_job(f.job.clone()).unwrap();
    f.home.save_job(second.clone()).unwrap();
    let all = f.root.path().join("config.toml");
    let single = f.root.path().join("job.toml");
    f.home.export_config(&all, None).unwrap();
    f.home.export_config(&single, Some(second.id)).unwrap();

    assert_eq!(Job::from_file(&single).unwrap(), second);
    let profile: Config = toml::from_str(&fs::read_to_string(&all).unwrap()).unwrap();
    assert_eq!(profile, f.home.load().unwrap());
    for (path, count) in [(&all, 2), (&single, 1)] {
        let candidates = Config::import_drafts(path).unwrap();
        assert_eq!(candidates.len(), count);
        for draft in &candidates {
            assert!(!draft.enabled);
            assert!(profile.jobs.iter().all(|j| j.id != draft.id));
            let original = profile.find(&draft.name).unwrap();
            assert_eq!(draft.options, original.options);
            assert_eq!(draft.source, original.source);
            assert_eq!(draft.destination, original.destination);
        }
    }
    assert_eq!(f.home.load().unwrap(), profile);
    assert!(!f.destination.exists());
}

#[test]
fn exports_cannot_overwrite_private_state_and_invalid_files_leave_no_changes() {
    let f = Sandbox::new();
    f.home.save_job(f.job.clone()).unwrap();
    let cfg = f.home.load().unwrap();
    assert!(
        f.home
            .export_config(&f.home.config_path(), Some(f.job.id))
            .is_err()
    );
    let archive = f.root.path().join(".harbor-data");
    fs::create_dir(&archive).unwrap();
    assert!(f.home.export_config(&archive.join("file"), None).is_err());
    let bad = f.root.path().join("bad.toml");
    fs::write(&bad, "format = 1\njobs = []").unwrap();
    assert!(Config::import_drafts(&bad).is_err());
    fs::write(&bad, "format = 1\nmispeled = 5").unwrap();
    assert!(Config::import_drafts(&bad).is_err());
    assert!(f.home.export_config(&bad, Some(Uuid::new_v4())).is_err());
    assert_eq!(fs::read_to_string(bad).unwrap(), "format = 1\nmispeled = 5");
    assert_eq!(f.home.load().unwrap(), cfg);
}

#[test]
fn preferences_save_preserves_live_pause_and_rejects_lost_updates() {
    let f = Sandbox::new();
    let original = f.home.load().unwrap().preferences;
    let mut draft = original.clone();
    draft.concurrent = 3;
    f.home
        .update(|cfg| {
            cfg.preferences.paused = true;
            Ok(())
        })
        .unwrap();
    let saved = f
        .home
        .save_preferences(original.clone(), draft.clone())
        .unwrap();
    assert!(saved.paused);
    assert_eq!(saved.concurrent, 3);
    assert_eq!(
        f.home.save_preferences(original.clone(), draft).unwrap(),
        saved
    );
    let mut stale = original.clone();
    stale.tick_secs = 2;
    assert!(f.home.save_preferences(original, stale).is_err());
    assert_eq!(f.home.load().unwrap().preferences, saved);
}
