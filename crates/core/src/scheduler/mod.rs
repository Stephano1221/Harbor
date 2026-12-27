//! One scheduler per state directory, shared by the GUI, console daemon and
//! Windows service. Additional instances stand by and take over on exit.
mod monitor;
mod timing;

use self::{
    monitor::Monitor,
    timing::{Clock, Triggers, allowed},
};
use crate::{Busy, Config, Control, Home, Job, Mode, Outcome, Report, Uuid, config::Trigger};
use anyhow::{Context, Result};
use chrono::{Local, Utc};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded, unbounded};
use harbor_platform as os;
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::TryLockError,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerStatus {
    pub leader: bool,
    pub message: String,
    pub jobs: Vec<WatchStatus>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchStatus {
    pub job: Uuid,
    pub connected: Option<bool>,
    pub watching: bool,
    pub pending: bool,
    pub message: String,
}

pub struct Scheduler {
    status: Arc<RwLock<SchedulerStatus>>,
    stop: Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Scheduler {
    pub fn start(home: Home) -> Result<Self> {
        let (stop, rx) = bounded(1);
        let status = Arc::new(RwLock::new(SchedulerStatus::default()));
        let observer = status.clone();
        let worker = thread::Builder::new()
            .name("harbor-scheduler".into())
            .spawn(move || {
                loop {
                    let message = match supervise(&home, &rx, &observer) {
                        Ok(()) => break,
                        Err(e) if e.is::<Busy>() => "Another scheduler is active".into(),
                        Err(e) => format!("Scheduler stopped: {e:#}"),
                    };
                    *observer.write() = SchedulerStatus {
                        message,
                        ..Default::default()
                    };
                    if !matches!(
                        rx.recv_timeout(Duration::from_secs(2)),
                        Err(RecvTimeoutError::Timeout)
                    ) {
                        break;
                    }
                }
            })?;
        Ok(Self {
            status,
            stop,
            worker: Some(worker),
        })
    }

    pub fn status(&self) -> SchedulerStatus {
        self.status.read().clone()
    }
    pub fn shutdown(mut self) {
        let _ = self.stop.try_send(());
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}
impl Drop for Scheduler {
    fn drop(&mut self) {
        let _ = self.stop.try_send(());
    }
}

struct Pending {
    since: i64,
    reason: &'static str,
}

struct Slot {
    job: Job,
    trigger: Triggers,
    monitor: Monitor,
    pending: Option<Pending>,
    status: String,
}

impl Slot {
    fn new(home: &Home, job: Job) -> Result<Self> {
        let clock: Clock = home.trigger(job.id)?;
        // Changes while Harbor was closed generated no events. Always seed a
        // fresh real-time watcher with a scan, including after a config edit.
        let schedule = &job.options.schedule;
        let startup = schedule.run_at_start
            || schedule.trigger == Trigger::Realtime
            || clock.in_flight
            || (clock.last_start.is_some() && clock.last_start > clock.last_finish);
        Ok(Self {
            job,
            trigger: Triggers {
                clock,
                startup,
                ..Default::default()
            },
            monitor: Monitor::default(),
            pending: None,
            status: String::new(),
        })
    }
    fn state(&self) -> WatchStatus {
        WatchStatus {
            job: self.job.id,
            connected: self.monitor.connected,
            watching: self.monitor.watching(),
            pending: self.pending.is_some(),
            message: self.status.clone(),
        }
    }
}

struct Completed {
    id: Uuid,
    result: Result<Report>,
}

struct Running {
    ctl: Control,
    queue: String,
    handle: thread::JoinHandle<()>,
}

struct Dispatcher<'a> {
    home: &'a Home,
    slots: HashMap<Uuid, Slot>,
    running: HashMap<Uuid, Running>,
    tx: Sender<Completed>,
    rx: Receiver<Completed>,
    start: Instant,
    resumed: Option<Instant>,
    sleep: Duration,
}

impl Drop for Dispatcher<'_> {
    fn drop(&mut self) {
        for run in self.running.values() {
            run.ctl.cancel();
        }
        for (_, run) in self.running.drain() {
            let _ = run.handle.join();
        }
    }
}

fn supervise(home: &Home, stop: &Receiver<()>, observer: &RwLock<SchedulerStatus>) -> Result<()> {
    let lock = home.lock_file("scheduler")?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Err(Busy("Scheduler is running".into()).into()),
        Err(TryLockError::Error(e)) => return Err(e.into()),
    }
    let (tx, rx) = unbounded();
    let mut dispatcher = Dispatcher {
        home,
        slots: HashMap::new(),
        running: HashMap::new(),
        tx,
        rx,
        start: Instant::now(),
        resumed: None,
        sleep: os::system_times().1,
    };
    loop {
        let delay = match home.load().and_then(|cfg| {
            dispatcher
                .tick(&cfg, observer)
                .map(|_| cfg.preferences.tick_secs)
        }) {
            Ok(seconds) => seconds,
            Err(e) => {
                observer.write().message = format!("Scheduler error: {e:#}");
                2
            }
        };
        if !matches!(
            stop.recv_timeout(Duration::from_secs(delay)),
            Err(RecvTimeoutError::Timeout)
        ) {
            break;
        }
    }
    Ok(())
}

