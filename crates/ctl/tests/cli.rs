use std::{fs, path::Path, process::Command};

fn ctl(home: &Path, args: &[&str]) -> (bool, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_harborctl"))
        .arg("--home")
        .arg(home)
        .args(args)
        .output()
        .unwrap();
    let result = String::from_utf8(o.stdout).unwrap();
    if !o.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&o.stderr));
    }
    (o.status.success(), result)
}

#[test]
fn cli_roundtrip_and_verification_exit_status() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("state");
    let source = dir.path().join("source");
    let dest = dir.path().join("destination");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("taxes.txt"), b"hello").unwrap();
    assert!(
        ctl(
            &home,
            &[
                "add",
                "Office",
                source.to_str().unwrap(),
                dest.to_str().unwrap()
            ]
        )
        .0
    );
    assert!(ctl(&home, &["validate"]).0);
    let (ok, out) = ctl(&home, &["preview", "Office"]);
    assert!(ok && out.contains("taxes.txt") && !dest.exists());
    assert!(ctl(&home, &["run", "Office"]).0);
    assert!(ctl(&home, &["verify", "Office"]).0);
    assert_eq!(fs::read(dest.join("taxes.txt")).unwrap(), b"hello");
    fs::write(dest.join("taxes.txt"), "HELLO").unwrap();
    assert!(!ctl(&home, &["verify", "Office"]).0);
    let (ok, data) = ctl(&home, &["--json", "history", "Office"]);
    assert!(ok);
    let runs: serde_json::Value = serde_json::from_str(&data).unwrap();
    assert_eq!(runs[0]["outcome"], "Failed");
    assert_eq!(runs.as_array().unwrap().len(), 4);
    let (ok, issues) = ctl(&home, &["--json", "history", "Office", "--kind", "issues"]);
    assert!(ok);
    let issues: Vec<serde_json::Value> = serde_json::from_str(&issues).unwrap();
    assert_eq!(issues, vec![runs[0].clone()]);
    let (ok, page) = ctl(
        &home,
        &[
            "--json",
            "history",
            "--kind",
            "verification",
            "--filter",
            "FFIc",
            "--limit",
            "1",
            "--offset",
            "1",
        ],
    );
    assert!(ok);
    let page: Vec<serde_json::Value> = serde_json::from_str(&page).unwrap();
    assert_eq!(page, vec![runs[1].clone()]);
    assert!(ctl(&home, &["forget", "Office"]).0);
    let (ok, archived) = ctl(
        &home,
        &["history", "--kind", "preview", "--filter", "office"],
    );
    assert!(ok && archived.contains("Office") && archived.lines().count() == 1);
    assert!(ctl(&home, &["list"]).1.is_empty());
    assert_eq!(fs::read(dest.join("taxes.txt")).unwrap(), b"HELLO");
}

/// Exercise the real OS lock and durable recovery. The child owns only
/// generated test data and is deliberately stopped halfway through a file.
#[test]
fn loss_of_worker_recovers_stale_lease_and_validates_partial_bytes() {
    use harbor_core::{Home, Job, Mode, Outcome, Phase, config::IoProfile};
    use std::{
        thread,
        time::{Duration, Instant},
    };
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join("state");
    let home = Home::open(&state).unwrap();
    let source = root.path().join("source");
    let destination = root.path().join("destination");
    fs::create_dir(&source).unwrap();
    fs::create_dir(&destination).unwrap();
    let mut j = Job {
        source: source.display().to_string(),
        destination: destination.display().to_string(),
        name: "Interruption".to_owned(),
        ..Default::default()
    };
    j.options.execution.prevent_reboot = false;
    j.options.execution.prevent_sleep = false;
    j.options.safety.preserve_newer = false;
    j.options.transfer.resume_min_mib = 0;
    j.options.transfer.limit_kib_s = 256;
    j.options.transfer.buffer_kib = 64;
    j.options.destination_device.profile = IoProfile::Custom;
    home.save_job(j.clone()).unwrap();
    let bytes = vec![211; 2 * 1024 * 1024];
    fs::write(source.join("image"), &bytes).unwrap();
    fs::write(destination.join("image"), "previous").unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_harborctl"))
        .arg("--home")
        .arg(&state)
        .args(["run", &j.name])
        .spawn()
        .unwrap();
    let start = Instant::now();
    let mut copying = false;
    while start.elapsed() < Duration::from_secs(16) && child.try_wait().unwrap().is_none() {
        let active = home.active().unwrap();
        if active
            .first()
            .is_some_and(|a| a.progress.phase == Phase::Copy && a.progress.bytes > 65536)
        {
            copying = true;
            break;
        }
        thread::sleep(Duration::from_millis(40));
    }
    if child.try_wait().unwrap().is_none() {
        child.kill().unwrap();
    }
    let status = child.wait().unwrap();
    assert!(copying && !status.success());
    assert_eq!(fs::read(destination.join("image")).unwrap(), b"previous");
    assert!(home.active().unwrap().is_empty());
    assert_eq!(
        home.history(None, 1, 0).unwrap()[0].outcome,
        Outcome::Interrupted
    );
    j.options.transfer.limit_kib_s = 0;
    home.save_job(j.clone()).unwrap();
    assert!(ctl(&state, &["run", &j.name]).0);
    let report = &home.history(None, 1, 0).unwrap()[0];
    assert!(report.mode == Mode::Backup && report.successful() && report.stats.resumed > 0);
    assert_eq!(fs::read(destination.join("image")).unwrap(), bytes);
    fs::rename(&source, root.path().join("offline")).unwrap();
    assert!(ctl(&state, &["audit", &j.name]).0);
    fs::write(destination.join("image"), "damaged").unwrap();
    assert!(!ctl(&state, &["audit", &j.name]).0);
}
