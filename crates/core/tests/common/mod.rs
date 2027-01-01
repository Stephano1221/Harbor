#![allow(dead_code)]
use harbor_core::*;
use std::{
    fs,
    path::{Path, PathBuf},
};

pub struct Sandbox {
    pub home: Home,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub job: Job,
    // Close cached SQLite handles before Windows removes the test folder.
    pub root: tempfile::TempDir,
}

impl Sandbox {
    pub fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let home = Home::open(root.path().join("state")).unwrap();
        let source = root.path().join("source");
        let destination = root.path().join("destination");
        fs::create_dir(&source).unwrap();
        let mut job = Job {
            source: source.to_str().unwrap().into(),
            destination: destination.to_str().unwrap().into(),
            name: "Photos & records".into(),
            ..Default::default()
        };
        job.options.transfer.retries = 0;
        job.options.execution.prevent_reboot = false;
        job.options.execution.prevent_sleep = false;
        job.options.scan.threads = 2;
        job.options.safety.preserve_newer = false;
        Self {
            root,
            home,
            source,
            destination,
            job,
        }
    }

    pub fn put(&self, name: &str, data: impl AsRef<[u8]>) {
        write(&self.source.join(name), data);
    }
    pub fn seed(&self, name: &str, data: impl AsRef<[u8]>) {
        write(&self.destination.join(name), data);
    }
    pub fn get(&self, name: &str) -> Vec<u8> {
        fs::read(self.destination.join(name)).unwrap()
    }
    pub fn run(&self, mode: Mode) -> Report {
        self.home.run(&self.job, mode, Control::default()).unwrap()
    }
    pub fn ok(&self, mode: Mode) -> Report {
        let r = self.run(mode);
        assert!(
            r.successful(),
            "{r:?} {:#?}",
            self.home.events(r.id, None, 40, 0).unwrap()
        );
        r
    }
    pub fn backup(&self) -> Report {
        self.ok(Mode::Backup)
    }
    pub fn plan(&self) -> Vec<Step> {
        self.home.plan_page(self.job.id, 100, 0).unwrap()
    }
}

pub fn write(path: &Path, data: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}
