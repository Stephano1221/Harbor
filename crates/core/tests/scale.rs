//! End-to-end trials against a separate in-memory model and normal file APIs.
//! No timing threshold is imposed, so slow, encrypted and networked workspaces
//! can use the same tests.
mod common;
use common::Sandbox;
use harbor_core::{Mode, config::Removal};
use std::{collections::BTreeMap, fs, path::Path, time::Instant};

fn actual_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    for entry in walkdir::WalkDir::new(root)
        .into_iter()
        .filter_entry(|d| d.file_name() != ".harbor-data")
    {
        let entry = entry.unwrap();
        if entry.file_type().is_file() {
            let name = entry
                .path()
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .replace('\\', "/");
            out.insert(name, fs::read(entry.path()).unwrap());
        }
    }
    out
}

#[test]
fn mirror_tracks_independent_model_across_cycles() {
    let mut s = Sandbox::new();
    let o = &mut s.job.options;
    o.plan.removal = Removal::Archive;
    o.safety.max_delete_percent = 100;
    o.plan.remove_empty_dirs = true;
    o.plan.versions_per_file = 3;
    o.scan.buffer_entries = 2;
    o.scan.exclude = vec!["*.tmp".into()];
    o.transfer.delta_min_mib = 0;
    o.transfer.block_kib = 4;
    let mut expected = BTreeMap::new();
    s.put("ignored.tmp", "do not copy");
    for i in 0..36 {
        let name = format!("group-{}/name-{i:02}", i % 4);
        let data = vec![i as u8; (i * 729) % 16384];
        s.put(&name, &data);
        expected.insert(name, data);
    }
    s.backup();
    assert_eq!(actual_tree(&s.destination), expected);
    for cycle in 0..5 {
        let old = expected.clone();
        for (i, (path, bytes)) in old.iter().enumerate() {
            let value = match (i + cycle) % 6 {
                0 => None,
                1 => Some((format!("moved-{cycle}/record-{i}"), bytes.clone())),
                2 => Some((
                    path.clone(),
                    vec![(i + cycle + 77) as u8; bytes.len() + 13123],
                )),
                3 => Some((path.clone(), bytes[..bytes.len() / 2].to_vec())),
                _ => continue,
            };
            expected.remove(path);
            fs::remove_file(s.source.join(path)).unwrap();
            if let Some((key, value)) = value {
                s.put(&key, &value);
                expected.insert(key, value);
            }
        }
        let name = format!("created-{cycle}/empty");
        s.put(&name, []);
        expected.insert(name, vec![]);
        s.ok(Mode::Preview);
        assert_eq!(actual_tree(&s.destination), old);
        s.backup();
        assert_eq!(actual_tree(&s.destination), expected);
        let total = expected.len() as u64;
        assert_eq!(s.ok(Mode::Verify).stats.verified, total);
        assert_eq!(s.ok(Mode::Audit).stats.verified, total);
        assert_eq!(s.backup().stats.completed, 0);
    }
}

