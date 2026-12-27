//! Presentation only. Never use the resulting label for a filesystem call.
use std::path::Path;

pub fn label(path: &Path) -> String {
    let original = path.to_string_lossy();
    let Some(rest) = original.strip_prefix(r"\\?\") else {
        return original.into_owned();
    };
    // Keep the extended spelling for names that ordinary Windows path
    // normalization would silently change, and for device namespaces.
    if rest.contains('/') || rest.contains(r"\\") || rest.split('\\').any(needs_verbatim) {
        return original.into_owned();
    }
    if matches!(
        rest.as_bytes(),
        [b'a'..=b'z' | b'A'..=b'Z', b':', b'\\', ..]
    ) {
        return rest.to_owned();
    }
    if let Some((kind, location)) = rest.split_once('\\')
        && kind.eq_ignore_ascii_case("UNC")
        && let Some((host, path)) = location.split_once('\\')
        && !host.is_empty()
        && !path.is_empty()
        && !path.starts_with('\\')
    {
        return format!(r"\\{location}");
    }
    original.into_owned()
}

fn needs_verbatim(part: &str) -> bool {
    if part.ends_with([' ', '.']) {
        return true;
    }
    // A device name with an extension (e.g. NUL.txt) is still a device
    // under ordinary Win32 parsing, including superscript port numbers.
    let stem = part
        .split_once('.')
        .map_or(part, |(name, _)| name)
        .trim_end_matches(' ');
    if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"]
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name))
    {
        return true;
    }
    stem.split_at_checked(3).is_some_and(|(kind, number)| {
        (kind.eq_ignore_ascii_case("COM") || kind.eq_ignore_ascii_case("LPT"))
            && matches!(
                number,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_keep_local_and_share_paths_readable() {
        for (original, expected) in [
            (
                r"\\?\C:\Users\Zoë\Harbor\config.toml",
                r"C:\Users\Zoë\Harbor\config.toml",
            ),
            (r"\\?\d:\", r"d:\"),
            (
                r"\\?\UNC\nas\shared\資料\config.toml",
                r"\\nas\shared\資料\config.toml",
            ),
            (r"\\?\unc\nas\share", r"\\nas\share"),
        ] {
            assert_eq!(label(Path::new(original)), expected);
        }
        let long = format!(r"C:\{}config.toml", "folder\\".repeat(60));
        assert_eq!(label(Path::new(&format!(r"\\?\{long}"))), long);
    }

    #[test]
    fn never_strip_an_unrecognized_or_sensitive_prefix() {
        for path in [
            r"C:\Harbor\config.toml",
            r"\\server\share\config.toml",
            r"\\?\Volume{e4a2f6ca-cb32-4867-8968-dc4177e4d180}\config.toml",
            r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy1\foo",
            r"\\.\PhysicalDrive0",
            r"\\?\C:relative",
            r"\\?\UNC\server",
            r"\\?\UNC\\share",
            r"\\?\C:\folder.\config.toml",
            r"\\?\D:\folder \config.toml",
            r"\\?\A:\..\other",
            r"\\?\C:\a/b",
            r"\\?\C:\a\\b",
            r"\\?\",
        ] {
            assert_eq!(label(Path::new(path)), path);
        }
    }

    #[test]
    fn reserved_device_names_keep_their_exact_spelling() {
        for name in [
            "NUL",
            "prn.log",
            "AuX .txt",
            "CON",
            "Lpt9",
            "COM1",
            "com²",
            "LPT³.tmp",
        ] {
            let path = format!(r"\\?\C:\{name}\config.toml");
            assert_eq!(label(Path::new(&path)), path);
        }
        for name in [
            "Notes",
            "COM10",
            "Console",
            "AUXiliary",
            ".config",
            "Café",
            "資料",
        ] {
            let path = format!(r"C:\{name}\config.toml");
            assert_eq!(label(Path::new(&format!(r"\\?\{path}"))), path);
        }
    }
}
