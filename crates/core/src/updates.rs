//! GitHub releases and private update channels. Harbor never executes downloads.
use crate::{HARBOR_VERSION, Preferences};
use anyhow::{Context, Result, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::NamedTempFile;
use ureq::{
    Agent,
    tls::{RootCerts, TlsConfig, TlsProvider},
};
use url::Url;

pub const DEFAULT_UPDATE_URL: &str =
    "https://api.github.com/repos/Stephano1221/Harbor/releases/latest";
const MAX_MANIFEST: u64 = 1_048_576;
const MAX_PACKAGE: u64 = 256 * 1_048_576;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub notes: String,
    pub blake3: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha256: Option<String>,
    // Always generated locally, never a path supplied by a manifest.
    #[serde(skip)]
    filename: String,
}

fn binary_name(binary: &str, version: &str, platform: &str) -> String {
    let ext = if platform == "windows-x64" {
        ".exe"
    } else {
        ""
    };
    format!("{binary}-{version}-{platform}{ext}")
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    digest: Option<String>,
}

impl GithubRelease {
    fn into_release(self, binary: &str, platform: &str) -> Result<Release> {
        let version = self.tag_name.strip_prefix('v').unwrap_or(&self.tag_name);
        Version::parse(version)?;
        let mut release = Release {
            version: version.into(),
            url: self.html_url,
            notes: self.body.unwrap_or_default(),
            blake3: None,
            sha256: None,
            filename: String::new(),
        };
        // Older releases may have unprefixed asset names.
        for label in [format!("v{version}"), version.to_owned()] {
            let name = binary_name(binary, &label, platform);
            if let Some(asset) = self.assets.iter().find(|a| a.name == name)
                && let Some(hash) = asset
                    .digest
                    .as_deref()
                    .and_then(|d| d.strip_prefix("sha256:"))
            {
                ensure!(
                    hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()),
                    "Invalid GitHub asset digest"
                );
                release.url = asset.browser_download_url.clone();
                release.filename = binary_name(binary, &format!("v{version}"), platform);
                release.sha256 = Some(hash.to_ascii_lowercase());
                break;
            }
        }
        Ok(release)
    }
}

#[derive(Deserialize)]
struct Manifest {
    channels: BTreeMap<String, Channel>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Channel {
    version: String,
    #[serde(default)]
    notes: String,
    harbor: Executable,
    harborctl: Executable,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Executable {
    url: String,
    blake3: Option<String>,
}

impl Channel {
    fn into_release(self, binary: &str, platform: &str) -> Result<Release> {
        for file in [&self.harbor, &self.harborctl] {
            https(&file.url)?;
            if let Some(hash) = &file.blake3 {
                blake3::Hash::from_hex(hash).context("Invalid executable digest")?;
            }
        }
        let file = match binary {
            "Harbor" => self.harbor,
            "harborctl" => self.harborctl,
            _ => anyhow::bail!("Unknown update executable"),
        };
        let version = self.version.strip_prefix('v').unwrap_or(&self.version);
        Version::parse(version)?;
        Ok(Release {
            version: version.to_owned(),
            filename: binary_name(binary, &format!("v{version}"), platform),
            url: file.url,
            notes: self.notes,
            blake3: file.blake3,
            sha256: None,
        })
    }
}

fn https(input: &str) -> Result<()> {
    let url = Url::parse(input)?;
    ensure!(
        url.scheme() == "https"
            && url.has_host()
            && url.username().is_empty()
            && url.password().is_none(),
        "An HTTPS URL without credentials is required"
    );
    Ok(())
}

fn client(timeout: u64) -> Agent {
    Agent::config_builder()
        .https_only(true)
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(Duration::from_secs(timeout)))
        .build()
        .into()
}

fn download_folder_error(folder: &Path, error: std::io::Error) -> std::io::Error {
    if error.kind() != std::io::ErrorKind::PermissionDenied {
        return error;
    }
    std::io::Error::new(
        error.kind(),
        format!(
            "Harbor cannot write to {}. Choose a writable folder such as Downloads.",
            folder.display()
        ),
    )
}

impl Release {
    pub fn can_download(&self) -> bool {
        self.sha256.is_some() || self.blake3.is_some()
    }

    fn validate(&self) -> Result<Version> {
        https(&self.url)?;
        ensure!(self.version.len() <= 80, "Version string too long");
        if self.can_download() {
            ensure!(
                !Url::parse(&self.url)?
                    .path()
                    .to_ascii_lowercase()
                    .ends_with(".zip"),
                "Expected a standalone executable URL"
            );
        }
        Ok(Version::parse(&self.version)?)
    }

