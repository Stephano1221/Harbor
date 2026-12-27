use harbor_platform::*;
use std::fs;

#[test]
fn atomic_new_and_replace() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("first");
    let b = root.path().join("second");
    fs::write(&a, b"new").unwrap();
    fs::write(&b, b"old").unwrap();
    assert!(publish(&a, &b, false).is_err());
    assert_eq!(fs::read(&b).unwrap(), b"old");
    publish(&a, &b, true).unwrap();
    assert_eq!(fs::read(&b).unwrap(), b"new");
    assert!(!a.exists());
}

#[test]
fn identity_attributes_and_volume() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("résumé📁.txt");
    fs::write(&f, b"hello").unwrap();
    let id = identity(&f);
    let disk = volume(&f).unwrap();
    assert_eq!(resolve_volume(&f, &disk.serial, false).unwrap(), f);
    assert!(resolve_volume(&f, "not-a-serial", false).is_err());
    assert!(!disk.serial.is_empty());
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(&f, b"world").unwrap();
    if id.is_some() {
        assert_ne!(identity(&f), id);
    }
    assert_eq!(link_count(&fs::File::open(&f).unwrap()).unwrap(), 1);
    set_attributes(&f, 1).unwrap();
    assert!(f.metadata().unwrap().permissions().readonly());
    set_attributes(&f, 0).unwrap();
}

#[cfg(windows)]
#[test]
fn stream_enumeration_and_times() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("first");
    let b = dir.path().join("second");
    fs::write(&a, b"A").unwrap();
    fs::write(&b, b"B").unwrap();
    if volume(&a).unwrap().filesystem == "NTFS" {
        fs::write(dir.path().join("first:zone"), b"metadata").unwrap();
        assert_eq!(
            stream_names(&a).unwrap(),
            vec![std::ffi::OsString::from(":zone:$DATA")]
        );
        copy_metadata(
            &a,
            &b,
            MetadataOptions {
                modified: true,
                created: true,
                permissions: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            a.metadata().unwrap().modified().unwrap(),
            b.metadata().unwrap().modified().unwrap()
        );
    }
    assert!(system_times().0.as_secs() > 0);
}
