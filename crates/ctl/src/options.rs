//! Generate reference tables from the actual runtime defaults. A missing
//! or misspelled option is a test failure rather than an empty table cell.
use anyhow::{Context, Result};
use harbor_core::{Options, Preferences, config::REFERENCE};
use std::fmt::Write;

pub(super) fn markdown() -> Result<String> {
    let options = serde_json::to_value(Options::default())?;
    let prefs = serde_json::to_value(Preferences::default())?;
    let count: usize = REFERENCE
        .iter()
        .filter(|(name, _)| !name.starts_with("preferences"))
        .map(|(_, fields)| fields.len())
        .sum();
    let mut text = format!(
        "# Settings reference\n\nHarbor {} has {count} per-job settings. This file comes from `harborctl options --markdown` and the engine’s defaults.\n\n",
        harbor_core::HARBOR_VERSION
    );
    text.push_str("In the Advanced editor use section names such as `[scan]`. In an exported job use `[options.scan]`. In the main config use `[jobs.options.scan]` below the corresponding `[[jobs]]`. Global settings belong under `[preferences]` and `[preferences.mail]`. See the [guide](GUIDE.md) for examples and enum values.\n\n");
    text.push_str("New jobs in the desktop editor start with `trigger = \"realtime\"`. The CLI template defaults to `\"manual\"`. File sizes use binary units, with 1 KiB equal to 1,024 bytes and 1 MiB equal to 1,048,576 bytes. A zero value has the meaning listed for its setting.\n");
    for (section, entries) in REFERENCE {
        let defaults = match *section {
            "preferences" => &prefs,
            "preferences.mail" => &prefs["mail"],
            key => &options[key],
        };
        writeln!(
            text,
            "\n## `{section}`\n\n| Key | Default | Meaning |\n| --- | --- | --- |"
        )?;
        for (key, help) in *entries {
            let value = defaults
                .get(key)
                .with_context(|| format!("Missing default for {section}.{key}"))?;
            let default = if value.is_object() {
                "See below".to_owned()
            } else {
                format!("`{value}`")
            };
            writeln!(
                text,
                "| `{key}` | {default} | {} |",
                help.trim().replace('|', "\\|")
            )?;
        }
    }
    Ok(text)
}

#[test]
fn every_described_option_has_a_default() {
    let doc = markdown().unwrap();
    assert!(doc.contains("`verify_writes` | `true`"));
    assert!(doc.contains("`transport` | `\"start_tls\"`"));
    for (section, items) in REFERENCE {
        assert!(doc.contains(&format!("## `{section}`")));
        assert!(!items.is_empty());
    }
}