    /// Save to a new file in an existing directory. The HTTPS manifest (or
    /// protected local manifest) is the trust anchor, not the hash alone.
    pub fn download(&self, folder: &Path) -> Result<PathBuf> {
        self.validate()?;
        ensure!(
            self.can_download(),
            "The update channel only provides a release page"
        );
        // Reserve the file before requesting the package. Keep it on the
        // destination filesystem so publication remains atomic.
        let temp =
            NamedTempFile::new_in(folder).map_err(|error| download_folder_error(folder, error))?;
        let mut response = client(300).get(&self.url).call()?;
        self.save_to(response.body_mut().as_reader(), folder, temp)
    }

    #[cfg(test)]
    fn save(&self, input: impl Read, folder: &Path) -> Result<PathBuf> {
        self.save_to(input, folder, NamedTempFile::new_in(folder)?)
    }

    fn save_to(
        &self,
        mut input: impl Read,
        folder: &Path,
        mut temp: NamedTempFile,
    ) -> Result<PathBuf> {
        self.validate()?;
        let path = folder.join(&self.filename);
        let mut sha = Sha256::new();
        let mut hash = blake3::Hasher::new();
        let mut buf = vec![0u8; 128 * 1024];
        let mut total = 0u64;
        let magic: &[u8] = match path.extension().and_then(|e| e.to_str()) {
            Some("exe") => b"MZ",
            _ => b"\x7fELF",
        };
        let mut header = vec![0; magic.len()];
        input.read_exact(&mut header)?;
        ensure!(header == magic, "Unexpected update package format");
        let mut input = header.as_slice().chain(input);
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            ensure!(
                total <= MAX_PACKAGE,
                "Update exceeds the 256 MiB package limit"
            );
            if self.sha256.is_some() {
                sha.update(&buf[..n]);
            } else {
                hash.update(&buf[..n]);
            }
            temp.write_all(&buf[..n])?;
        }
        let matches = match &self.sha256 {
            Some(expected) => format!("{:x}", sha.finalize()) == *expected,
            None => self
                .blake3
                .as_deref()
                .is_some_and(|expected| hash.finalize().to_hex().eq_ignore_ascii_case(expected)),
        };
        ensure!(
            total > magic.len() as u64 && matches,
            "Update digest mismatch. Discarded the download"
        );
        temp.as_file().sync_all()?;
        temp.persist_noclobber(&path)
            .context("Save the package to a new file")?;
        Ok(path)
    }
}

pub fn check_update(pref: &Preferences) -> Result<Option<Release>> {
    check_for(pref, "Harbor").map_err(update_check_error)
}

pub fn check_cli_update(pref: &Preferences) -> Result<Option<Release>> {
    check_for(pref, "harborctl").map_err(update_check_error)
}

fn update_check_error(error: anyhow::Error) -> anyhow::Error {
    let message = match error.downcast_ref::<ureq::Error>() {
        #[cfg(windows)]
        Some(ureq::Error::Io(io)) if matches!(io.raw_os_error(), Some(11001 | 11002)) => {
            "Unable to check for updates. Harbor couldn't resolve the update server's address. Check your network connection and try again. Details"
        }
        Some(ureq::Error::HostNotFound) => {
            "Unable to check for updates. Harbor couldn't find the update server. Check your connection and try again"
        }
        Some(ureq::Error::Io(_) | ureq::Error::Timeout(_)) => {
            "Unable to check for updates. Check your network connection and try again"
        }
        _ => "Unable to check for updates",
    };
    error.context(message)
}

