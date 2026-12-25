//! Check for stable releases on a worker. Only an explicit install request
//! downloads a replacement, launched after the tray releases the keyboard and profile.
mod changes;
mod install;

use anyhow::{Context, Result, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::Duration;

pub use changes::{Change, ChangeKind};
pub use install::{Restart, cleanup};

const LATEST: &str = "https://api.github.com/repos/syl20bnr/keywave/releases/latest";
const DOWNLOADS: &str = "https://github.com/syl20bnr/keywave/releases/download";
const SUMS: &str = "SHA256SUMS";
const MIB: u64 = 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub version: String,
    pub changes: Vec<Change>,
    pub obstacle: Option<String>,
}

#[derive(Deserialize)]
struct Metadata {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    digest: Option<String>,
}

impl Metadata {
    fn newer_than(&self, installed: &str) -> Result<Option<Version>> {
        let version = Version::parse(
            self.tag_name
                .strip_prefix('v')
                .context("Expected a version tag")?,
        )?;
        Ok((!self.draft
            && !self.prerelease
            && version.pre.is_empty()
            && version.build.is_empty()
            && version > Version::parse(installed)?)
        .then_some(version))
    }

    fn asset(&self, name: &str) -> Result<&Asset> {
        self.assets
            .iter()
            .find(|asset| asset.name == name)
            .with_context(|| format!("The release is missing {name}. Please check again later."))
    }
}

fn download(url: &str, limit: u64) -> Result<Vec<u8>> {
    let client = ureq::Agent::config_builder()
        .user_agent(concat!("Keywave/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(if limit > 16 * MIB {
            180
        } else {
            30
        })))
        .build()
        .new_agent();
    Ok(client
        .get(url)
        .call()?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()?)
}

fn latest() -> Result<Metadata> {
    let json = download(LATEST, MIB).context("Could not check GitHub Releases")?;
    serde_json::from_slice(&json).context("Could not read the latest Keywave release")
}

fn changes_since(installed: &str, version: &Version) -> Result<Vec<Change>> {
    // GitHub can generate just a comparison link for direct pushes. Read
    // subjects from our own repository, never an address in the Markdown.
    let url =
        format!("https://api.github.com/repos/syl20bnr/keywave/compare/v{installed}...v{version}");
    let json = download(&url, 16 * MIB)?;
    changes::commits(&json).context("Could not read the commit comparison")
}

fn available() -> Result<Option<Release>> {
    let metadata = latest()?;
    let installed = env!("CARGO_PKG_VERSION");
    let Some(version) = metadata.newer_than(installed)? else {
        return Ok(None);
    };
    let obstacle = install::Target::current()
        .and_then(|target| {
            metadata.asset(target.name)?;
            metadata.asset(SUMS)?;
            Ok(())
        })
        .err()
        .map(|e| format!("{e:#}"));
    let mut changes = changes::summarize(metadata.body.as_deref().unwrap_or_default());
    if changes.is_empty() {
        // A missing comparison (e.g. a locally built version) should not
        // prevent an otherwise available update.
        changes = changes_since(installed, &version).unwrap_or_default();
    }
    Ok(Some(Release {
        version: version.to_string(),
        changes,
        obstacle,
    }))
}

pub fn check() -> Result<Option<Release>, String> {
    available().map_err(|e| format!("{e:#}"))
}

fn verify(asset: &Asset, sums: &str, bytes: &[u8]) -> Result<()> {
    let mut entries = sums
        .lines()
        .filter_map(|line| line.split_once("  "))
        .filter(|(_, name)| *name == asset.name);
    let hash = format!("{:x}", Sha256::digest(bytes));
    ensure!(
        !bytes.is_empty()
            && entries.next().is_some_and(|(expected, _)| expected == hash)
            && entries.next().is_none()
            && asset
                .digest
                .as_ref()
                .is_none_or(|digest| digest == &format!("sha256:{hash}")),
        "The download failed its SHA-256 check. Please try again."
    );
    Ok(())
}

fn prepare(release: &Release) -> Result<Restart> {
    // Ignore paths and URLs from both the panel and GitHub metadata. Resolve
    // only a known filename under the reviewed, stable repository version.
    let target = install::Target::current()?;
    let metadata = latest()?;
    let version = metadata.newer_than(env!("CARGO_PKG_VERSION"))?;
    ensure!(
        version.is_some_and(|v| v.to_string() == release.version),
        "The latest version changed. Please check for updates again."
    );
    let asset = metadata.asset(target.name)?;
    metadata.asset(SUMS)?;
    let directory = format!("{DOWNLOADS}/{}", metadata.tag_name);
    let sums = download(&format!("{directory}/{SUMS}"), 64 * 1024)?;
    let bytes = download(&format!("{directory}/{}", target.name), 128 * MIB)?;
    verify(asset, std::str::from_utf8(&sums)?, &bytes)?;
    target.install(bytes)
}

pub fn install(release: &Release) -> Result<Restart, String> {
    prepare(release).map_err(|e| format!("{e:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "reads public release metadata and a tagged comparison on GitHub"]
    fn live_read_only_release_check() -> Result<()> {
        available()?;
        let changes = changes_since("1.0.0", &Version::new(1, 0, 1))
            .context("Could not compare the first two published v1 tags")?;
        assert!(!changes.is_empty());
        Ok(())
    }

    #[test]
    fn compares_stable_versions_numerically_and_refuses_downgrades() {
        let mut metadata = Metadata {
            tag_name: "v1.10.0".into(),
            draft: false,
            prerelease: false,
            body: None,
            assets: vec![],
        };
        assert!(metadata.newer_than("1.9.9").unwrap().is_some());
        assert!(metadata.newer_than("1.10.0").unwrap().is_none());
        assert!(metadata.newer_than("2.0.0").unwrap().is_none());
        metadata.draft = true;
        assert!(metadata.newer_than("1.0.0").unwrap().is_none());
        metadata.draft = false;
        metadata.tag_name = "v2.0.0-rc.1".into();
        assert!(metadata.newer_than("1.0.0").unwrap().is_none());
        metadata.tag_name = "v2.0.0/../../".into();
        assert!(metadata.newer_than("1.0.0").is_err());
    }

    #[test]
    fn requires_unique_checksum_for_the_exact_asset_and_checks_github_digest() {
        let hash = format!("{:x}", Sha256::digest(b"binary"));
        let mut asset = Asset {
            name: "portable.exe".into(),
            digest: Some(format!("sha256:{hash}")),
        };
        let sums = format!("{hash}  installer.exe\n{hash}  portable.exe\n");
        verify(&asset, &sums, b"binary").unwrap();
        assert!(verify(&asset, &sums, b"corrupt").is_err());
        assert!(verify(&asset, &sums.repeat(2), b"binary").is_err());
        assert!(verify(&asset, &sums.replace("portable", "other"), b"binary").is_err());
        asset.digest = Some("sha256:unknown".into());
        assert!(verify(&asset, &sums, b"binary").is_err());
    }
}
