mod common;
use common::Sandbox;
use harbor_core::{config::*, *};
use std::{
    fs, thread,
    time::{Duration, Instant},
};

#[cfg(windows)]
#[test]
fn cleanup_respects_readonly_and_never_removes_nonempty_folders() {
    let mut f = Sandbox::new();
    f.put("keep", b"source");
    f.seed("occupied/keep.tmp", b"excluded");
    let empty = f.destination.join("empty");
    let occupied = f.destination.join("occupied");
    fs::create_dir(&empty).unwrap();
    for path in [&empty, &occupied] {
        harbor_platform::set_attributes(path, 0x21).unwrap();
    }
    f.job.options.scan.exclude = vec!["**/*.tmp".into()];
    f.job.options.plan.removal = Removal::Delete;
    f.job.options.plan.remove_untracked = true;
    f.job.options.plan.remove_empty_dirs = true;
    f.job.options.safety.protect_readonly = true;
    f.backup();
    assert!(empty.is_dir());
    f.job.options.safety.protect_readonly = false;
    f.backup();
    assert!(!empty.exists());
    assert_eq!(f.get("occupied/keep.tmp"), b"excluded");
    assert!(occupied.metadata().unwrap().permissions().readonly());
}

fn until(mut predicate: impl FnMut() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(start.elapsed() < Duration::from_secs(12), "Timed out");
        thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn pause_cancel_and_resume_with_cross_process_requests() {
    let mut f = Sandbox::new();
    f.job.options.transfer.limit_kib_s = 512;
    f.job.options.transfer.resume_min_mib = 0;
    let bytes: Vec<u8> = (0..2 * 1024 * 1024).map(|i| (i * 13) as u8).collect();
    f.put("big", &bytes);
    f.seed("big", b"original");
    let c = Control::default();
    let (home, job, ctrl) = (f.home.clone(), f.job.clone(), c.clone());
    let run = thread::spawn(move || home.run(&job, Mode::Backup, ctrl).unwrap());
    until(|| c.progress().phase == Phase::Copy && c.progress().bytes >= 262144);
    f.home.request(f.job.id, Request::Pause).unwrap();
    until(|| c.paused());
    let done = c.progress().bytes;
    thread::sleep(Duration::from_millis(350));
    assert_eq!(c.progress().bytes, done);
    assert_eq!(f.get("big"), b"original");
    let busy = f
        .home
        .run(&f.job, Mode::Preview, Control::default())
        .unwrap_err();
    assert!(busy.is::<Busy>());
    let mut other = f.job.clone();
    other.id = Uuid::new_v4();
    other.options.schedule.queue = "another".into();
    assert!(
        f.home
            .run(&other, Mode::Backup, Control::default())
            .unwrap_err()
            .is::<Busy>()
    );
    f.home.request(f.job.id, Request::Resume).unwrap();
    until(|| !c.paused());
    f.home.request(f.job.id, Request::Cancel).unwrap();
    let interrupted = run.join().unwrap();
    assert_eq!(interrupted.outcome, Outcome::Cancelled);
    assert_eq!(f.get("big"), b"original");
    // Deliberately damage one part of the saved prefix. All resumed blocks
    // must match the live source, irrespective of the partial's name.
    let stage = f
        .destination
        .join(".harbor-data")
        .join(f.job.id.to_string())
        .join("staging");
    let file = fs::read_dir(&stage)
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let mut partial = fs::read(&file).unwrap();
    assert!(partial.len() >= 262144);
    partial[0] ^= 1;
    fs::write(&file, &partial).unwrap();
    f.job.options.transfer.limit_kib_s = 0;
    f.job.options.destination_device.profile = IoProfile::Custom;
    f.job.options.transfer.buffer_kib = 128;
    let r = f.backup();
    assert!(r.stats.resumed >= 128 * 1024);
    assert_eq!(r.stats.transferred + r.stats.resumed, bytes.len() as u64);
    assert_eq!(f.get("big"), bytes);
    assert!(f.home.active().unwrap().is_empty());
}

#[test]
fn changing_source_prevents_publish_and_delete() {
    let mut f = Sandbox::new();
    f.job.options.plan.removal = Removal::Delete;
    f.job.options.plan.remove_untracked = true;
    f.job.options.safety.max_delete_percent = 100;
    f.job.options.transfer.limit_kib_s = 1024;
    f.put("big", vec![7; 1024 * 1024]);
    f.seed("big", "original");
    f.seed("extra", "safe");
    let (home, job, ctl) = (f.home.clone(), f.job.clone(), Control::default());
    let worker = ctl.clone();
    let handle = thread::spawn(move || home.run(&job, Mode::Backup, worker).unwrap());
    until(|| ctl.progress().phase == Phase::Copy && ctl.progress().bytes > 0);
    f.put("big", b"overwritten");
    let report = handle.join().unwrap();
    assert_eq!(report.outcome, Outcome::Failed);
    assert_eq!(f.get("big"), b"original");
    assert_eq!(f.get("extra"), b"safe");
}

fn try_hard_link(from: &std::path::Path, to: &std::path::Path) -> bool {
    match fs::hard_link(from, to) {
        Ok(()) => true,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Unsupported
            ) =>
        {
            eprintln!("Hard link setup unavailable on this filesystem: {e}");
            false
        }
        Err(e) => panic!("Unexpected hard link setup error: {e}"),
    }
}

