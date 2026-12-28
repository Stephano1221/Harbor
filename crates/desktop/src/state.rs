//! Presentation state only. Commands and expensive queries are dispatched
//! to blocking workers, so the UI remains responsive while paths are offline.
use dioxus::{core::spawn_forever, prelude::*};
use harbor_core::*;
use std::{collections::HashMap, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Backups,
    Detail(Uuid),
    Activity,
    Preferences,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    None,
    Editor(Box<Job>, bool),
    ChooseJob(Vec<Job>),
    Log(Box<Report>),
    Forget(Box<Job>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuitState {
    Running,
    Confirm,
    Closing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreferenceSave {
    Idle,
    Saving,
    ClosePending,
}

#[derive(Clone, PartialEq, Default)]
pub struct Model {
    pub config: Config,
    pub history: Vec<Report>,
    pub active: Vec<Active>,
    pub latest: HashMap<Uuid, Report>,
    pub verification: HashMap<Uuid, Report>,
    pub audits: HashMap<Uuid, Report>,
    pub ready: bool,
}

impl Model {
    // The native window can close before the first background history
    // refresh. Seed its policy from the saved config, never a form draft.
    pub fn startup(home: &Home) -> Self {
        let mut model = Self::default();
        match home.load() {
            Ok(config) => model.config = config,
            // The regular refresh reports the read error. Don't hide a
            // desktop whose persisted close policy could not be loaded.
            Err(_) => model.config.preferences.close_to_tray = false,
        }
        model
    }

    fn load(home: &Home) -> anyhow::Result<Self> {
        let config = home.load()?;
        let active = home.active()?;
        let history = home.history(None, 1, 0)?;
        let mut latest = HashMap::new();
        let mut verification = HashMap::new();
        let mut audits = HashMap::new();
        for r in home.latest_results(&config.jobs)? {
            if r.mode == Mode::Backup {
                latest.insert(r.job, r);
            } else if r.mode == Mode::Audit {
                audits.insert(r.job, r);
            } else {
                verification.insert(r.job, r);
            }
        }
        Ok(Self {
            config,
            active,
            history,
            latest,
            verification,
            audits,
            ready: true,
        })
    }
    pub fn verify_issue(&self, id: Uuid) -> Option<&Report> {
        self.verification
            .get(&id)
            .into_iter()
            .chain(self.audits.get(&id))
            .filter(|v| {
                v.outcome != Outcome::Success
                    && self.latest.get(&id).is_none_or(|b| b.started < v.started)
            })
            .max_by_key(|v| v.started)
    }
    pub fn health(&self, id: Uuid) -> Option<&Report> {
        self.verify_issue(id).or_else(|| self.latest.get(&id))
    }
    pub fn job(&self, id: Uuid) -> Option<&Job> {
        self.config.jobs.iter().find(|j| j.id == id)
    }
    pub fn active(&self, id: Uuid) -> Option<&Active> {
        self.active.iter().find(|r| r.job == id)
    }
}

#[derive(Clone, PartialEq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
    pub id: Uuid,
    pub report: Option<Report>,
}
#[derive(Clone, Copy)]
pub struct Ui {
    pub home: Signal<Home>,
    pub model: Signal<Model>,
    pub page: Signal<Page>,
    pub dialog: Signal<Dialog>,
    pub quit_state: Signal<QuitState>,
    pub preference_save: Signal<PreferenceSave>,
    pub scheduler: Signal<SchedulerStatus>,
    pub notice: Signal<Option<Notice>>,
    pub pending: Signal<Vec<Uuid>>,
    pub fault: Signal<Option<String>>,
    revision: Signal<u64>,
}

pub fn use_ui(home: Home) -> Ui {
    let model = use_signal(consume_context::<Model>);
    let ui = Ui {
        home: use_signal(|| home),
        model,
        page: use_signal(|| Page::Backups),
        dialog: use_signal(|| Dialog::None),
        quit_state: use_signal(|| QuitState::Running),
        preference_save: use_signal(|| PreferenceSave::Idle),
        scheduler: use_signal(SchedulerStatus::default),
        notice: use_signal(|| None),
        pending: use_signal(Vec::new),
        fault: use_signal(|| None),
        revision: use_signal(|| 0),
    };
    use_context_provider(|| ui);
    ui
}

pub async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{e:#}"))
}

impl Ui {
    pub fn data(self) -> Home {
        self.home.peek().clone()
    }

    pub async fn refresh(mut self) {
        let home = self.data();
        let revision = *self.revision.peek() + 1;
        self.revision.set(revision);
        match blocking(move || Model::load(&home)).await {
            Ok(m) if *self.revision.peek() == revision => {
                if *self.model.peek() != m {
                    self.model.set(m);
                }
                if self.fault.peek().is_some() {
                    self.fault.set(None);
                }
            }
            Err(e)
                if *self.revision.peek() == revision && self.fault.peek().as_ref() != Some(&e) =>
            {
                self.fault.set(Some(e))
            }
            _ => {}
        }
    }

    /// The write has already committed. Apply it before the next poll and
    /// discard any older, still-running refresh that read stale preferences.
    pub fn preferences_saved(mut self, saved: Preferences) {
        *self.revision.write() += 1;
        self.model.write().config.preferences = saved;
    }

    /// If X follows Save immediately, defer the decision until the actual
    /// write completes. A failed write must leave the error visible.
    pub fn hide_on_close(mut self, tray_available: bool) -> bool {
        if !tray_available || *self.quit_state.peek() == QuitState::Closing {
            return false;
        }
        if *self.preference_save.peek() != PreferenceSave::Idle {
            self.preference_save.set(PreferenceSave::ClosePending);
            return true;
        }
        self.model.peek().config.preferences.close_to_tray
    }

    pub fn show(mut self) {
        if *self.preference_save.peek() == PreferenceSave::ClosePending {
            self.preference_save.set(PreferenceSave::Saving);
        }
        crate::shell::show();
    }

    pub fn go(mut self, page: Page) {
        self.page.set(page);
    }
    pub fn close(mut self) {
        self.dialog.set(Dialog::None);
    }
    pub fn escape(self) {
        let state = *self.quit_state.peek();
        match state {
            QuitState::Confirm => self.stay_open(),
            QuitState::Running => self.close(),
            QuitState::Closing => {}
        }
    }
    pub fn new_job(mut self) {
        if *self.quit_state.peek() != QuitState::Running
            || !matches!(*self.dialog.peek(), Dialog::None)
        {
            return;
        }
        let mut job = Job::default();
        job.options.schedule.trigger = config::Trigger::Realtime;
        self.dialog.set(Dialog::Editor(Box::new(job), false));
    }
    pub fn edit(mut self, id: Uuid) {
        if let Some(j) = self.model.peek().job(id).cloned() {
            self.dialog.set(Dialog::Editor(Box::new(j), false));
        }
    }
    pub fn log(mut self, report: Report) {
        let same_report = self
            .notice
            .peek()
            .as_ref()
            .and_then(|notice| notice.report.as_ref())
            .is_some_and(|logged| logged.id == report.id);
        if same_report {
            self.notice.set(None);
        }
        self.dialog.set(Dialog::Log(Box::new(report)));
    }
    pub fn busy(self, id: Uuid) -> bool {
        self.pending.read().contains(&id) || self.model.read().active(id).is_some()
    }
    pub fn notify(mut self, text: impl Into<String>, error: bool, report: Option<Report>) {
        let id = Uuid::new_v4();
        self.notice.set(Some(Notice {
            text: text.into(),
            error,
            id,
            report,
        }));
        if !error {
            spawn_forever(async move {
                tokio::time::sleep(Duration::from_secs(6)).await;
                if self.notice.peek().as_ref().is_some_and(|n| n.id == id) {
                    self.notice.set(None);
                }
            });
        }
    }

    pub fn start(mut self, job: Job, mode: Mode) {
        if self.busy(job.id) {
            return;
        }
        let (home, id) = (self.data(), job.id);
        self.pending.write().push(id);
        spawn_forever(async move {
            let result = blocking(move || home.run(&job, mode, Control::default())).await;
            self.refresh().await;
            self.pending.write().retain(|v| *v != id);
            match result {
                Ok(r) => self.notify(
                    format!("{} · {}", r.name, r.message),
                    !r.successful(),
                    Some(r),
                ),
                Err(e) => self.notify(e, true, None),
            }
        });
    }

    pub fn change(
        self,
        edit: impl FnOnce(&mut Config) -> anyhow::Result<()> + Send + 'static,
        success: &'static str,
    ) {
        let home = self.data();
        spawn_forever(async move {
            match blocking(move || home.update(edit)).await {
                Ok(()) => {
                    self.refresh().await;
                    self.notify(success, false, None);
                }
                Err(e) => self.notify(e, true, None),
            }
        });
    }

    pub fn toggle_scheduling(self) {
        self.change(
            |c| {
                c.preferences.paused = !c.preferences.paused;
                Ok(())
            },
            "Schedule updated",
        );
    }
    pub fn request(self, id: Uuid, cmd: Request) {
        let home = self.data();
        spawn_forever(async move {
            if let Err(e) = blocking(move || home.request(id, cmd)).await {
                self.notify(e, true, None);
            }
        });
    }
    pub fn check_updates(self, prefs: Preferences, manual: bool) {
        spawn_forever(async move {
            match blocking(move || harbor_core::check_update(&prefs)).await {
                Ok(Some(r)) => self.notify(
                    format!("Harbor {} is available at {}", r.version, r.url),
                    false,
                    None,
                ),
                Ok(None) if manual => self.notify("This version is up to date", false, None),
                Err(e) => self.notify(e, true, None),
                _ => {}
            }
        });
    }

    // A job is pending before the first progress poll can see it. Keep
    // an editor mounted under the prompt so cancelling Quit preserves it.
    fn request_quit(mut self) -> QuitState {
        let mut state = self.quit_state.write();
        if *state == QuitState::Running {
            *state = if self.model.peek().active.is_empty() && self.pending.peek().is_empty() {
                QuitState::Closing
            } else {
                QuitState::Confirm
            };
        }
        *state
    }

    pub fn quit(self) {
        if self.request_quit() == QuitState::Closing {
            crate::shell::exit();
        } else {
            self.show();
        }
    }

    pub fn stay_open(mut self) {
        if *self.quit_state.peek() == QuitState::Confirm {
            self.quit_state.set(QuitState::Running);
        }
    }
    pub fn quit_now(mut self) {
        self.quit_state.set(QuitState::Closing);
        crate::shell::exit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Supply the signal owner without creating a WebView, tray or scheduler.
    fn with_ui(check: impl FnOnce(Ui)) {
        let profile = tempfile::tempdir().unwrap();
        let mut dom = VirtualDom::new(|| rsx! {});
        dom.rebuild_in_place();
        dom.in_scope(ScopeId::ROOT, || {
            let home = Home::open(profile.path()).unwrap();
            provide_context(Model::startup(&home));
            check(use_ui(home));
        });
    }

    #[test]
    fn new_backup_opens_one_fresh_draft_without_switching_pages() {
        with_ui(|ui| {
            let mut previous = None;
            for page in [
                Page::Backups,
                Page::Activity,
                Page::Preferences,
                Page::Detail(Uuid::new_v4()),
            ] {
                ui.go(page);
                ui.new_job();
                let first = ui.dialog.peek().clone();
                let Dialog::Editor(job, false) = &first else {
                    panic!("expected a new job")
                };
                assert_eq!(job.options.schedule.trigger, config::Trigger::Realtime);
                assert_ne!(previous, Some(job.id));
                previous = Some(job.id);
                ui.new_job();
                assert_eq!(*ui.dialog.peek(), first);
                assert!(ui.model.peek().config.jobs.is_empty());
                ui.escape();
                assert_eq!(*ui.dialog.peek(), Dialog::None);
                assert_eq!(*ui.page.peek(), page);
            }
        });
    }

    #[test]
    fn new_backup_respects_other_modals() {
        with_ui(|mut ui| {
            let dialog = Dialog::Forget(Box::default());
            ui.dialog.set(dialog.clone());
            ui.new_job();
            assert_eq!(*ui.dialog.peek(), dialog);
            ui.close();
            ui.pending.write().push(Uuid::new_v4());
            assert_eq!(ui.request_quit(), QuitState::Confirm);
            ui.new_job();
            assert_eq!(*ui.dialog.peek(), Dialog::None);
        });
    }

    #[test]
    fn tray_launch_is_opt_in_and_independent_of_close_behavior() {
        let profile = tempfile::tempdir().unwrap();
        let home = Home::open(profile.path()).unwrap();
        let original = Model::startup(&home).config.preferences;
        assert!(!original.start_in_tray);
        let mut draft = original.clone();
        draft.start_in_tray = true;
        draft.close_to_tray = false;
        home.save_preferences(original, draft).unwrap();
        let saved = Model::startup(&home).config.preferences;
        assert!(saved.start_in_tray);
        assert!(!saved.close_to_tray);
        std::fs::write(home.config_path(), "invalid [").unwrap();
        assert!(!Model::startup(&home).config.preferences.start_in_tray);
    }

    #[test]
    fn only_a_normal_close_with_a_tray_and_saved_consent_hides_harbor() {
        with_ui(|ui| {
            let home = ui.data();
            let original = home.load().unwrap().preferences;
            assert!(original.close_to_tray);
            let mut draft = original.clone();
            draft.close_to_tray = false;
            assert!(ui.hide_on_close(true), "an unsaved edit is just a draft");
            assert!(!ui.hide_on_close(false), "no tray to reopen the window");
            let saved = home.save_preferences(original, draft).unwrap();
            ui.preferences_saved(saved.clone());
            assert!(!ui.hide_on_close(true));
            assert!(!Model::startup(&home).config.preferences.close_to_tray);
            assert_eq!(ui.model.peek().config.preferences, saved);
            let mut draft = saved.clone();
            draft.close_to_tray = true;
            assert!(!ui.hide_on_close(true));
            ui.preferences_saved(home.save_preferences(saved, draft).unwrap());
            assert!(ui.hide_on_close(true));
            assert!(Model::startup(&home).config.preferences.close_to_tray);
            assert_eq!(ui.request_quit(), QuitState::Closing);
            assert!(!ui.hide_on_close(true));
        });
    }

    #[test]
    fn a_close_during_save_defers_the_decision_until_the_write_finishes() {
        with_ui(|mut ui| {
            ui.preference_save.set(PreferenceSave::Saving);
            assert!(ui.hide_on_close(true));
            assert_eq!(*ui.preference_save.peek(), PreferenceSave::ClosePending);
            assert!(ui.hide_on_close(true));
            assert_eq!(ui.request_quit(), QuitState::Closing);
            assert!(!ui.hide_on_close(true));
        });
    }

    #[test]
    fn failed_preferences_save_does_not_change_the_committed_close_policy() {
        with_ui(|ui| {
            let home = ui.data();
            let original = home.load().unwrap().preferences;
            let mut draft = original.clone();
            draft.close_to_tray = false;
            draft.concurrent = 0;
            assert!(home.save_preferences(original, draft).is_err());
            assert!(ui.hide_on_close(true));
            assert!(Model::startup(&home).config.preferences.close_to_tray);
        });
    }

    #[test]
    fn idle_quit_is_final_even_if_the_close_preference_refreshes() {
        with_ui(|mut ui| {
            ui.model.write().config.preferences.close_to_tray = true;
            assert_eq!(ui.request_quit(), QuitState::Closing);
            ui.escape();
            ui.stay_open();
            ui.new_job();
            ui.pending.write().push(Uuid::new_v4());
            assert_eq!(ui.request_quit(), QuitState::Closing);
            assert_eq!(*ui.dialog.peek(), Dialog::None);
        });
    }

    #[test]
    fn stay_open_keeps_a_real_backup_alive() {
        use std::{fs, thread, time::Instant};
        with_ui(|mut ui| {
            let home = ui.data();
            let files = tempfile::tempdir().unwrap();
            let source = files.path().join("source");
            let destination = files.path().join("backup");
            fs::create_dir(&source).unwrap();
            fs::write(source.join("file"), b"confirmed").unwrap();
            let mut job = Job {
                name: "Quit trial".into(),
                source: source.to_str().unwrap().into(),
                destination: destination.to_str().unwrap().into(),
                ..Default::default()
            };
            job.options.execution.prevent_sleep = false;
            job.options.execution.prevent_reboot = false;
            home.save_draft(None, job.clone()).unwrap();
            let control = Control::default();
            // Hold a real job at a checkpoint so the UI can observe it
            // reliably, even on a machine with extremely fast storage.
            control.pause(true);
            thread::scope(|scope| {
                let worker = scope.spawn(|| home.run(&job, Mode::Backup, control.clone()));
                struct Resume<'a>(&'a Control);
                impl Drop for Resume<'_> {
                    fn drop(&mut self) {
                        self.0.pause(false);
                    }
                }
                let resume = Resume(&control);
                let start = Instant::now();
                while home.active().unwrap().is_empty() {
                    assert!(!worker.is_finished() && start.elapsed() < Duration::from_secs(15));
                    thread::sleep(Duration::from_millis(20));
                }
                ui.model.set(Model::load(&home).unwrap());
                assert_eq!(ui.request_quit(), QuitState::Confirm);
                ui.stay_open();
                assert_eq!(*ui.quit_state.peek(), QuitState::Running);
                assert!(!control.cancelled());
                drop(resume);
                assert_eq!(worker.join().unwrap().unwrap().outcome, Outcome::Success);
            });
            assert_eq!(fs::read(destination.join("file")).unwrap(), b"confirmed");
            ui.model.set(Model::load(&home).unwrap());
            assert_eq!(ui.request_quit(), QuitState::Closing);
        });
    }

    #[test]
    fn pending_and_running_work_require_confirmation_without_losing_a_draft() {
        with_ui(|mut ui| {
            ui.new_job();
            let draft = ui.dialog.peek().clone();
            let id = Uuid::new_v4();
            ui.pending.write().push(id);
            assert_eq!(ui.request_quit(), QuitState::Confirm);
            ui.escape();
            assert_eq!(*ui.dialog.peek(), draft);
            assert_eq!(*ui.quit_state.peek(), QuitState::Running);

            ui.pending.write().clear();
            ui.model.write().active.push(Active {
                run: Uuid::new_v4(),
                job: id,
                name: "Test".into(),
                mode: Mode::Backup,
                progress: Progress::default(),
            });
            assert_eq!(ui.request_quit(), QuitState::Confirm);
            assert_eq!(ui.request_quit(), QuitState::Confirm);
            ui.stay_open();
            assert_eq!(*ui.dialog.peek(), draft);
            ui.model.write().active.clear();
            assert_eq!(ui.request_quit(), QuitState::Closing);
        });
    }
}