#[test]
#[ignore = "opt-in high file-count trial"]
fn many_files_and_equal_length_renames() {
    let mut s = Sandbox::new();
    let count = std::env::var("HARBOR_TRIAL_FILES")
        .ok()
        .map(|text| text.parse::<usize>().unwrap())
        .unwrap_or(4096);
    assert!((256..=100_000).contains(&count));
    let o = &mut s.job.options;
    o.scan.threads = 4;
    o.scan.buffer_entries = 32;
    o.plan.removal = Removal::Archive;
    o.logging.max_events = 512;
    let name = |i: usize| format!("{:02}/record-{i:06}.dat", i % 32);
    for i in 0..count {
        s.put(&name(i), format!("sample number {i:08}"));
    }
    let phase = |label: &str, mode| {
        let start = Instant::now();
        let r = s.ok(mode);
        eprintln!(
            "{label}    {} files in {:.2} s    {} cached    {} moves    {} copied",
            r.stats.source_files,
            start.elapsed().as_secs_f64(),
            r.stats.cache_hits,
            r.stats.moves,
            r.stats.completed
        );
        r
    };
    let preview = phase("preview", Mode::Preview);
    assert_eq!(preview.stats.copies, count as u64);
    assert!(!s.destination.exists());
    let (owner, page) = s.home.latest_plan(s.job.id, 50, 125).unwrap();
    assert_eq!(owner, Some(preview.id));
    assert_eq!(page.len(), 50);
    let first = phase("initial", Mode::Backup);
    assert_eq!(first.stats.completed, count as u64);
    assert!(s.home.events(first.id, None, 1000, 0).unwrap().len() <= 512);
    assert_eq!(phase("warm-up", Mode::Backup).stats.unchanged, count as u64);
    let cached = phase("indexed", Mode::Backup);
    if harbor_platform::identity(&s.source.join(name(0))).is_some() {
        assert!(cached.stats.cache_hits >= count as u64);
    }
    for i in 0..count / 2 {
        fs::rename(s.source.join(name(i)), s.source.join(format!("rename-{i}"))).unwrap();
    }
    let moved = phase("renames", Mode::Backup);
    assert_eq!(moved.stats.moves, (count / 2) as u64);
    assert_eq!(moved.stats.transferred, 0);
    assert_eq!(phase("audit", Mode::Audit).stats.verified, count as u64);
    assert_eq!(actual_tree(&s.destination), actual_tree(&s.source));
}

#[test]
#[ignore = "opt-in 128 MiB delta and restore trial"]
fn large_delta_and_restore_match_independent_block_patterns() {
    use std::io::{Read, Seek, SeekFrom, Write};
    const MIB: usize = 1024 * 1024;
    const BLOCKS: usize = 128;
    const TAIL: usize = 173;
    const CHANGED: [usize; 4] = [0, 64, 127, BLOCKS];
    let size = |index| if index == BLOCKS { TAIL } else { MIB };
    let mut s = Sandbox::new();
    s.job.options.transfer.verify_after = true;
    let source = s.source.join("volume.bin");
    let copy = s.destination.join("volume.bin");
    let mut block = vec![0u8; MIB];
    {
        let mut file = fs::File::create_new(&source).unwrap();
        for i in 0..=BLOCKS {
            block.fill(i as u8);
            file.write_all(&block[..size(i)]).unwrap();
        }
    }
    let first = s.backup();
    assert_eq!(first.stats.transferred, (BLOCKS * MIB + TAIL) as u64);
    {
        let mut file = fs::OpenOptions::new().write(true).open(&source).unwrap();
        for i in CHANGED {
            let pos = i * MIB + size(i) - 1;
            file.seek(SeekFrom::Start(pos as u64)).unwrap();
            file.write_all(&[255]).unwrap();
        }
    }
    let update = s.backup();
    assert_eq!(update.stats.verified, 1);
    assert_eq!(update.stats.versions, 1);
    assert_eq!(update.stats.transferred, (3 * MIB + TAIL) as u64);
    assert_eq!(update.stats.reused, ((BLOCKS - 3) * MIB) as u64);
    assert_eq!(s.ok(Mode::Audit).stats.verified, 1);
    let version = s.home.versions(&s.job, "", 1, 0).unwrap().remove(0);
    let restore_dir = s.root.path().join("recovered");
    fs::create_dir(&restore_dir).unwrap();
    let recovered = s.home.restore(&s.job, &version.key, &restore_dir).unwrap();
    let mut actual = vec![0u8; MIB];
    for (path, modified) in [(copy, true), (recovered, false)] {
        let mut file = fs::File::open(path).unwrap();
        for i in 0..=BLOCKS {
            block.fill(i as u8);
            if modified && CHANGED.contains(&i) {
                block[size(i) - 1] = 255;
            }
            let n = size(i);
            file.read_exact(&mut actual[..n]).unwrap();
            assert!(
                actual[..n] == block[..n],
                "Wrong block {i}, modified={modified}"
            );
        }
        assert_eq!(file.read(&mut [0u8]).unwrap(), 0);
    }
}