impl Dispatcher<'_> {
    fn receive(&mut self, now: i64) -> Result<()> {
        while let Ok(done) = self.rx.try_recv() {
            if let Some(r) = self.running.remove(&done.id) {
                let _ = r.handle.join();
            }
            if let Some(slot) = self.slots.get_mut(&done.id) {
                if let Err(e) = &done.result
                    && e.is::<Busy>()
                {
                    slot.pending = Some(Pending {
                        since: now,
                        reason: "Waiting for queue",
                    });
                    continue;
                }
                let failed = match done.result {
                    Ok(r) => r.outcome == Outcome::Failed || r.outcome == Outcome::Interrupted,
                    Err(e) => {
                        slot.status = format!("Run error: {e:#}");
                        true
                    }
                };
                slot.trigger.finish(&slot.job.options.schedule, now, failed);
                self.home.save_trigger(done.id, &slot.trigger.clock)?;
            }
        }
        Ok(())
    }

    fn tick(&mut self, cfg: &Config, observer: &RwLock<SchedulerStatus>) -> Result<()> {
        let wall = Local::now();
        let now = wall.timestamp();
        let p = &cfg.preferences;
        self.receive(now)?;
        let (boot, sleep) = os::system_times();
        if sleep.saturating_sub(self.sleep) > Duration::from_secs(1) {
            self.resumed = Some(Instant::now());
        }
        self.sleep = sleep;
        let mut ready = Vec::new();
        let mut present = HashSet::new();
        for job in &cfg.jobs {
            let s = &job.options.schedule;
            if !job.enabled || s.trigger == Trigger::Manual {
                continue;
            }
            let id = job.id;
            present.insert(id);
            if self.slots.get(&id).is_none_or(|slot| slot.job != *job)
                && !self.running.contains_key(&id)
            {
                self.slots.insert(id, Slot::new(self.home, job.clone())?);
            }
            let Some(slot) = self.slots.get_mut(&id) else {
                continue;
            };
            if slot.monitor.tick(self.home, job, now, p.probe_secs)?
                && (matches!(s.trigger, Trigger::Connect | Trigger::Realtime) || s.on_reconnect)
            {
                slot.trigger.connected = true;
            }
            if let Some(c) = slot.monitor.changes() {
                let change = slot.trigger.change.get_or_insert(c);
                change.latest = change.latest.max(c.latest);
            }
            if self.running.contains_key(&id) {
                slot.status = "Running".into();
                continue;
            }
            if slot.pending.is_none()
                && let Some(reason) = slot.trigger.due(s, wall)
            {
                slot.pending = Some(Pending { since: now, reason });
            }
            slot.status = if p.paused {
                "Scheduling paused".into()
            } else if slot.monitor.connected == Some(false) {
                slot.monitor.message.clone()
            } else if slot.monitor.connected.is_none() {
                "Checking folders".into()
            } else if !allowed(s, &wall) {
                "Outside schedule".into()
            } else if s.require_ac && os::on_battery() {
                "Waiting for AC power".into()
            } else if boot.as_secs() < s.boot_delay_secs
                || self.start.elapsed().as_secs() < s.start_delay_secs
                || self
                    .resumed
                    .is_some_and(|t| t.elapsed().as_secs() < s.resume_delay_secs)
                || slot.monitor.ready_at > now
            {
                "Waiting for startup delay".into()
            } else if let Some(waiting) = &slot.pending {
                ready.push((std::cmp::Reverse(s.priority), waiting.since, id));
                format!("Queued · {}", waiting.reason)
            } else if !slot.monitor.message.is_empty() {
                slot.monitor.message.clone()
            } else if let Some(retry) = slot.trigger.clock.retry_at {
                format!("Retry in {}s", retry.saturating_sub(now).max(0))
            } else if slot.monitor.watching() {
                "Watching for changes".into()
            } else if s.trigger == Trigger::Connect {
                "Waiting for reconnection".into()
            } else {
                "Ready".into()
            };
        }
        self.slots
            .retain(|k, _| present.contains(k) || self.running.contains_key(k));
        ready.sort_unstable();
        // The persistent admission gate also covers manual and CLI runs.
        let external = if ready.is_empty() {
            vec![]
        } else {
            self.home.active()?
        };
        let mut occupied: HashSet<_> = self.running.keys().copied().collect();
        occupied.extend(external.iter().map(|a| a.job));
        let mut queues: HashSet<String> = self.running.values().map(|r| r.queue.clone()).collect();
        for job in &cfg.jobs {
            if occupied.contains(&job.id) {
                queues.insert(job.options.schedule.queue.clone());
            }
        }
        for (_, _, id) in ready {
            if occupied.len() >= p.concurrent {
                break;
            }
            let slot = self
                .slots
                .get_mut(&id)
                .context("Queue lost a pending backup")?;
            let queue = slot.job.options.schedule.queue.clone();
            if occupied.contains(&id) || (!queue.is_empty() && queues.contains(&queue)) {
                continue;
            }
            let (home, job, tx, ctl) = (
                self.home.clone(),
                slot.job.clone(),
                self.tx.clone(),
                Control::default(),
            );
            let worker = ctl.clone();
            let handle = thread::Builder::new()
                .name("scheduled-backup".into())
                .spawn(move || {
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        home.execute(&job, Mode::Backup, worker, true)
                    }))
                    .unwrap_or_else(|_| Err(anyhow::anyhow!("Backup worker panicked")));
                    let _ = tx.send(Completed { id, result });
                })?;
            occupied.insert(id);
            queues.insert(queue.clone());
            self.running.insert(id, Running { ctl, queue, handle });
            slot.pending = None;
            slot.status = "Running".into();
            // One execution satisfies all daily slots that accrued during a
            // delay or a disconnected period, also for a startup/retry run.
            let schedule = &slot.job.options.schedule;
            if schedule.trigger == Trigger::Daily
                && let Some(latest) =
                    timing::daily(schedule, &wall, slot.trigger.clock.slot.as_deref())
            {
                slot.trigger.slot = Some(latest);
            }
            slot.trigger.launched(Utc::now().timestamp());
            self.home.save_trigger(id, &slot.trigger.clock)?;
        }
        let mut jobs: Vec<_> = self.slots.values().map(Slot::state).collect();
        jobs.sort_by_key(|slot| slot.job);
        *observer.write() = SchedulerStatus {
            leader: true,
            message: if p.paused {
                "Scheduling paused".into()
            } else {
                "Scheduler active".into()
            },
            jobs,
        };
        Ok(())
    }
}
