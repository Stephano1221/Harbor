//! Native file pickers and the selection step for multi-job imports.
use crate::{
    icons::Icon,
    state::{Dialog, Ui, blocking},
};
use dioxus::prelude::*;
use harbor_core::{Config, Job, Uuid};

pub fn import_job(mut ui: Ui) {
    spawn(async move {
        let Some(file) = rfd::AsyncFileDialog::new()
            .set_title("Open a Harbor job or settings export")
            .add_filter("Harbor job or settings", &["toml"])
            .pick_file()
            .await
        else {
            return;
        };
        match blocking(move || Config::import_drafts(file.path())).await {
            Ok(mut jobs) => {
                if jobs.len() == 1 {
                    ui.dialog
                        .set(Dialog::Editor(Box::new(jobs.remove(0)), true));
                } else {
                    ui.dialog.set(Dialog::ChooseJob(jobs));
                }
            }
            Err(e) => ui.notify(e, true, None),
        }
    });
}

pub fn export(ui: Ui, job: Option<Uuid>) {
    let home = ui.data();
    spawn(async move {
        let filename = match job {
            Some(id) => format!("Harbor-{id}.toml"),
            None => "config.toml".to_owned(),
        };
        let Some(file) = rfd::AsyncFileDialog::new()
            .add_filter("Harbor settings", &["toml"])
            .set_file_name(filename)
            .save_file()
            .await
        else {
            return;
        };
        match blocking(move || home.export_config(file.path(), job)).await {
            Ok(()) if job.is_some() => ui.notify("Backup job exported", false, None),
            Ok(()) => ui.notify("Configuration exported", false, None),
            Err(e) => ui.notify(e, true, None),
        }
    });
}

#[component]
pub fn ChooseJob(jobs: Vec<Job>) -> Element {
    let mut ui = use_context::<Ui>();
    rsx! {
        div { class: "overlay",
            div {
                class: "dialog import-dialog",
                role: "dialog",
                "aria-modal": "true",
                "aria-label": "Choose a backup to import",
                header { class: "dialog-head",
                    h2 { "Choose a backup to import" }
                    div { class: "spacer" }
                    button { class: "icon-btn", title: "Close", onclick: move |_| ui.close(),
                        Icon { name: "x", size: 21 }
                    }
                }
                p { class: "subtitle",
                    "Review one job at a time. Each copy starts disabled. Your preferences and existing jobs stay unchanged."
                }
                div { class: "import-list",
                    for job in jobs {
                        button {
                            class: "import-entry",
                            key: "{job.id}",
                            onclick: {
                                let draft = job.clone();
                                move |_| ui.dialog.set(Dialog::Editor(Box::new(draft.clone()), true))
                            },
                            Icon { name: "folders", size: 21 }
                            div {
                                strong { class: "truncate", "{job.name}" }
                                small { class: "truncate", title: "{job.source}", "{job.source}" }
                                small { class: "truncate", title: "{job.destination}", "→ {job.destination}" }
                            }
                            Icon { name: "next", size: 17 }
                        }
                    }
                }
                footer { class: "dialog-foot",
                    div { class: "spacer" }
                    button { class: "btn", onclick: move |_| ui.close(), "Cancel" }
                }
            }
        }
    }
}
