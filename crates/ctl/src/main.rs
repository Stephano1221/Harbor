//! Harbor's scriptable front end. All operations go through harbor-core.
use anyhow::{Context, Result, bail, ensure};
use clap::{Args as ClapArgs, Parser, Subcommand};
use harbor_core::{
    config::{REFERENCE, Removal, Trigger},
    *,
};
use std::{fs, path::PathBuf, sync::mpsc};

mod options;
#[cfg(windows)]
mod service;

#[derive(Parser)]
#[command(name = "harborctl", version = HARBOR_VERSION, about = "Control Harbor Backup")]
struct Cli {
    /// State directory shared by the desktop, daemon and CLI.
    #[arg(long, env = "HARBOR_HOME", global = true)]
    home: Option<PathBuf>,
    /// Machine-readable output for queries and runs.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(ClapArgs)]
struct JobRef {
    /// Backup name or UUID.
    job: String,
}

#[derive(ClapArgs)]
struct Page {
    #[arg(long, default_value_t = 100)]
    limit: u32,
    #[arg(long, default_value_t = 0)]
    offset: u32,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum HistoryKind {
    All,
    Backup,
    Preview,
    /// Live comparisons and offline copy checks.
    Verification,
    /// Warnings, failures, cancellations and interruptions.
    Issues,
}

impl From<HistoryKind> for HistoryFilter {
    fn from(kind: HistoryKind) -> Self {
        match kind {
            HistoryKind::All => Self::All,
            HistoryKind::Backup => Self::Backups,
            HistoryKind::Preview => Self::Previews,
            HistoryKind::Verification => Self::Verifications,
            HistoryKind::Issues => Self::Issues,
        }
    }
}

#[derive(ClapArgs)]
struct Add {
    name: String,
    source: String,
    destination: String,
    /// Interval, in seconds.
    #[arg(long, group = "schedule")]
    every: Option<u64>,
    #[arg(long, group = "schedule")]
    on_change: bool,
    #[arg(long, group = "schedule")]
    on_connect: bool,
    /// One or more comma-separated local times in HH:MM format.
    #[arg(long, value_delimiter = ',', group = "schedule")]
    daily: Vec<String>,
    #[arg(long, default_value = "default")]
    queue: String,
    #[arg(long)]
    archive_removed: bool,
    #[arg(long)]
    exclude: Vec<String>,
}

#[derive(Subcommand)]
enum Command {
    /// Display the location of the active configuration.
    Config,
    /// Print a complete example job as TOML.
    Template,
    /// List every advanced setting and its meaning.
    Options {
        /// Generate the settings reference with defaults in Markdown.
        #[arg(long, conflicts_with = "json")]
        markdown: bool,
    },
    /// Validate the current configuration or another config.toml.
    Validate {
        file: Option<PathBuf>,
    },
    /// List configured backups.
    List,
    /// Print a job as TOML.
    Show(JobRef),
    /// Create a one-way backup. Without a schedule, the job is manual.
    Add(Add),
    /// Add or replace one job from a trusted TOML file using its UUID.
    Import {
        file: PathBuf,
    },
    /// Remove a job and its local index without deleting backup files.
    Forget(JobRef),
    Enable(JobRef),
    Disable(JobRef),
    /// Execute a configured backup synchronously.
    Run(JobRef),
    /// Calculate and display a plan without modifying either tree.
    Preview(JobRef),
    /// Compare source and destination contents without cache hits or repairs.
    Verify(JobRef),
    /// Check the last recorded backup against its digests without the source.
    Audit(JobRef),
    /// Page through the most recent plan.
    Plan {
        job: String,
        #[command(flatten)]
        page: Page,
    },
    /// List in-progress backups.
    Status,
    Pause(JobRef),
    Resume(JobRef),
    Cancel(JobRef),
    /// Suspend new automatic launches.
    Suspend,
    /// Allow automatic launches.
    Continue,
    /// Recent backup, preview and verification runs.
    History {
        /// Restrict results to one current job by name or UUID.
        job: Option<String>,
        #[arg(long, value_enum, default_value = "all")]
        kind: HistoryKind,
        /// Match part of the job name recorded at run time.
        #[arg(long, default_value = "")]
        filter: String,
        #[command(flatten)]
        page: Page,
    },
    /// View detailed events for one run UUID.
    Log {
        run: Uuid,
        #[command(flatten)]
        page: Page,
        #[arg(long)]
        errors: bool,
    },
    /// Browse recoverable file versions.
    Versions {
        job: String,
        #[arg(long, default_value = "")]
        filter: String,
        #[command(flatten)]
        page: Page,
    },
    /// Restore a version to an existing folder, without overwriting files.
    Restore {
        job: String,
        key: String,
        folder: PathBuf,
        /// Permit recovery without the original profile. Existing records must still match.
        #[arg(long)]
        allow_unrecorded: bool,
    },
    /// Local volume serial numbers for device tracking.
    Volumes,
    /// Calculate the BLAKE3 digest of a canary or update executable.
    Hash {
        file: PathBuf,
    },
    /// Check the update channel and optionally save the verified executable.
    CheckUpdate {
        #[arg(long)]
        download_to: Option<PathBuf>,
    },
    /// Run the scheduler in the foreground until Ctrl+C.
    Watch,
    /// Manage the optional Windows service.
    #[cfg(windows)]
    #[command(subcommand)]
    Service(service::ServiceCommand),
}

fn example() -> Job {
    Job {
        name: "Documents".into(),
        source: r"C:\Data".into(),
        destination: r"E:\Backup\Documents".into(),
        ..Job::default()
    }
}

fn main() {
    #[cfg(windows)]
    if let Some(status) = harbor_platform::vss_setup_status() {
        std::process::exit(status);
    }
    if let Err(e) = execute(Cli::parse()) {
        eprintln!("Harbor: {e:#}");
        std::process::exit(1);
    }
}

fn execute(cli: Cli) -> Result<()> {
    use Command::*;
    let json = cli.json;
    macro_rules! output {
        ($data:expr,$display:expr) => {
            if json {
                println!("{}", serde_json::to_string_pretty(&$data)?);
            } else {
                $display
            }
        };
    }
    match cli.command {
        #[cfg(windows)]
        Service(cmd) => return service::command(cmd, cli.home),
        Template => {
            output!(
                example(),
                println!("{}", toml::to_string_pretty(&example())?)
            );
            return Ok(());
        }
        Options { markdown } => {
            if markdown {
                print!("{}", options::markdown()?);
                return Ok(());
            }
            output!(
                REFERENCE,
                for (section, entries) in REFERENCE {
                    println!("\n[{section}]");
                    for (k, d) in *entries {
                        println!("  {k:<24} {}", d.trim());
                    }
                }
            );
            return Ok(());
        }
        Hash { file } => {
            let hash = paths::file_hash(&file)?.to_hex().to_string();
            output!(hash, println!("{hash}"));
            return Ok(());
        }
        Volumes => {
            let volumes = volumes();
            if json {
                let items:Vec<_>=volumes.iter().map(|v|serde_json::json!({"root":v.root,"serial":v.serial,"filesystem":v.filesystem,"removable":v.removable,"ssd":v.ssd})).collect();
                println!("{}", serde_json::to_string_pretty(&items)?);
            } else {
                for v in volumes {
                    println!(
                        "{}  {}  {}  {}",
                        v.root.display(),
                        v.serial,
                        v.filesystem,
                        if v.removable { "Removable" } else { "Local" }
                    );
                }
            }
            return Ok(());
        }
        Validate { file: Some(file) } => {
            let c: harbor_core::Config = toml::from_str(&fs::read_to_string(file)?)?;
            c.validate()?;
            println!("Valid configuration ({} jobs)", c.jobs.len());
            return Ok(());
        }
        _ => {}
    }
    let home = if let Some(path) = cli.home {
        Home::open(path)?
    } else {
        Home::discover()?
    };
    if matches!(cli.command, Config) {
        println!("{}", home.config_path().display());
        return Ok(());
    }
    let cfg = home.load()?;
    let job = |name: &str| cfg.find(name);
    match &cli.command {
        Validate { .. } => println!("Valid configuration ({} jobs)", cfg.jobs.len()),
        List => output!(
            cfg.jobs,
            for j in &cfg.jobs {
                println!(
                    "{}  {}  {}  {} → {}",
                    j.id,
                    j.name,
                    if j.enabled {
                        j.options.schedule.trigger.to_string()
                    } else {
                        "Disabled".into()
                    },
                    j.source,
                    j.destination
                );
            }
        ),
        Show(a) => output!(
            job(&a.job)?,
            println!("{}", toml::to_string_pretty(job(&a.job)?)?)
        ),
        Add(args) => {
            let mut j = Job {
                name: args.name.clone(),
                source: args.source.clone(),
                destination: args.destination.clone(),
                ..Job::default()
            };
            let s = &mut j.options.schedule;
            s.queue = args.queue.clone();
            if let Some(secs) = args.every {
                s.trigger = Trigger::Interval;
                s.interval_secs = secs;
            }
            if args.on_change {
                s.trigger = Trigger::Realtime;
            }
            if args.on_connect {
                s.trigger = Trigger::Connect;
            }
            if !args.daily.is_empty() {
                s.trigger = Trigger::Daily;
                s.times = args.daily.clone();
            }
            if args.archive_removed {
                j.options.plan.removal = Removal::Archive;
            }
            j.options.scan.exclude = args.exclude.clone();
            home.save_job(j.clone())?;
            output!(j, println!("Created {}  {}", j.name, j.id));
        }
        Import { file } => {
            let j = Job::from_file(file)?;
            ensure!(
                !home.active()?.iter().any(|a| a.job == j.id),
                "Stop the running job before importing"
            );
            home.save_job(j.clone())?;
            output!(j, println!("Saved {}  {}", j.name, j.id));
        }
        Forget(a) | Enable(a) | Disable(a) => {
            let id = job(&a.job)?.id;
            if matches!(cli.command, Forget(_)) {
                ensure!(
                    !home.active()?.iter().any(|a| a.job == id),
                    "Stop this backup first"
                );
            }
            home.update(|c| {
                let i = c
                    .jobs
                    .iter()
                    .position(|j| j.id == id)
                    .context("Job was removed")?;
                if matches!(cli.command, Forget(_)) {
                    c.jobs.remove(i);
                } else {
                    c.jobs[i].enabled = matches!(cli.command, Enable(_));
                }
                Ok(())
            })?;
        }
        Run(a) | Preview(a) | Verify(a) | Audit(a) => {
            let j = job(&a.job)?;
            let mode = match &cli.command {
                Run(_) => Mode::Backup,
                Preview(_) => Mode::Preview,
                Audit(_) => Mode::Audit,
                _ => Mode::Verify,
            };
            let ctl = Control::default();
            let cancel = ctl.clone();
            ctrlc::set_handler(move || cancel.cancel())?;
            let report = home.run(j, mode, ctl)?;
            output!(report, {
                println!("{:?} · {} · {}", report.outcome, report.id, report.message);
                if mode != Mode::Backup {
                    let (run, steps) = home.latest_plan(j.id, 101, 0)?;
                    if run == Some(report.id) {
                        for step in steps.iter().take(100) {
                            print_step(step);
                        }
                        if steps.len() > 100 {
                            println!("Use plan --offset 100 for more.");
                        }
                    }
                }
                for event in home.events(report.id, Some(Level::Error), 10, 0)? {
                    eprintln!("{:?} {}  {}", event.phase, event.path, event.message);
                }
            });
            if !report.successful() {
                bail!("{:?}", report.outcome);
            }
        }
        Plan { job: name, page } => {
            let plan = home.plan_page(job(name)?.id, page.limit, page.offset.into())?;
            output!(
                plan,
                for step in &plan {
                    print_step(step);
                }
            );
        }
        Status => {
            let active = home.active()?;
            output!(active, {
                if active.is_empty() {
                    println!("No active jobs");
                }
                for a in active {
                    println!(
                        "{}  {:?}  {:?}  {}/{}  {}",
                        a.name,
                        a.mode,
                        a.progress.phase,
                        a.progress.processed,
                        a.progress.total,
                        a.progress.path
                    );
                }
            });
        }
        Pause(a) | Resume(a) | Cancel(a) => {
            let cmd = match &cli.command {
                Pause(_) => Request::Pause,
                Resume(_) => Request::Resume,
                _ => Request::Cancel,
            };
            home.request(job(&a.job)?.id, cmd)?;
        }
        Suspend | Continue => home.update(|c| {
            c.preferences.paused = matches!(cli.command, Suspend);
            Ok(())
        })?,
        History {
            job: name,
            kind,
            filter,
            page,
        } => {
            let runs = home.filtered_history(
                name.as_ref().map(|n| job(n).map(|j| j.id)).transpose()?,
                (*kind).into(),
                filter,
                page.limit,
                page.offset,
            )?;
            output!(
                runs,
                for r in runs {
                    println!(
                        "{}  {}  {}  {:?}  {:?}  {}",
                        r.id,
                        r.started.format("%F %T UTC"),
                        r.name,
                        r.mode,
                        r.outcome,
                        r.message
                    );
                }
            );
        }
        Log { run, page, errors } => {
            let events = home.events(
                *run,
                errors.then_some(Level::Error),
                page.limit,
                page.offset,
            )?;
            output!(
                events,
                for e in events {
                    println!(
                        "{}  {:?} / {:?}  {}  {}",
                        e.at.format("%T%.3f"),
                        e.phase,
                        e.level,
                        e.path,
                        e.message
                    );
                }
            );
        }
        Versions {
            job: name,
            filter,
            page,
        } => {
            let versions = home.versions(
                job(name)?,
                filter,
                page.limit as usize,
                page.offset as usize,
            )?;
            output!(
                versions,
                for v in versions {
                    println!(
                        "{}  {} bytes  {:?}  {}",
                        v.saved.format("%F %T UTC"),
                        v.bytes,
                        v.record,
                        v.key
                    );
                }
            );
        }
        Restore {
            job: name,
            key,
            folder,
            allow_unrecorded,
        } => {
            let policy = if *allow_unrecorded {
                RestorePolicy::AllowUnrecorded
            } else {
                RestorePolicy::RequireRecord
            };
            let out = home.restore_with_policy(job(name)?, key, folder, policy)?;
            output!(out, println!("Recovered {}", out.display()));
        }
        CheckUpdate { download_to } => {
            let release = check_cli_update(&cfg.preferences)?;
            if let (Some(folder), Some(r)) = (download_to, release.as_ref()) {
                let path = r.download(folder)?;
                output!(
                    path,
                    println!("Verified executable saved to {}", path.display())
                );
                return Ok(());
            }
            output!(
                release,
                if let Some(r) = release {
                    println!("{}  {}\n{}", r.version, r.url, r.notes);
                } else {
                    println!("Up to date");
                }
            );
        }
        Watch => {
            let (tx, rx) = mpsc::channel();
            ctrlc::set_handler(move || {
                let _ = tx.send(());
            })?;
            let host = Scheduler::start(home)?;
            println!("Harbor scheduler started. Press Ctrl+C to stop.");
            let mut previous = String::new();
            while rx.recv_timeout(std::time::Duration::from_secs(1)).is_err() {
                let status = host.status();
                if status.message != previous {
                    println!("{}", status.message);
                    previous = status.message;
                }
            }
            host.shutdown();
        }
        _ => unreachable!(),
    }
    Ok(())
}

fn print_step(s: &Step) {
    println!(
        "{:<14} {}  {}",
        s.action.label(),
        s.path,
        s.from.as_ref().unwrap_or(&s.reason)
    );
}
