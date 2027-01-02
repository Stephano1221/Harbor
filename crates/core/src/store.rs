use crate::{Config, Job};
use anyhow::{Context, Result, ensure};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

#[derive(Debug, Clone)]
pub struct Home {
    path: PathBuf,
    pub(crate) history_pool: crate::ledger::Pool,
}

impl PartialEq for Home {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}
impl Eq for Home {}

impl Home {
    /// A path override makes a folder portable and isolates integration tests.
    pub fn open(dir: impl AsRef<Path>) -> Result<Self> {
        let path = dir.as_ref();
        ensure!(!path.as_os_str().is_empty(), "Specify a state directory");
        fs::create_dir_all(path)
            .with_context(|| format!("Open Harbor data folder {}", path.display()))?;
        let home = Self {
            path: path.canonicalize()?,
            history_pool: Default::default(),
        };
        if !home.config_path().try_exists()? {
            home.update(|_| Ok(()))?;
        }
        Ok(home)
    }

    pub fn discover() -> Result<Self> {
        if let Some(dir) = env::var_os("HARBOR_HOME") {
            return Self::open(dir);
        }
        if let Some(parent) = env::current_exe()?.parent() {
            let folder = parent.join("HarborData");
            if folder.join("config.toml").is_file() {
                return Self::open(folder);
            }
        }
        let app_dir = env::var_os("LOCALAPPDATA")
            .or_else(|| env::var_os("XDG_STATE_HOME"))
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
            .context("Set HARBOR_HOME to a private writable directory")?;
        Self::open(app_dir.join("Harbor"))
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn config_path(&self) -> PathBuf {
        self.path.join("config.toml")
    }

    pub(crate) fn lock_file(&self, name: &str) -> Result<File> {
        let dir = self.path.join("locks");
        fs::create_dir_all(&dir)?;
        Ok(OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(dir.join(format!("{name}.lock")))?)
    }

    pub fn load(&self) -> Result<Config> {
        let p = self.config_path();
        let text = fs::read_to_string(&p).with_context(|| format!("Read {}", p.display()))?;
        let config: Config =
            toml::from_str(&text).with_context(|| format!("Invalid TOML in {}", p.display()))?;
        config.validate()?;
        Ok(config)
    }

    /// Serialize read-modify-write across the app, service and CLI. The lock
    /// is on a stable sidecar because the data file itself is replaced.
    pub fn update<T>(&self, edit: impl FnOnce(&mut Config) -> Result<T>) -> Result<T> {
        let lock = self.lock_file("config")?;
        lock.lock()?;
        let mut config = if self.config_path().try_exists()? {
            self.load()?
        } else {
            Config::default()
        };
        let previous: Vec<_> = config.jobs.iter().map(|job| job.id).collect();
        let value = edit(&mut config)?;
        config.validate()?;
        // Hold each removed job's run lock through the commit and index cleanup.
        let mut removed = Vec::new();
        for id in previous {
            if !config.jobs.iter().any(|job| job.id == id) {
                let guard = self.lock_file(&id.to_string())?;
                guard
                    .try_lock()
                    .context("Stop the backup before removing it")?;
                removed.push((id, guard));
            }
        }
        let mut temp = NamedTempFile::new_in(&self.path)?;
        temp.write_all(toml::to_string_pretty(&config)?.as_bytes())?;
        temp.as_file_mut().sync_all()?;
        temp.persist(self.config_path())
            .context("Commit configuration")?;
        // A failed configuration write must leave the verification baseline intact.
        for (id, _) in &removed {
            self.remove_index(*id)
                .with_context(|| format!("Job {id} removed but index cleanup failed"))?;
        }
        Ok(value)
    }

    /// Commit an editor draft without overwriting concurrent changes from a
    /// second window, service console or the CLI.
    pub fn save_draft(&self, original: Option<Job>, job: Job) -> Result<()> {
        self.update(move |config| {
            let existing = config.jobs.iter_mut().find(|j| j.id == job.id);
            ensure!(
                existing.as_deref() == original.as_ref(),
                "This job changed while open. Reopen it before saving"
            );
            if let Some(old) = existing {
                *old = job;
            } else {
                config.jobs.push(job);
            }
            Ok(())
        })
    }

    pub fn save_job(&self, job: Job) -> Result<()> {
        self.update(move |cfg| {
            if let Some(old) = cfg.jobs.iter_mut().find(|j| j.id == job.id) {
                *old = job;
            } else {
                cfg.jobs.push(job);
            }
            Ok(())
        })
    }
}
