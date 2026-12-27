//! Opt-in, deployment-owned update channels. A release is never executed by
//! Harbor. A package download requires an expected digest from the manifest.
use crate::Preferences;
use anyhow::{Context, Result, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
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

const MAX_MANIFEST: u64 = 1_048_576;
const MAX_PACKAGE: u64 = 256 * 1_048_576;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Release {
    pub version: String,
    pub url: String,
    #[serde(default)]
    pub notes: String,
    /// Deployments that publish only a release page can omit this field.
    #[serde(default)]
    pub blake3: Option<String>,
}

#[derive(Deserialize)]
struct Manifest {
    channels: BTreeMap<String, Release>,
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

impl Release {
    fn validate(&self) -> Result<Version> {
        https(&self.url)?;
        ensure!(self.version.len() <= 80, "Version string too long");
        if let Some(hash) = &self.blake3 {
            blake3::Hash::from_hex(hash).context("Invalid update package digest")?;
        }
        Ok(Version::parse(&self.version)?)
    }

    /// Save to a new file in an existing directory. The HTTPS manifest (or
    /// protected local manifest) is the trust anchor, not the hash alone.
    pub fn download(&self, folder: &Path) -> Result<PathBuf> {
        self.validate()?;
        ensure!(
            self.blake3.is_some(),
            "The update channel only provides a release page"
        );
        let mut response = client(300).get(&self.url).call()?;
        self.save(response.body_mut().as_reader(), folder)
    }

    fn save(&self, mut input: impl Read, folder: &Path) -> Result<PathBuf> {
        let version = self.validate()?;
        let expected = blake3::Hash::from_hex(
            self.blake3
                .as_deref()
                .context("Missing update package digest")?,
        )?;
        let path = folder.join(format!("Harbor-{version}-windows-x64.zip"));
        let mut temp = NamedTempFile::new_in(folder)?;
        let mut hash = blake3::Hasher::new();
        let mut buf = vec![0u8; 128 * 1024];
        let mut total = 0u64;
        let mut magic = [0u8; 4];
        input.read_exact(&mut magic)?;
        ensure!(&magic == b"PK\x03\x04", "Expected a ZIP package");
        temp.write_all(&magic)?;
        hash.update(&magic);
        loop {
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total += n as u64;
            ensure!(
                total + 4 <= MAX_PACKAGE,
                "Update exceeds the 256 MiB package limit"
            );
            hash.update(&buf[..n]);
            temp.write_all(&buf[..n])?;
        }
        ensure!(
            total > 0 && hash.finalize() == expected,
            "Update digest mismatch. Discarded the download"
        );
        temp.as_file().sync_all()?;
        temp.persist_noclobber(&path)
            .context("Save the package to a new file")?;
        Ok(path)
    }
}

pub fn check_update(pref: &Preferences) -> Result<Option<Release>> {
    let source = &pref.update_manifest;
    ensure!(
        !source.is_empty(),
        "Set an HTTPS or local update manifest in Preferences > Updates"
    );
    let mut bytes = Vec::new();
    if Path::new(source).is_absolute() {
        File::open(source)?
            .take(MAX_MANIFEST + 1)
            .read_to_end(&mut bytes)?;
    } else {
        https(source)?;
        bytes = client(15)
            .get(source)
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
    let mut manifest: Manifest = serde_json::from_slice(&bytes)?;
    let release = manifest
        .channels
        .remove(&pref.update_channel)
        .context("This channel is absent from the manifest")?;
    // A build identifier does not change semantic version precedence.
    let newer = release
        .validate()?
        .cmp_precedence(&Version::parse(env!("CARGO_PKG_VERSION"))?)
        .is_gt();
    Ok(newer.then_some(release))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn build_metadata_is_not_a_newer_release() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("channels.json");
        std::fs::write(
            &path,
            serde_json::json!({
                "channels": { "stable": {
                    "version": format!("{}+new-build", env!("CARGO_PKG_VERSION")),
                    "url": "https://example.org/download"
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
    fn package_is_published_only_after_matching_digest_and_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let data = &b"PK\x03\x04package fixture"[..];
        let mut release = Release {
            version: "1.2.3".into(),
            url: "https://example.org/v1.zip".into(),
            notes: String::new(),
            blake3: Some(blake3::hash(data).to_hex().to_string()),
        };
        assert!(release.save(&b"PK\x03\x04damaged"[..], dir.path()).is_err());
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
