//! `picket update`: replaces this binary with the latest GitHub release for this platform.
//! The download is checked against the SHA256SUMS.txt published with the release.

use anyhow::{Context, Result, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::time::Duration;

const REPO: &str = "GPTmadeit/picket";
const MAX_BINARY: u64 = 256 * 1024 * 1024;

pub fn target_triple() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("linux", "x86_64") => Some("x86_64-unknown-linux-gnu"),
        ("linux", "aarch64") => Some("aarch64-unknown-linux-gnu"),
        ("macos", "x86_64") => Some("x86_64-apple-darwin"),
        ("macos", "aarch64") => Some("aarch64-apple-darwin"),
        ("windows", "x86_64") => Some("x86_64-pc-windows-msvc"),
        _ => None,
    }
}

pub fn asset_name() -> Option<String> {
    let triple = target_triple()?;
    Some(if cfg!(windows) { format!("picket-{triple}.exe") } else { format!("picket-{triple}") })
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

pub struct Available {
    pub version: String,
    binary_url: String,
    sums_url: String,
    asset: String,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .user_agent(concat!("picket/", env!("CARGO_PKG_VERSION")))
        .build()
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (semver::Version::parse(candidate.trim_start_matches('v')), semver::Version::parse(current.trim_start_matches('v'))) {
        (Ok(a), Ok(b)) => a > b,
        _ => false,
    }
}

fn pick(release: Release, asset: &str, current: &str) -> Option<Available> {
    if release.draft || release.prerelease || !is_newer(&release.tag_name, current) {
        return None;
    }
    let url_of = |name: &str| release.assets.iter().find(|a| a.name == name).map(|a| a.browser_download_url.clone());
    Some(Available { version: release.tag_name.trim_start_matches('v').to_string(), binary_url: url_of(asset)?, sums_url: url_of("SHA256SUMS.txt")?, asset: asset.to_string() })
}

/// The latest release, if it's newer than this binary and has a build for this platform.
pub fn check() -> Result<Option<Available>> {
    let Some(asset) = asset_name() else { return Ok(None) };
    let resp = agent().get(&format!("https://api.github.com/repos/{REPO}/releases/latest")).set("Accept", "application/vnd.github+json").call();
    let body = match resp {
        Ok(r) => r.into_string()?,
        // GitHub answers 404 until the first release is published.
        Err(ureq::Error::Status(404, _)) => return Ok(None),
        Err(e) => return Err(e).context("asking GitHub for the latest release"),
    };
    let release: Release = serde_json::from_str(&body).context("reading GitHub's answer")?;
    Ok(pick(release, &asset, env!("CARGO_PKG_VERSION")))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Accepts the usual `sha256sum` format, with or without the binary-mode asterisk.
pub fn sums_match(sums: &str, asset: &str, data: &[u8]) -> bool {
    let want = hex(&Sha256::digest(data));
    sums.lines().any(|l| {
        let mut it = l.split_whitespace();
        it.next() == Some(want.as_str()) && it.next().map(|n| n.trim_start_matches('*')) == Some(asset)
    })
}

/// Downloads, verifies and swaps in the new binary. A running copy keeps its code until restart.
pub fn install(update: &Available) -> Result<()> {
    let http = agent();
    let sums = http.get(&update.sums_url).call()?.into_string()?;
    let mut binary = Vec::new();
    http.get(&update.binary_url).call()?.into_reader().take(MAX_BINARY + 1).read_to_end(&mut binary)?;
    if binary.len() as u64 > MAX_BINARY {
        bail!("download is unexpectedly large ({} bytes)", binary.len());
    }
    if !sums_match(&sums, &update.asset, &binary) {
        bail!("checksum mismatch: refusing to install");
    }
    let exe = std::env::current_exe()?;
    let dir = exe.parent().context("executable has no directory")?;
    let mut tmp = tempfile::Builder::new().prefix(".picket-update").tempfile_in(dir).with_context(|| format!("can't write to {}", dir.display()))?;
    std::io::Write::write_all(&mut tmp, &binary)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o755))?;
    }
    self_replace::self_replace(tmp.path()).context("replacing the binary")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, draft: bool, prerelease: bool, names: &[&str]) -> Release {
        Release { tag_name: tag.into(), draft, prerelease, assets: names.iter().map(|n| Asset { name: n.to_string(), browser_download_url: format!("https://x/{n}") }).collect() }
    }

    const NAME: &str = "picket-x86_64-unknown-linux-gnu";

    #[test]
    fn version_comparison_follows_semver() {
        assert!(is_newer("v0.2.0", "0.1.9"));
        assert!(is_newer("0.10.0", "0.9.9"), "not string comparison");
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("v0.1.0", "0.2.0"));
        assert!(!is_newer("garbage", "0.1.0"));
    }

    #[test]
    fn only_a_newer_published_release_with_both_files_is_offered() {
        let both = [NAME, "SHA256SUMS.txt"];
        assert_eq!(pick(release("v0.2.0", false, false, &both), NAME, "0.1.0").unwrap().version, "0.2.0");
        assert!(pick(release("v0.1.0", false, false, &both), NAME, "0.1.0").is_none(), "same version");
        assert!(pick(release("v0.2.0", true, false, &both), NAME, "0.1.0").is_none(), "draft");
        assert!(pick(release("v0.2.0", false, true, &both), NAME, "0.1.0").is_none(), "prerelease");
        assert!(pick(release("v0.2.0", false, false, &[NAME]), NAME, "0.1.0").is_none(), "no checksums");
        assert!(pick(release("v0.2.0", false, false, &["SHA256SUMS.txt"]), NAME, "0.1.0").is_none(), "no build for us");
    }

    #[test]
    fn a_tampered_download_fails_the_checksum() {
        let data = b"the real binary";
        let good = format!("{}  {NAME}\n{}  other\n", hex(&Sha256::digest(data)), hex(&Sha256::digest(b"x")));
        assert!(sums_match(&good, NAME, data));
        assert!(!sums_match(&good, NAME, b"something else"));
        let starred = format!("{} *{NAME}\n", hex(&Sha256::digest(data)));
        assert!(sums_match(&starred, NAME, data), "binary-mode sha256sum output");
        let wrong_name = format!("{}  other\n", hex(&Sha256::digest(data)));
        assert!(!sums_match(&wrong_name, NAME, data));
        assert!(!sums_match("", NAME, data));
    }

    #[test]
    fn this_platform_has_a_release_asset_name() {
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            assert_eq!(asset_name().unwrap(), NAME);
        }
    }
}