#[test]
fn archive_detaches_history_from_other_hard_links() {
    let mut f = Sandbox::new();
    f.job.options.plan.removal = Removal::Archive;
    f.job.options.safety.max_delete_percent = 100;
    f.put("old", "original");
    f.put("keep", "other");
    f.backup();
    let other = f.root.path().join("other-link");
    if !try_hard_link(&f.destination.join("old"), &other) {
        return;
    }
    fs::remove_file(f.source.join("old")).unwrap();
    assert_eq!(f.backup().stats.versions, 1);
    assert!(!f.destination.join("old").exists());
    fs::write(&other, "modified").unwrap();
    let entry = &f.home.versions(&f.job, "old", 2, 0).unwrap()[0];
    let output = f.root.path().join("recovery");
    fs::create_dir(&output).unwrap();
    let restored = f.home.restore(&f.job, &entry.key, &output).unwrap();
    assert_eq!(fs::read(restored).unwrap(), b"original");
    assert_eq!(fs::read(other).unwrap(), b"modified");
}

#[test]
fn follow_rejects_aliases_into_private_storage() {
    let mut f = Sandbox::new();
    f.job.options.scan.links = Links::Follow;
    f.put("archive/.harbor-data/private", "private");
    let original = f.source.join("archive/.harbor-data");
    if let Err(e) = harbor_platform::create_link(&original, &f.source.join("archive-alias"), true) {
        eprintln!("Symlink privilege unavailable: {e:#}");
        return;
    }
    let r = f.run(Mode::Backup);
    assert_eq!(r.outcome, Outcome::Failed);
    assert!(r.message.contains("private"), "{}", r.message);
    assert!(!f.destination.exists());
}

#[test]
fn preexisting_hard_link_as_partial_is_never_modified() {
    let mut f = Sandbox::new();
    f.job.options.transfer.resume_min_mib = 0;
    f.backup();
    let sentinel = f.root.path().join("sentinel");
    fs::write(&sentinel, "private").unwrap();
    let part = f
        .destination
        .join(".harbor-data")
        .join(f.job.id.to_string())
        .join("staging")
        .join(format!("{}.part", blake3::hash(b"attack").to_hex()));
    if !try_hard_link(&sentinel, &part) {
        return;
    }
    f.put("attack", "payload");
    assert_eq!(f.run(Mode::Backup).outcome, Outcome::Failed);
    assert_eq!(fs::read(sentinel).unwrap(), b"private");
    assert!(!f.destination.join("attack").exists());
}

#[test]
fn long_paths_nested_and_parallel_scan() {
    let mut f = Sandbox::new();
    f.job.options.scan.threads = 4;
    f.job.options.scan.buffer_entries = 1;
    let long = format!(
        "{}record.bin",
        format!("{}/", "日本語-deep-folder-".repeat(3)).repeat(7)
    );
    f.put(&long, b"long name");
    for i in 0..40 {
        f.put(&format!("d{i}/a/b/c/item"), format!("number {i}"));
    }
    let r = f.backup();
    assert_eq!(r.stats.source_files, 41);
    assert_eq!(f.get(&long), b"long name");
    f.job.options.scan.parallel_roots = false;
    assert_eq!(f.ok(Mode::Verify).stats.verified, 41);
}

#[cfg(windows)]
#[test]
fn windows_time_streams_and_read_only_attributes() {
    use std::os::windows::fs::MetadataExt;
    let mut f = Sandbox::new();
    if volume(&f.source).unwrap().filesystem != "NTFS" {
        return;
    }
    f.job.options.transfer.streams = true;
    f.put("item", "primary");
    f.put("item:info", "alternate");
    let path = f.source.join("item");
    harbor_platform::set_attributes(&path, 3).unwrap();
    let r = f.backup();
    assert_eq!(r.stats.verified, 1);
    assert_eq!(f.get("item:info"), b"alternate");
    let to = f.destination.join("item");
    assert_eq!(
        path.metadata().unwrap().last_write_time(),
        to.metadata().unwrap().last_write_time()
    );
    assert_eq!(to.metadata().unwrap().file_attributes() & 3, 3);
    harbor_platform::set_attributes(&path, 0).unwrap();
    f.put("item:info", "changed stream");
    assert_eq!(f.backup().stats.preserved, 1);
    f.job.options.safety.protect_readonly = false;
    f.backup();
    assert_eq!(f.get("item:info"), b"changed stream");
}

