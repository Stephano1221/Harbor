//! Presentation preferences belong to the desktop. A theme change never
//! rewrites job settings, invalidates a draft or wakes the scheduler.
use crate::{
    icons::Icon,
    state::{Ui, blocking},
};
use dioxus::{
    desktop::{self, tao::window::Theme as WindowTheme},
    prelude::*,
};
use std::{
    fs,
    io::{ErrorKind, Write},
    path::Path,
};

const FILE: &str = "preferences.toml";

fn read_preferences(profile: &Path) -> anyhow::Result<toml::Table> {
    match fs::read_to_string(profile.join(FILE)) {
        Ok(text) => Ok(toml::from_str(&text)?),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(toml::Table::new()),
        Err(e) => Err(e.into()),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    /// Read before creating the window to match its first paint and title bar.
    /// A missing or invalid preference must not prevent access to backups.
    pub fn load(profile: &Path) -> Self {
        let prefs = read_preferences(profile).unwrap_or_default();
        match prefs
            .get("appearance")
            .and_then(|appearance| appearance.get("theme"))
            .and_then(toml::Value::as_str)
        {
            Some("light") => Self::Light,
            _ => Self::default(),
        }
    }

    fn save(self, profile: &Path) -> anyhow::Result<()> {
        let mut prefs = read_preferences(profile)?;
        let appearance = prefs
            .entry("appearance")
            .or_insert_with(|| toml::Value::Table(toml::Table::new()));
        appearance
            .as_table_mut()
            .ok_or_else(|| anyhow::anyhow!("Expected [appearance] in {FILE}"))?
            .insert("theme".into(), self.key().into());
        let mut temp = tempfile::NamedTempFile::new_in(profile)?;
        temp.write_all(toml::to_string(&prefs)?.as_bytes())?;
        temp.as_file().sync_all()?;
        temp.persist(profile.join(FILE))?;
        Ok(())
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
        }
    }

    pub fn window(self) -> WindowTheme {
        match self {
            Self::Dark => WindowTheme::Dark,
            Self::Light => WindowTheme::Light,
        }
    }

    pub fn background(self) -> (u8, u8, u8, u8) {
        match self {
            Self::Dark => (16, 25, 35, 255),
            Self::Light => (247, 249, 251, 255),
        }
    }
}

#[component]
pub fn ThemeSwitch() -> Element {
    let ui = use_context::<Ui>();
    let mut theme = use_context::<Signal<Theme>>();
    let mut saving = use_signal(|| false);
    rsx! {
        div { class: "theme-switch", role: "group", "aria-label": "Color theme",
            for (choice, label, icon) in [(Theme::Light, "Light", "sun"), (Theme::Dark, "Dark", "moon")] {
                button {
                    key: "{label}",
                    "aria-pressed": if theme() == choice { "true" } else { "false" },
                    title: "Use {label} theme",
                    onclick: move |_| {
                        if *theme.peek() == choice {
                            return;
                        }
                        theme.set(choice);
                        desktop::window().set_theme(Some(choice.window()));
                        // Serialize disk writes while still accepting clicks.
                        // A slower, older write must never win over a new one.
                        if *saving.peek() {
                            return;
                        }
                        saving.set(true);
                        spawn(async move {
                            loop {
                                let selected = *theme.peek();
                                let home = ui.data();
                                let saved = blocking(move || selected.save(home.path())).await;
                                if *theme.peek() == selected {
                                    saving.set(false);
                                    if let Err(e) = saved {
                                        ui.notify(format!("Theme changed for this session. Could not save it: {e}"), true, None);
                                    }
                                    break;
                                }
                            }
                        });
                    },
                    Icon { name: icon, size: 16 }
                    "{label}"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_on_first_launch_and_if_the_preference_is_invalid() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Theme::load(dir.path()), Theme::Dark);
        assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
        for value in [
            "",
            "broken =",
            "[appearance]\ntheme = 42",
            "[appearance]\ntheme = \"automatic\"",
        ] {
            fs::write(dir.path().join(FILE), value).unwrap();
            assert_eq!(Theme::load(dir.path()), Theme::Dark);
        }
    }

    #[test]
    fn changing_theme_preserves_other_preferences() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join(FILE),
            "[appearance]\ntheme = \"light\"\nscale = 2\n[window]\nwidth = 900",
        )
        .unwrap();
        assert_eq!(Theme::load(dir.path()), Theme::Light);
        Theme::Dark.save(dir.path()).unwrap();
        let prefs = read_preferences(dir.path()).unwrap();
        assert_eq!(prefs["appearance"]["theme"].as_str(), Some("dark"));
        assert_eq!(prefs["appearance"]["scale"].as_integer(), Some(2));
        assert_eq!(prefs["window"]["width"].as_integer(), Some(900));
    }

    #[test]
    fn malformed_preferences_are_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE);
        for invalid in ["[bad", "appearance = 1"] {
            fs::write(&path, invalid).unwrap();
            assert_eq!(Theme::load(dir.path()), Theme::Dark);
            assert!(Theme::Light.save(dir.path()).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
        }
    }

    #[test]
    fn theme_survives_relaunch_without_touching_engine_settings() {
        let profile = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let cfg = profile.path().join("config.toml");
        fs::write(&cfg, "original").unwrap();
        for choice in [Theme::Light, Theme::Dark, Theme::Light] {
            choice.save(profile.path()).unwrap();
            assert_eq!(Theme::load(profile.path()), choice);
            assert_eq!(Theme::load(other.path()), Theme::Dark);
            assert_eq!(fs::read_to_string(&cfg).unwrap(), "original");
        }
        assert_eq!(fs::read_dir(profile.path()).unwrap().count(), 2);
    }
}
