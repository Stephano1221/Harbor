use super::timing::Change;
use crate::{Home, Job, config::Trigger, paths};
use anyhow::{Result, ensure};
use chrono::{Local, Utc};
use crossbeam_channel::{Receiver, TryRecvError, bounded};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use parking_lot::Mutex;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};

/// The same drive letter and folder name can identify a different tree
/// between probes, even if there was no probe during the offline interval.
#[derive(Clone)]
struct Folder {
    path: PathBuf,
    identity: Option<String>,
}

impl Folder {
    fn observe(path: PathBuf) -> Self {
        // Redirectors do not always provide stable IDs. A changed UNC path
        // is still significant. Avoid probing storage properties over SMB.
        let identity = if paths::folded(&path).starts_with("//") {
            None
        } else {
            paths::directory_id(&path)
        };
        Self { path, identity }
    }

    fn changed(&self, other: &Self) -> bool {
        self.path != other.path
            || matches!((&self.identity, &other.identity), (Some(a), Some(b)) if a != b)
    }
}

#[derive(Default)]
struct Events {
    change: Option<Change>,
    broken: bool,
}

struct Watch {
    _handle: RecommendedWatcher,
    events: Arc<Mutex<Events>>,
    source: Folder,
}

fn attach(source: &Folder, home: &Path) -> Result<Watch> {
    let events = Arc::new(Mutex::new(Events::default()));
    let pending = events.clone();
    let ignore = home.to_owned();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if let Ok(e) = &event {
            if matches!(e.kind, EventKind::Access(_)) {
                return;
            }
            if !e.paths.is_empty() && e.paths.iter().all(|p| paths::within(p, &ignore)) {
                return;
            }
        }
        // An overflow requests a complete scan. After a failed watch also
        // reacquire the OS handle instead of assuming that it remains live.
        let at = Utc::now().timestamp();
        let mut batch = pending.lock();
        batch.broken |= event.is_err();
        batch
            .change
            .get_or_insert(Change {
                first: at,
                latest: at,
            })
            .latest = at;
    })?;
    watcher.watch(&source.path, RecursiveMode::Recursive)?;
    Ok(Watch {
        _handle: watcher,
        events,
        source: source.clone(),
    })
}

struct Probe {
    source: Folder,
    destination: Folder,
    watch: Option<Result<Watch>>,
}

fn probe(job: &Job, home: &Path, watching: Option<Folder>) -> Result<Probe> {
    let now = Local::now();
    let o = &job.options;
    let src = paths::endpoint(&job.source, &o.source_device, job, now)?;
    let dst = paths::endpoint(&job.destination, &o.destination_device, job, now)?;
    ensure!(src.is_dir(), "Source is offline");
    ensure!(
        !o.safety.require_destination || dst.is_dir(),
        "Waiting for destination"
    );
    let source = Folder::observe(src.canonicalize()?);
    let destination = Folder::observe(paths::canonical(&dst)?);
    // Installing the watcher can itself involve network I/O. Do it on this
    // same per-job worker so it cannot stall the other scheduling queues.
    let watch = (o.schedule.trigger == Trigger::Realtime
        && watching.as_ref().is_none_or(|old| source.changed(old)))
    .then(|| attach(&source, home));
    // A tampered canary is a failed run, not an offline device. Let normal
    // admission create a report and send alerts.
    Ok(Probe {
        source,
        destination,
        watch,
    })
}

#[derive(Default)]
pub(super) struct Monitor {
    pub connected: Option<bool>,
    pub message: String,
    pub ready_at: i64,
    next_probe: i64,
    in_flight: Option<Receiver<Result<Probe>>>,
    endpoints: Option<(Folder, Folder)>,
    watcher: Option<Watch>,
}

impl Monitor {
    pub fn changes(&mut self) -> Option<Change> {
        let events = std::mem::take(&mut *self.watcher.as_ref()?.events.lock());
        if events.broken {
            self.watcher = None;
            self.next_probe = 0;
            self.message = "Change monitor interrupted. Reconnecting".into();
        }
        events.change
    }

    pub fn watching(&self) -> bool {
        self.watcher.is_some()
    }

    /// At most one outstanding probe per job, even when a share is offline.
    pub fn tick(&mut self, home: &Home, job: &Job, now: i64, period: u64) -> Result<bool> {
        if self.in_flight.is_none() && now >= self.next_probe {
            let (tx, rx) = bounded(1);
            let job = job.clone();
            let home = home.path().to_owned();
            let watching = self.watcher.as_ref().map(|w| w.source.clone());
            thread::Builder::new()
                .name("endpoint-probe".into())
                .spawn(move || {
                    let _ = tx.send(probe(&job, &home, watching));
                })?;
            self.in_flight = Some(rx);
        }
        let Some(rx) = &self.in_flight else {
            return Ok(false);
        };
        let result = match rx.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return Ok(false),
            Err(TryRecvError::Disconnected) => Err(anyhow::anyhow!("Endpoint probe stopped")),
        };
        self.in_flight = None;
        self.next_probe = now + period as i64;
        let previous = self.connected.replace(result.is_ok());
        self.message.clear();
        let info = match result {
            Err(e) => {
                self.watcher = None;
                self.message = format!("{e:#}");
                return Ok(false);
            }
            Ok(probe) => probe,
        };
        let mut reconnected = previous == Some(false)
            || self.endpoints.as_ref().is_some_and(|(src, dst)| {
                info.source.changed(src) || info.destination.changed(dst)
            });
        self.endpoints = Some((info.source, info.destination));
        if let Some(result) = info.watch {
            self.watcher = match result {
                Ok(w) => {
                    // Reconcile changes made during a monitoring gap.
                    reconnected |= previous == Some(true) && self.watcher.is_none();
                    Some(w)
                }
                Err(e) => {
                    self.message = format!("Polling only. Watch failed: {e:#}");
                    None
                }
            };
        }
        if reconnected {
            self.ready_at = now + job.options.schedule.settle_secs as i64;
        }
        Ok(reconnected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacement_between_probes_invalidates_the_watched_folder() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("folder");
        let absent = Folder::observe(path.clone());
        std::fs::create_dir(&path).unwrap();
        let initial = Folder::observe(path.clone());
        // Normal creation of a new destination must not start a second run.
        assert!(!absent.changed(&initial));
        std::fs::write(path.join("entry"), b"one").unwrap();
        assert!(!initial.changed(&Folder::observe(path.clone())));
        std::fs::rename(&path, temp.path().join("first")).unwrap();
        std::fs::create_dir(&path).unwrap();
        let replacement = Folder::observe(path);
        if initial.identity.is_some() {
            assert!(initial.changed(&replacement));
        }
        assert!(initial.changed(&Folder::observe(temp.path().to_owned())));
    }
}