#[test]
fn links_never_escape_and_preserved_links_are_not_traversed() {
    let mut f = Sandbox::new();
    let outside = f.root.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("secret"), b"external").unwrap();
    if let Err(e) = harbor_platform::create_link(&outside, &f.source.join("link"), true) {
        eprintln!("Symlink privilege unavailable: {e:#}");
        return;
    }
    f.backup();
    assert!(!f.destination.join("link").exists());
    f.job.options.scan.links = Links::Follow;
    assert_eq!(f.run(Mode::Backup).outcome, Outcome::Failed);
    f.job.options.scan.links = Links::Preserve;
    f.backup();
    assert_eq!(fs::read_link(f.destination.join("link")).unwrap(), outside);
    let mut other = Sandbox::new();
    fs::create_dir(&other.destination).unwrap();
    harbor_platform::create_link(&outside, &other.destination.join("folder"), true).unwrap();
    other.put("folder/secret", "should not be written");
    other.job.options.plan.removal = Removal::Delete;
    assert_eq!(other.run(Mode::Backup).outcome, Outcome::Failed);
    assert_eq!(fs::read(outside.join("secret")).unwrap(), b"external");
}

#[test]
fn previews_and_verification_never_execute_hooks() {
    let mut f = Sandbox::new();
    f.put("file", "x");
    f.job.options.execution.before = vec![
        f.root
            .path()
            .join("nonexistent-hook.exe")
            .to_string_lossy()
            .into_owned(),
    ];
    f.ok(Mode::Preview);
    assert_eq!(f.run(Mode::Verify).stats.differences, 1);
    assert!(!f.destination.exists());
    let failure = f.run(Mode::Backup);
    assert_eq!(failure.outcome, Outcome::Failed);
    assert!(failure.message.contains("before hook"));
    assert!(!f.destination.exists());
    f.job.options.execution.require_hook_success = false;
    assert_eq!(f.backup().outcome, Outcome::Warning);
}

#[test]
fn manifest_channels_are_checked_without_executing_an_update() {
    let f = Sandbox::new();
    let path = f.root.path().join("updates.json");
    fs::write(
        &path,
        serde_json::json!({"channels":{
            "stable":{"version":"0.1.0","harbor":{"url":"https://example.com/stable"},"harborctl":{"url":"https://example.com/cli"}},
            "beta":{"version":"0.9.0-beta.2","harbor":{"url":"https://example.com/beta"},"harborctl":{"url":"https://example.com/beta-cli"}},
            "unsafe":{"version":"99.9.9","harbor":{"url":"file:///unsafe"},"harborctl":{"url":"https://example.com/cli"}}
        }}).to_string(),
    )
    .unwrap();
    let mut pref = Preferences {
        update_manifest: path.to_string_lossy().into_owned(),
        ..Default::default()
    };
    assert_eq!(check_update(&pref).unwrap(), None);
    pref.update_channel = "beta".into();
    assert_eq!(
        check_update(&pref).unwrap().unwrap().version,
        "0.9.0-beta.2"
    );
    assert_eq!(
        check_update(&pref).unwrap().unwrap().url,
        "https://example.com/beta"
    );
    assert_eq!(
        check_cli_update(&pref).unwrap().unwrap().url,
        "https://example.com/beta-cli"
    );
    pref.update_channel = "unsafe".into();
    assert!(check_update(&pref).is_err());
}

#[test]
fn aggregate_read_and_write_limits_apply_across_workers() {
    let mut f = Sandbox::new();
    f.job.options.transfer.read_limit_kib_s = 256;
    f.job.options.transfer.limit_kib_s = 256;
    f.job.options.destination_device.profile = IoProfile::Custom;
    f.job.options.transfer.workers = 4;
    for i in 0..4 {
        f.put(&format!("folder-{i}/item"), vec![17; 32 * 1024]);
    }
    let start = Instant::now();
    f.ok(Mode::Preview);
    assert!(start.elapsed() >= Duration::from_millis(470));
    f.job.options.transfer.read_limit_kib_s = 0;
    let start = Instant::now();
    f.backup();
    assert!(start.elapsed() >= Duration::from_millis(470));
    f.job.options.transfer.read_limit_kib_s = 256;
    let start = Instant::now();
    f.ok(Mode::Verify);
    assert!(start.elapsed() >= Duration::from_millis(950));
}
