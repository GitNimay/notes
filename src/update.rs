//! Self-update: look up the latest GitHub release, download its installer and verify the SHA-256.
//! Everything here blocks; callers run it on the background executor. Failures only return `Err`.
//! The hash guards against corrupt downloads; authenticity rests on HTTPS to GitHub.

use std::error::Error;
use std::path::PathBuf;
use std::process::Command;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const API: &str = "https://api.github.com/repos/GitNimay/notes/releases/latest";
const MAX_INSTALLER: u64 = 128 << 20;
const MAX_NOTE_LINES: usize = 40;

/// A downloaded, verified installer waiting to be run.
#[derive(Clone)]
pub struct Update {
    pub version: String,
    pub notes: String,
    installer: PathBuf,
}

#[derive(Clone, Default)]
pub enum Status {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Failed,
    Ready(Update),
}

impl Status {
    pub fn label(&self) -> &'static str {
        match self {
            Status::Idle => "",
            Status::Checking => "Checking\u{2026}",
            Status::UpToDate => "Up to date",
            Status::Failed => "Could not check",
            Status::Ready(_) => "Update ready \u{2013} restart",
        }
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    body: Option<String>,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// Is release tag `tag` (`v1.2.3`) newer than `current` (`1.2.3`)? Pre-release tags never are.
pub fn is_newer(tag: &str, current: &str) -> bool {
    fn parse(v: &str) -> Option<(u64, u64, u64)> {
        let mut it = v.trim().trim_start_matches('v').split('.');
        let part = |s: Option<&str>| s?.parse().ok();
        let out = (part(it.next())?, part(it.next())?, part(it.next())?);
        it.next().is_none().then_some(out)
    }
    matches!((parse(tag), parse(current)), (Some(t), Some(c)) if t > c)
}

/// Find `file`'s hash in `sha256sum`-style text (`<hex>  <name>`, optional `*` before the name).
pub fn parse_sums(text: &str, file: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (hash, name) = line.split_once(char::is_whitespace)?;
        let name = name.trim().trim_start_matches('*');
        (name == file && hash.len() == 64).then(|| hash.to_ascii_lowercase())
    })
}

/// Release body (markdown) to plain lines for the update card.
fn clean_notes(body: &str) -> String {
    body.lines()
        .map(|l| l.trim().trim_start_matches('#').trim())
        .filter(|l| !l.is_empty() && !l.starts_with("**Full Changelog"))
        .take(MAX_NOTE_LINES)
        .map(
            |l| match l.strip_prefix("* ").or_else(|| l.strip_prefix("- ")) {
                Some(item) => format!("\u{2022} {item}"),
                None => l.to_string(),
            },
        )
        .collect::<Vec<_>>()
        .join("\n")
}

fn agent() -> Agent {
    // native-tls must be chosen explicitly or ureq panics for lack of a default provider.
    Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .build(),
        )
        .build()
        .into()
}

fn get(agent: &Agent, url: &str, limit: u64) -> Result<Vec<u8>, ureq::Error> {
    agent
        .get(url)
        .header("User-Agent", concat!("Notes/", env!("CARGO_PKG_VERSION")))
        .call()?
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
}

/// `Ok(None)` when already current (or no release exists yet).
pub fn check() -> Result<Option<Update>, Box<dyn Error + Send + Sync>> {
    let agent = agent();
    // Test hook: point at a local server that mimics the GitHub API.
    let api = std::env::var("NOTES_UPDATE_API").unwrap_or_else(|_| API.into());
    let json = match get(&agent, &api, 1 << 20) {
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        r => r?,
    };
    let release: Release = serde_json::from_slice(&json)?;
    if !is_newer(&release.tag_name, VERSION) {
        return Ok(None);
    }
    let find = |ok: &dyn Fn(&str) -> bool| release.assets.iter().find(|a| ok(&a.name));
    let setup =
        find(&|n| n.starts_with("Notes-Setup-") && n.ends_with(".exe") && !n.contains(['/', '\\']))
            .ok_or("release has no installer")?;
    let sums = find(&|n| n == "SHA256SUMS.txt").ok_or("release has no SHA256SUMS.txt")?;
    let sums = String::from_utf8(get(&agent, &sums.browser_download_url, 1 << 20)?)?;
    let want = parse_sums(&sums, &setup.name).ok_or("installer not in SHA256SUMS.txt")?;
    let bytes = get(&agent, &setup.browser_download_url, MAX_INSTALLER)?;
    if format!("{:x}", Sha256::digest(&bytes)) != want {
        return Err("installer hash mismatch".into());
    }
    let dir = std::env::temp_dir().join("Notes-update");
    // Drop installers from earlier updates; a failure here only leaves a few MB behind.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let installer = dir.join(&setup.name);
    std::fs::write(&installer, &bytes)?;
    Ok(Some(Update {
        version: release.tag_name.trim_start_matches('v').to_string(),
        notes: clean_notes(release.body.as_deref().unwrap_or("")),
        installer,
    }))
}

/// Start the installer silently; it closes any running Notes and relaunches the new one.
pub fn launch(update: &Update) -> std::io::Result<()> {
    Command::new(&update.installer)
        .args([
            "/VERYSILENT",
            "/SUPPRESSMSGBOXES",
            "/NORESTART",
            "/SP-",
            "/CLOSEAPPLICATIONS",
        ])
        .spawn()
        .map(drop)
}

/// Debug builds stay offline unless `NOTES_UPDATE_TEST=1`.
pub fn enabled() -> bool {
    !cfg!(debug_assertions) || std::env::var("NOTES_UPDATE_TEST").is_ok_and(|v| v == "1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newer_versions() {
        assert!(is_newer("v0.3.0", "0.2.0"));
        assert!(is_newer("0.2.1", "0.2.0"));
        assert!(is_newer("v1.0.0", "0.9.9"));
        assert!(is_newer("v0.10.0", "0.9.0"));
        assert!(!is_newer("v0.2.0", "0.2.0"));
        assert!(!is_newer("v0.1.9", "0.2.0"));
        assert!(!is_newer("v0.3.0-beta.1", "0.2.0"));
        assert!(!is_newer("nightly", "0.2.0"));
        assert!(!is_newer("v1.2", "0.2.0"));
    }

    #[test]
    fn sums_lookup() {
        let h1 = "A".repeat(64);
        let h2 = "b".repeat(64);
        let text = format!("{h1}  Notes-Setup-0.3.0.exe\r\n{h2} *Notes-0.3.0-portable.zip\n");
        assert_eq!(
            parse_sums(&text, "Notes-Setup-0.3.0.exe"),
            Some("a".repeat(64))
        );
        assert_eq!(parse_sums(&text, "Notes-0.3.0-portable.zip"), Some(h2));
        assert_eq!(parse_sums(&text, "other.exe"), None);
        assert_eq!(
            parse_sums("short  Notes-Setup-0.3.0.exe", "Notes-Setup-0.3.0.exe"),
            None
        );
    }

    #[test]
    fn notes_are_flattened() {
        let body = "## What's Changed\n* Fix a bug by @x in #1\n\n- Another\n**Full Changelog**: https://x";
        assert_eq!(
            clean_notes(body),
            "What's Changed\n\u{2022} Fix a bug by @x in #1\n\u{2022} Another"
        );
    }
}
