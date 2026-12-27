//! Configuration exchange for front ends. Importing a portable job as an
//! editor draft intentionally does not claim its existing job ID or run it.
use super::{Config, Job, Preferences};
use crate::{Home, Uuid, paths};
use anyhow::{Context, Result, ensure};
use std::{fs, io::Write, path::Path};
use tempfile::NamedTempFile;

impl Job {
    /// Read a trusted standalone job, keeping its identity for CLI migration.
    pub fn from_file(path: &Path) -> Result<Self> {
        let job: Self = toml::from_str(&fs::read_to_string(path)?)?;
        job.validate()?;
        Ok(job)
    }
}

impl Config {
    /// Accept the output of either export. A file picker can then present a
    /// single-job editor or a list to choose from. No profile is mutated.
    pub fn import_drafts(path: &Path) -> Result<Vec<Job>> {
        let text = fs::read_to_string(path)
            .with_context(|| format!("Open backup settings {}", path.display()))?;
        let table = toml::from_str::<toml::Table>(&text)?;
        let mut jobs = if table.contains_key("format") {
            let profile: Config = table.try_into()?;
            profile.validate()?;
            profile.jobs
        } else {
            let job: Job = table.try_into()?;
            job.validate()?;
            vec![job]
        };
        ensure!(!jobs.is_empty(), "This profile contains no backup jobs");
        for job in &mut jobs {
            job.id = Uuid::new_v4();
            job.enabled = false;
        }
        Ok(jobs)
    }
}

impl Home {
    /// Export a consistent configuration snapshot. A selected job is the
    /// same standalone TOML document accepted by the CLI and desktop.
    pub fn export_config(&self, path: &Path, selected: Option<Uuid>) -> Result<()> {
        let config = self.load()?;
        let contents = match selected {
            None => toml::to_string_pretty(&config)?,
            Some(id) => {
                let job = config
                    .jobs
                    .iter()
                    .find(|j| j.id == id)
                    .context("This job was removed before export")?;
                toml::to_string_pretty(job)?
            }
        };
        let parent = path.parent().context("Choose a file name")?;
        let folder = if parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            parent
        };
        let folder = folder
            .canonicalize()
            .context("Select an existing export folder")?;
        let out = folder.join(path.file_name().context("Choose a file name")?);
        ensure!(
            !paths::within(&out, self.path()) && !paths::is_private(&out),
            "Save the export outside Harbor's private storage"
        );
        if let Some(m) = paths::entry(&out)? {
            ensure!(
                m.is_file() && !harbor_platform::is_redirect(&m),
                "Choose a regular file"
            );
        }
        let mut tmp = NamedTempFile::new_in(folder)?;
        tmp.write_all(contents.as_bytes())?;
        tmp.as_file_mut().sync_all()?;
        tmp.persist(&out)
            .context("Publish the configuration export")?;
        Ok(())
    }

    /// The scheduler's pause switch can change independently in another
    /// process during editing. Keep its latest state while rejecting stale
    /// edits to all other preferences.
    pub fn save_preferences(
        &self,
        mut original: Preferences,
        mut draft: Preferences,
    ) -> Result<Preferences> {
        self.update(move |cfg| {
            original.paused = cfg.preferences.paused;
            draft.paused = cfg.preferences.paused;
            ensure!(
                cfg.preferences == original || cfg.preferences == draft,
                "Preferences changed elsewhere. Reset to load the latest settings before saving"
            );
            cfg.preferences = draft.clone();
            Ok(draft)
        })
    }
}
