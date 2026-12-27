//! SCM adapter. Installation is explicit. Keep the executable and trusted job
//! configuration under administrator control when running without a desktop.
use anyhow::{Context, Result, ensure};
use clap::Subcommand;
use harbor_core::{Home, Scheduler};
use std::{
    ffi::OsString,
    path::PathBuf,
    sync::{OnceLock, mpsc},
    time::Duration,
};
use windows_service::{
    define_windows_service,
    service::*,
    service_control_handler::{self, ServiceControlHandlerResult},
    service_dispatcher,
    service_manager::{ServiceManager, ServiceManagerAccess},
};

const NAME: &str = "HarborBackup";
static DATA: OnceLock<PathBuf> = OnceLock::new();

#[derive(Subcommand)]
pub enum ServiceCommand {
    /// Register an automatic LocalService. Requires --home and an elevated shell.
    Install,
    Start,
    Stop,
    Status,
    Uninstall,
    #[command(hide = true)]
    Dispatch,
}

pub fn command(cmd: ServiceCommand, dir: Option<PathBuf>) -> Result<()> {
    use ServiceCommand::*;
    if matches!(cmd, Dispatch) {
        DATA.set(dir.context("Missing service configuration folder")?)
            .map_err(|_| anyhow::anyhow!("Service already initialized"))?;
        service_dispatcher::start(NAME, service_main)?;
        return Ok(());
    }
    let mut access = ServiceManagerAccess::CONNECT;
    if matches!(cmd, Install) {
        access |= ServiceManagerAccess::CREATE_SERVICE;
    }
    let scm = ServiceManager::local_computer(None::<&str>, access)?;
    if matches!(cmd, Install) {
        let data = dir.context("Choose a trusted service directory with --home")?;
        ensure!(data.is_absolute(), "Use an absolute service data folder");
        Home::open(&data)?.load()?;
        let info = ServiceInfo {
            name: NAME.into(),
            display_name: "Harbor Backup".into(),
            service_type: ServiceType::OWN_PROCESS,
            start_type: ServiceStartType::AutoStart,
            error_control: ServiceErrorControl::Normal,
            executable_path: std::env::current_exe()?,
            launch_arguments: vec![
                "--home".into(),
                data.into_os_string(),
                "service".into(),
                "dispatch".into(),
            ],
            dependencies: Vec::new(),
            account_name: Some(r"NT AUTHORITY\LocalService".into()),
            account_password: None,
        };
        let service = scm.create_service(&info, ServiceAccess::CHANGE_CONFIG)?;
        service.set_description("Runs Harbor folder backups without an interactive session.")?;
        println!(
            "Registered {NAME}. Grant LocalService the necessary folder access before starting."
        );
        return Ok(());
    }
    let access = ServiceAccess::QUERY_STATUS
        | match cmd {
            Start => ServiceAccess::START,
            Stop => ServiceAccess::STOP,
            Uninstall => ServiceAccess::DELETE,
            _ => ServiceAccess::empty(),
        };
    let service = scm.open_service(NAME, access)?;
    match cmd {
        Start => service.start(&[] as &[OsString])?,
        Stop => {
            service.stop()?;
        }
        Uninstall => {
            ensure!(
                service.query_status()?.current_state == ServiceState::Stopped,
                "Stop the service before removing it"
            );
            service.delete()?;
            println!("Removed {NAME}. Configuration and backups are unchanged.");
            return Ok(());
        }
        _ => {}
    }
    println!("{NAME}  {:?}", service.query_status()?.current_state);
    Ok(())
}

define_windows_service!(service_main, entry);

fn entry(_args: Vec<OsString>) {
    let (tx, rx) = mpsc::channel();
    let Ok(handle) = service_control_handler::register(NAME, move |event| match event {
        ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
        ServiceControl::Stop | ServiceControl::Shutdown | ServiceControl::Preshutdown => {
            let _ = tx.send(());
            ServiceControlHandlerResult::NoError
        }
        _ => ServiceControlHandlerResult::NotImplemented,
    }) else {
        return;
    };
    let status = |state: ServiceState, exit: u32, checkpoint: u32| {
        handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: state,
            controls_accepted: if state == ServiceState::Running {
                ServiceControlAccept::STOP | ServiceControlAccept::PRESHUTDOWN
            } else {
                ServiceControlAccept::empty()
            },
            exit_code: ServiceExitCode::Win32(exit),
            checkpoint,
            wait_hint: if checkpoint == 0 {
                Duration::ZERO
            } else {
                Duration::from_secs(30)
            },
            process_id: None,
        })
    };
    let result = (|| -> Result<()> {
        status(ServiceState::StartPending, 0, 1)?;
        let home = Home::open(DATA.get().context("No service folder")?)?;
        home.load()?;
        let host = Scheduler::start(home)?;
        status(ServiceState::Running, 0, 0)?;
        let _ = rx.recv();
        status(ServiceState::StopPending, 0, 1)?;
        let worker = std::thread::spawn(|| host.shutdown());
        let mut checkpoint = 1u32;
        while !worker.is_finished() {
            std::thread::sleep(Duration::from_millis(500));
            checkpoint += 1;
            if checkpoint.is_multiple_of(10) {
                status(ServiceState::StopPending, 0, checkpoint)?;
            }
        }
        let _ = worker.join();
        Ok(())
    })();
    let _ = status(ServiceState::Stopped, if result.is_ok() { 0 } else { 1 }, 0);
}