fn check_for(pref: &Preferences, binary: &str) -> Result<Option<Release>> {
    // Existing profiles saved an empty string before GitHub was the default.
    let source = match pref.update_manifest.trim() {
        "" => DEFAULT_UPDATE_URL,
        url => url,
    };
    let mut bytes = Vec::new();
    if Path::new(source).is_absolute() {
        File::open(source)?
            .take(MAX_MANIFEST + 1)
            .read_to_end(&mut bytes)?;
    } else {
        https(source)?;
        bytes = client(15)
            .get(source)
            .header("User-Agent", format!("Harbor/{HARBOR_VERSION}"))
            .call()?
            .body_mut()
            .with_config()
            .limit(MAX_MANIFEST)
            .read_to_vec()?;
    }
    ensure!(
        bytes.len() as u64 <= MAX_MANIFEST,
        "Update manifest is larger than 1 MiB"
    );
    let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x64",
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        _ => anyhow::bail!("No update executable for this platform"),
    };
    let release = if source == DEFAULT_UPDATE_URL {
        ensure!(
            pref.update_channel == "stable",
            "GitHub latest releases support only the stable channel"
        );
        serde_json::from_slice::<GithubRelease>(&bytes)?.into_release(binary, platform)?
    } else {
        let mut manifest: Manifest = serde_json::from_slice(&bytes)?;
        manifest
            .channels
            .remove(&pref.update_channel)
            .context("This channel is absent from the manifest")?
            .into_release(binary, platform)?
    };
    // A build identifier does not change semantic version precedence.
    let newer = release
        .validate()?
        .cmp_precedence(&Version::parse(HARBOR_VERSION)?)
        .is_gt();
    Ok(newer.then_some(release))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_check_errors_identify_the_operation_and_preserve_the_cause() {
        for code in [11001, 11002] {
            let dns = ureq::Error::Io(std::io::Error::from_raw_os_error(code));
            let message = format!("{:#}", update_check_error(dns.into()));
            assert!(message.starts_with("Unable to check for updates"));
            assert!(message.contains("network connection"));
            #[cfg(windows)]
            assert!(message.contains("update server's address"));
            assert!(message.contains(&code.to_string()));
        }

        let prefs = Preferences {
            update_manifest: "http://example.invalid/updates".into(),
            ..Default::default()
        };
        for result in [check_update(&prefs), check_cli_update(&prefs)] {
            let message = format!("{:#}", result.unwrap_err());
            assert!(message.starts_with("Unable to check for updates"));
            assert!(message.contains("HTTPS"));
            assert!(!message.contains("network connection"));
        }
    }

    #[test]
    fn github_selects_only_verified_executables() {
        let exe = &b"MZwindows"[..];
        let elf = &b"\x7fELFlinux"[..];
        let assets = [
            ("Harbor-v1.2.3-windows-x64.zip", exe),
            ("Harbor-1.2.3-windows-x64.exe", exe),
            ("harborctl-v1.2.3-linux-arm64", elf),
            ("Harbor-1.2.3-linux-x64", elf),
            ("harborctl-v1.2.3-windows-x64.exe", exe),
            ("harborctl-1.2.3-linux-arm64.zip", elf),
        ];
        let github = |tag: &str| {
            let files: Vec<_> = assets
                .iter()
                .map(|(name, data)| {
                    serde_json::json!({
                        "name": name,
                        "browser_download_url": format!("https://example.org/{name}"),
                        "digest": format!("sha256:{:x}", Sha256::digest(data)),
                    })
                })
                .collect();
            serde_json::from_value::<GithubRelease>(serde_json::json!({
                "tag_name": tag, "body": "Changes", "html_url": "https://example.org/release",
                "assets": files
            }))
            .unwrap()
        };
        for tag in ["1.2.3", "v1.2.3"] {
            for (binary, platform, (name, data)) in [
                ("Harbor", "windows-x64", assets[1]),
                ("harborctl", "linux-arm64", assets[2]),
                ("Harbor", "linux-x64", assets[3]),
                ("harborctl", "windows-x64", assets[4]),
            ] {
                let release = github(tag).into_release(binary, platform).unwrap();
                assert_eq!(release.version, "1.2.3");
                assert_eq!(release.notes, "Changes");
                assert_eq!(release.url, format!("https://example.org/{name}"));
                assert!(release.can_download());
                let dir = tempfile::tempdir().unwrap();
                let mut corrupt = data.to_vec();
                corrupt[4] ^= 1;
                assert!(release.save(&corrupt[..], dir.path()).is_err());
                assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
                assert_eq!(
                    release.save(data, dir.path()).unwrap(),
                    dir.path().join(name.replace("-1.2.3-", "-v1.2.3-"))
                );
                assert!(release.save(data, dir.path()).is_err());
            }
        }

        let mut legacy = github("v1.2.3");
        legacy.assets.truncate(1);
        assert!(
            !legacy
                .into_release("Harbor", "windows-x64")
                .unwrap()
                .can_download()
        );

        let mut missing = github("v1.2.3");
        missing.assets[3].digest = None;
        for page in [
            missing.into_release("Harbor", "linux-x64").unwrap(),
            github("v1.2.3")
                .into_release("Harbor", "linux-arm64")
                .unwrap(),
        ] {
            assert!(!page.can_download());
            assert_eq!(page.url, "https://example.org/release");
        }
    }

    #[test]
    fn private_channel_selects_each_binary_and_its_own_digest() {
        let desktop = b"MZdesktop";
        let cli = b"MZcommand";
        let manifest = serde_json::json!({
            "version": "v1.2.3",
            "harbor": {"url": "https://example.org/desktop", "blake3": blake3::hash(desktop).to_hex().to_string()},
            "harborctl": {"url": "https://example.org/cli", "blake3": blake3::hash(cli).to_hex().to_string()}
        });
        let dir = tempfile::tempdir().unwrap();
        for (binary, data, wrong) in [("Harbor", desktop, cli), ("harborctl", cli, desktop)] {
            let release = serde_json::from_value::<Channel>(manifest.clone())
                .unwrap()
                .into_release(binary, "windows-x64")
                .unwrap();
            assert!(release.save(&wrong[..], dir.path()).is_err());
            assert_eq!(
                release.save(&data[..], dir.path()).unwrap(),
                dir.path().join(format!("{binary}-v1.2.3-windows-x64.exe"))
            );
        }
        let mut invalid = manifest.clone();
        invalid["harbor"]["url"] = "https://example.org/archive.zip?download=1".into();
        let release = serde_json::from_value::<Channel>(invalid)
            .unwrap()
            .into_release("Harbor", "windows-x64")
            .unwrap();
        assert!(release.validate().is_err());
        let mut incomplete = manifest;
        incomplete.as_object_mut().unwrap().remove("harborctl");
        assert!(serde_json::from_value::<Channel>(incomplete).is_err());
    }

    #[test]
    fn build_metadata_is_not_a_newer_release() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("channels.json");
        std::fs::write(
            &path,
            serde_json::json!({
                "channels": { "stable": {
                    "version": format!("{HARBOR_VERSION}+new-build"),
                    "harbor": {"url": "https://example.org/desktop"},
                    "harborctl": {"url": "https://example.org/cli"}
                }}
            })
            .to_string(),
        )
        .unwrap();
        let preferences = Preferences {
            update_manifest: path.to_str().unwrap().into(),
            ..Default::default()
        };
        assert!(check_update(&preferences).unwrap().is_none());
    }
    #[test]
    fn protected_folder_suggests_downloads_without_exposing_the_temp_name() {
        let folder = Path::new(r"C:\Program Files\Harbor");
        let denied = std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "Access denied at .tmp123",
        );
        let error = anyhow::Error::from(download_folder_error(folder, denied));
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::PermissionDenied
        );
        let message = error.to_string();
        assert!(message.contains(r"C:\Program Files\Harbor"));
        assert!(message.contains("Downloads"));
        assert!(!message.contains(".tmp123"));
    }

    #[test]
    fn invalid_download_folder_fails_before_network_access() {
        let dir = tempfile::tempdir().unwrap();
        let release = Release {
            version: "1.2.3".into(),
            url: "https://example.invalid/Harbor.exe".into(),
            notes: String::new(),
            blake3: Some(blake3::hash(b"fixture").to_hex().to_string()),
            sha256: None,
            filename: "Harbor-1.2.3-windows-x64.exe".into(),
        };
        let error = release.download(&dir.path().join("missing")).unwrap_err();
        assert_eq!(
            error.downcast_ref::<std::io::Error>().unwrap().kind(),
            std::io::ErrorKind::NotFound
        );
    }

    #[test]
    fn package_is_published_only_after_matching_digest_and_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let data = &b"MZbinary fixture"[..];
        let mut release = Release {
            version: "1.2.3".into(),
            url: "https://example.org/Harbor.exe".into(),
            notes: String::new(),
            blake3: Some(blake3::hash(data).to_hex().to_string()),
            sha256: None,
            filename: "Harbor-1.2.3-windows-x64.exe".into(),
        };
        assert!(release.save(&b"MZdamaged"[..], dir.path()).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
        let out = release.save(data, dir.path()).unwrap();
        assert_eq!(std::fs::read(&out).unwrap(), data);
        assert!(release.save(data, dir.path()).is_err());
        release.version = "../escape".into();
        assert!(release.save(data, dir.path()).is_err());
        release.version = "1.2.4".into();
        release.url = "http://example.org/unsafe".into();
        assert!(release.save(data, dir.path()).is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }
}
