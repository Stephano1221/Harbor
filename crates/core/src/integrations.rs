//! Optional side effects. None of these run during a preview.
use crate::{
    Control, Event, Home, Job, Level, Mode, Outcome, Phase, Preferences, Report, Roots,
    config::{Logging, Mail, MailWhen, Transport},
    ledger::Journal,
    model::counted,
};
use anyhow::{Context, Result, bail, ensure};
use harbor_platform as os;
use lettre::{
    Message, SmtpTransport, Transport as _, transport::smtp::authentication::Credentials,
};
use std::{
    process::Stdio,
    time::{Duration, Instant},
};

pub(crate) fn hook(
    job: &Job,
    roots: &Roots,
    stage: &str,
    command: &[String],
    ctl: &Control,
    log: &Journal,
) -> Result<()> {
    let Some((program, args)) = command.split_first() else {
        return Ok(());
    };
    let exec = &job.options.execution;
    let mut cmd = os::background_command(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env("HARBOR_SOURCE", &roots.source)
        .env("HARBOR_DESTINATION", &roots.destination)
        .env("HARBOR_JOB", &job.name)
        .env("HARBOR_ID", job.id.to_string())
        .env("HARBOR_STAGE", stage);
    if !exec.hook_directory.is_empty() {
        cmd.current_dir(&exec.hook_directory);
    }
    let start = Instant::now();
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Start {stage} hook: {program}"))?;
    loop {
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "{stage} hook exited with {status}");
            log.add(
                if stage == "before" {
                    Phase::Prepare
                } else {
                    Phase::Finish
                },
                Level::Info,
                "",
                format!("{stage} hook succeeded"),
            )?;
            return Ok(());
        }
        if (exec.hook_timeout_secs > 0 && start.elapsed().as_secs() >= exec.hook_timeout_secs)
            || ctl.checkpoint().is_err()
        {
            let _ = child.kill();
            let _ = child.wait();
            ctl.checkpoint()?;
            bail!("{stage} hook exceeded its time limit");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn should_send(l: &Logging, r: &Report) -> bool {
    if r.mode == Mode::Preview
        || r.outcome == Outcome::Running
        || (matches!(r.mode, Mode::Verify | Mode::Audit) && !l.email_verify)
    {
        return false;
    }
    match l.email {
        MailWhen::Never => false,
        MailWhen::Failure => !r.successful(),
        MailWhen::Issues => r.outcome != Outcome::Success,
        MailWhen::Always => true,
    }
}

fn body(r: &Report, errors: &[Event]) -> String {
    let s = &r.stats;
    let mut body = format!(
        "{} · {:?} · {:?}\r\n{}\r\nStarted {} UTC\r\nRun {}\r\n\r\n{}\r\n",
        r.name,
        r.mode,
        r.outcome,
        r.message,
        r.started.format("%F %T"),
        r.id,
        counted(s.source_files, "source file"),
    );
    if r.mode == Mode::Backup {
        body.push_str(&format!(
            "Planned {} new, {} updates, {} moves, {} removals\r\n{} copied, {} preserved\r\n{} bytes transferred, {} reused, {} resumed\r\n",
            s.copies, s.updates, s.moves, s.removals, s.completed, s.preserved,
            s.transferred, s.reused, s.resumed
        ));
    }
    body.push_str(&format!(
        "{} verified, {}, {}, {}\r\n",
        s.verified,
        counted(s.differences, "difference"),
        counted(s.warnings, "warning"),
        counted(s.errors, "error")
    ));
    for e in errors {
        body.push_str(&format!("\r\n{:?} {}  {}", e.phase, e.path, e.message));
    }
    body
}

fn compose(mail: &Mail, r: &Report, errors: &[Event]) -> Result<Message> {
    mail.validate()?;
    let mut msg = Message::builder().from(mail.from.parse()?);
    for to in &mail.recipients {
        msg = msg.to(to.parse()?);
    }
    Ok(msg
        .subject(format!("{} · {} · {:?}", mail.subject, r.name, r.outcome))
        .header(lettre::message::header::ContentType::TEXT_PLAIN)
        .body(body(r, errors))?)
}

pub(crate) fn report_mail(home: &Home, pref: &Preferences, job: &Job, r: &Report) -> Result<()> {
    let l = &job.options.logging;
    if !should_send(l, r) {
        return Ok(());
    }
    let mail = &pref.mail;
    let errors = home.events(r.id, Some(Level::Error), l.report_errors, 0)?;
    let msg = compose(mail, r, &errors)?;
    let mut smtp = match mail.transport {
        Transport::Tls => SmtpTransport::relay(&mail.server)?,
        Transport::StartTls => SmtpTransport::starttls_relay(&mail.server)?,
    }
    .port(mail.port)
    .timeout(Some(Duration::from_secs(mail.timeout_secs)));
    if !mail.credential.is_empty() {
        let (user, password) = os::credential(&mail.credential)?;
        smtp = smtp.credentials(Credentials::new(user, password));
    }
    smtp.build().send(&msg).context("Send SMTP report")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Summary, Uuid};

    fn example() -> Report {
        Report {
            id: Uuid::new_v4(),
            job: Uuid::new_v4(),
            name: "Office · Études".into(),
            mode: Mode::Backup,
            automatic: true,
            started: chrono::Utc::now(),
            ended: None,
            outcome: Outcome::Failed,
            message: "Copy stopped".into(),
            stats: Summary {
                errors: 1,
                differences: 1,
                removals: 7,
                ..Default::default()
            },
        }
    }

    #[test]
    fn delivery_policy_never_sends_previews_or_running_reports() {
        let mut logging = Logging::default();
        let mut r = example();
        for &policy in MailWhen::ALL {
            logging.email = policy;
            r.mode = Mode::Preview;
            r.outcome = Outcome::Failed;
            assert!(!should_send(&logging, &r));
            r.mode = Mode::Backup;
            assert_eq!(should_send(&logging, &r), policy != MailWhen::Never);
            r.outcome = Outcome::Running;
            assert!(!should_send(&logging, &r));
            r.outcome = Outcome::Success;
            assert_eq!(should_send(&logging, &r), policy == MailWhen::Always);
            r.outcome = Outcome::Warning;
            assert_eq!(
                should_send(&logging, &r),
                matches!(policy, MailWhen::Issues | MailWhen::Always)
            );
        }
        logging.email = MailWhen::Always;
        for mode in [Mode::Verify, Mode::Audit] {
            r.mode = mode;
            logging.email_verify = false;
            assert!(!should_send(&logging, &r));
            logging.email_verify = true;
            assert!(should_send(&logging, &r));
        }
    }

    #[test]
    fn report_separates_planned_work_from_completed_work() {
        let r = example();
        let events = [Event {
            at: r.started,
            level: Level::Error,
            phase: Phase::Copy,
            path: "Record.txt".into(),
            message: "Sharing violation".into(),
        }];
        let text = body(&r, &events);
        assert!(text.contains("Planned") && text.contains("7 removals"));
        assert!(!text.contains("7 removed"));
        assert!(text.contains("1 difference, 0 warnings, 1 error"));
        assert!(text.contains("Record.txt  Sharing violation"));
        let mut mail = Mail {
            server: "smtp.example.org".into(),
            from: "sender@example.org".into(),
            recipients: vec!["first@example.org".into(), "second@example.org".into()],
            ..Default::default()
        };
        let message = compose(&mail, &r, &events).unwrap();
        assert_eq!(message.envelope().to().len(), 2);
        assert!(
            String::from_utf8(message.formatted())
                .unwrap()
                .contains("text/plain")
        );
        mail.subject = "Invalid\r\nBcc: another@example.org".into();
        assert!(compose(&mail, &r, &events).is_err());
    }
}
