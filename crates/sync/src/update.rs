//! Self-update (phase 4d): find out whether a newer ClassPing exists, and
//! fetch it only when the student asks.
//!
//! The release workflow publishes `latest.json` with a minisign signature
//! made by a key that never leaves CI. The app trusts the manifest only if
//! that signature verifies against the public key compiled into it, and
//! trusts a download only if its SHA-256 matches the signed manifest. A
//! failure at any step (offline, bad signature, wrong hash) leaves the
//! installed app exactly as it was. Nothing installs itself: the verified
//! installer is opened for the student to run.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};

/// Where the signed manifest lives; `<this>.minisig` is its signature.
pub const MANIFEST_URL: &str = "https://classping.space/desktop/native-latest.json";
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_SIGNATURE_BYTES: u64 = 4 * 1024;
/// Generous for a DMG or installer; anything bigger isn't ours.
pub const MAX_DOWNLOAD_BYTES: u64 = 400 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum UpdateError {
    #[error("updates aren't set up in this build")]
    NotConfigured,
    #[error("couldn't reach the update server: {0}")]
    Network(String),
    #[error("the update's signature didn't verify")]
    BadSignature,
    #[error("the update information was unreadable: {0}")]
    BadManifest(String),
    #[error("the download didn't match its signature, so it was deleted")]
    HashMismatch,
    #[error("couldn't save the download: {0}")]
    Disk(String),
}

/// One platform's installer, as the signed manifest lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    pub url: String,
    /// Lowercase hex.
    pub sha256: String,
    pub size: u64,
}

/// A newer release this computer can install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: semver::Version,
    pub notes: String,
    pub download: Download,
}

/// The manifest key for this build's installer.
pub fn platform_key() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows-x64"
    } else {
        "macos"
    }
}

/// Check `manifest` against its minisign `signature` with `public_key`
/// (the base64 key line). Only verified bytes are ever parsed.
pub fn verify(manifest: &[u8], signature: &str, public_key: &str) -> Result<(), UpdateError> {
    let key =
        minisign_verify::PublicKey::from_base64(public_key.trim()).map_err(|_| UpdateError::NotConfigured)?;
    let sig = minisign_verify::Signature::decode(signature).map_err(|_| UpdateError::BadSignature)?;
    key.verify(manifest, &sig, false)
        .map_err(|_| UpdateError::BadSignature)
}

/// Only https links to where releases are published; the hash check is the
/// real guard, this just refuses to fetch from anywhere unexpected.
pub fn allowed_download(raw: &str) -> bool {
    url::Url::parse(raw).is_ok_and(|url| {
        url.scheme() == "https"
            && matches!(
                url.host_str(),
                Some("github.com" | "classping.space" | "www.classping.space")
            )
    })
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The release in a verified manifest, if it is newer than `current` and has
/// an installer for `platform`. `Ok(None)` means "you're up to date".
pub fn newer_release(manifest: &[u8], current: &str, platform: &str) -> Result<Option<Release>, UpdateError> {
    let bad = |m: &str| UpdateError::BadManifest(m.into());
    let value: Value =
        serde_json::from_slice(manifest).map_err(|e| UpdateError::BadManifest(e.to_string()))?;
    let version = value
        .get("version")
        .and_then(Value::as_str)
        .and_then(|v| semver::Version::parse(v).ok())
        .ok_or_else(|| bad("no version"))?;
    let current = semver::Version::parse(current).map_err(|_| bad("this build has no version"))?;
    if version <= current {
        return Ok(None);
    }
    let Some(entry) = value.get("downloads").and_then(|d| d.get(platform)) else {
        return Ok(None); // A release without this platform isn't an update here.
    };
    let url = entry
        .get("url")
        .and_then(Value::as_str)
        .filter(|u| allowed_download(u));
    let sha256 = entry
        .get("sha256")
        .and_then(Value::as_str)
        .filter(|h| is_sha256(h));
    let size = entry
        .get("size")
        .and_then(Value::as_u64)
        .filter(|s| (1..=MAX_DOWNLOAD_BYTES).contains(s));
    let (Some(url), Some(sha256), Some(size)) = (url, sha256, size) else {
        return Err(bad("the download entry is incomplete"));
    };
    let notes = value
        .get("notes")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .take(600)
        .collect();
    Ok(Some(Release {
        version,
        notes,
        download: Download {
            url: url.into(),
            sha256: sha256.into(),
            size,
        },
    }))
}

/// The file name to save `url` as: its last path segment, made safe.
pub fn file_name(url: &str, version: &semver::Version) -> String {
    let last = url::Url::parse(url)
        .ok()
        .and_then(|u| u.path_segments()?.next_back().map(str::to_owned))
        .unwrap_or_default();
    let safe: String = last
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    if safe.is_empty() || safe.starts_with('.') {
        format!("ClassPing-{version}")
    } else {
        safe
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into()
}

fn get_text(agent: &ureq::Agent, url: &str, limit: u64) -> Result<Vec<u8>, UpdateError> {
    let mut response = agent
        .get(url)
        .call()
        .map_err(|e| UpdateError::Network(e.to_string()))?;
    response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|e| UpdateError::Network(e.to_string()))
}

/// Fetch, verify and read the manifest. Blocking: call it off the UI thread.
pub fn check(
    manifest_url: &str,
    public_key: Option<&str>,
    current: &str,
) -> Result<Option<Release>, UpdateError> {
    let key = public_key
        .filter(|k| !k.trim().is_empty())
        .ok_or(UpdateError::NotConfigured)?;
    let agent = agent();
    let manifest = get_text(&agent, manifest_url, MAX_MANIFEST_BYTES)?;
    let signature = get_text(&agent, &format!("{manifest_url}.minisig"), MAX_SIGNATURE_BYTES)?;
    let signature = String::from_utf8(signature).map_err(|_| UpdateError::BadSignature)?;
    verify(&manifest, &signature, key)?;
    newer_release(&manifest, current, platform_key())
}

/// Copy `reader` to `dest` while hashing it; the file is only kept (renamed
/// from a `.part`) when size and SHA-256 both match `expected`.
pub fn save_verified(
    mut reader: impl Read,
    dest: &Path,
    expected: &Download,
) -> Result<PathBuf, UpdateError> {
    let part = dest.with_extension("part");
    let result = (|| {
        let mut file = std::fs::File::create(&part).map_err(|e| UpdateError::Disk(e.to_string()))?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| UpdateError::Network(e.to_string()))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > expected.size {
                return Err(UpdateError::HashMismatch);
            }
            hasher.update(&buf[..n]);
            std::io::Write::write_all(&mut file, &buf[..n]).map_err(|e| UpdateError::Disk(e.to_string()))?;
        }
        let digest: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if total != expected.size || digest != expected.sha256 {
            return Err(UpdateError::HashMismatch);
        }
        std::fs::rename(&part, dest).map_err(|e| UpdateError::Disk(e.to_string()))?;
        Ok(dest.to_path_buf())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// Download the installer into `dir` and verify it. Blocking.
pub fn download(release: &Release, dir: &Path) -> Result<PathBuf, UpdateError> {
    if !allowed_download(&release.download.url) {
        return Err(UpdateError::BadManifest("unexpected download host".into()));
    }
    std::fs::create_dir_all(dir).map_err(|e| UpdateError::Disk(e.to_string()))?;
    let dest = dir.join(file_name(&release.download.url, &release.version));
    // Recheck cached bytes before reuse: the file may have changed since the
    // previous process verified it. This also avoids a large download on
    // every launch when an update is waiting to be installed.
    if cached_file_matches(&dest, &release.download) {
        return Ok(dest);
    }
    if dest.exists() {
        std::fs::remove_file(&dest).map_err(|e| UpdateError::Disk(e.to_string()))?;
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15 * 60)))
        .build()
        .into();
    let response = agent
        .get(&release.download.url)
        .call()
        .map_err(|e| UpdateError::Network(e.to_string()))?;
    let reader = response
        .into_body()
        .into_with_config()
        .limit(release.download.size + 1)
        .reader();
    save_verified(reader, &dest, &release.download)
}

fn cached_file_matches(path: &Path, expected: &Download) -> bool {
    let Ok(file) = std::fs::File::open(path) else {
        return false;
    };
    if !file.metadata().is_ok_and(|m| m.len() == expected.size) {
        return false;
    }
    let mut reader = std::io::BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let Ok(n) = reader.read(&mut buf) else {
            return false;
        };
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    format!("{:x}", hasher.finalize()) == expected.sha256
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Keys {
        public: String,
        secret: minisign::SecretKey,
    }

    fn keys() -> Keys {
        let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        Keys {
            public: pair.pk.to_base64(),
            secret: pair.sk,
        }
    }

    fn sign(keys: &Keys, data: &[u8]) -> String {
        minisign::sign(None, &keys.secret, std::io::Cursor::new(data), None, None)
            .unwrap()
            .into_string()
    }

    fn manifest(version: &str) -> Vec<u8> {
        serde_json::json!({
            "version": version,
            "notes": "Reminders and the tray.",
            "downloads": {
                "macos": {
                    "url": "https://github.com/perzival-22/ClassPing_Rust/releases/download/v0.2.0/ClassPing-0.2.0-macOS.dmg",
                    "sha256": "a".repeat(64),
                    "size": 1234
                }
            }
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn only_a_signature_from_our_key_over_these_exact_bytes_verifies() {
        let ours = keys();
        let body = manifest("0.2.0");
        let sig = sign(&ours, &body);
        assert_eq!(verify(&body, &sig, &ours.public), Ok(()));
        let mut tampered = body.clone();
        tampered[5] ^= 1;
        assert_eq!(
            verify(&tampered, &sig, &ours.public),
            Err(UpdateError::BadSignature)
        );
        let theirs = keys();
        assert_eq!(
            verify(&body, &sign(&theirs, &body), &ours.public),
            Err(UpdateError::BadSignature)
        );
        assert_eq!(
            verify(&body, "junk", &ours.public),
            Err(UpdateError::BadSignature)
        );
        assert_eq!(verify(&body, &sig, "not a key"), Err(UpdateError::NotConfigured));
    }

    #[test]
    fn only_a_newer_version_with_this_platform_is_offered() {
        let release = newer_release(&manifest("0.2.0"), "0.1.0", "macos")
            .unwrap()
            .unwrap();
        assert_eq!(release.version, semver::Version::new(0, 2, 0));
        assert_eq!(release.download.size, 1234);
        assert_eq!(newer_release(&manifest("0.1.0"), "0.1.0", "macos"), Ok(None));
        assert_eq!(newer_release(&manifest("0.0.9"), "0.1.0", "macos"), Ok(None));
        assert_eq!(
            newer_release(&manifest("0.2.0"), "0.1.0", "windows-x64"),
            Ok(None)
        );
        assert!(newer_release(b"{}", "0.1.0", "macos").is_err());
        let mut bad: Value = serde_json::from_slice(&manifest("0.2.0")).unwrap();
        bad["downloads"]["macos"]["url"] = "http://evil.example/x.dmg".into();
        assert!(newer_release(bad.to_string().as_bytes(), "0.1.0", "macos").is_err());
    }

    #[test]
    fn downloads_are_https_from_release_hosts_with_safe_names() {
        assert!(allowed_download(
            "https://github.com/a/b/releases/download/v1/x.dmg"
        ));
        assert!(!allowed_download("http://github.com/x.dmg"));
        assert!(!allowed_download("https://github.com.evil.example/x.dmg"));
        let v = semver::Version::new(0, 2, 0);
        assert_eq!(
            file_name("https://github.com/a/ClassPing-0.2.0-macOS.dmg", &v),
            "ClassPing-0.2.0-macOS.dmg"
        );
        // A sneaky name can't climb out of the folder or hide as a dotfile.
        assert_eq!(
            file_name("https://github.com/a/..%2F..%2Fetc", &v),
            "ClassPing-0.2.0"
        );
    }

    #[test]
    fn a_download_is_kept_only_when_its_hash_and_size_match() {
        let dir = std::env::temp_dir().join(format!("classping-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let body = b"installer bytes";
        let digest: String = Sha256::digest(body).iter().map(|b| format!("{b:02x}")).collect();
        let good = Download {
            url: String::new(),
            sha256: digest,
            size: body.len() as u64,
        };
        let dest = dir.join("ClassPing.dmg");
        assert_eq!(save_verified(&body[..], &dest, &good).unwrap(), dest);
        assert_eq!(std::fs::read(&dest).unwrap(), body);
        assert!(cached_file_matches(&dest, &good));
        std::fs::write(&dest, b"installer bytez").unwrap();
        assert!(!cached_file_matches(&dest, &good));
        let other = dir.join("Other.dmg");
        let wrong = Download {
            sha256: "0".repeat(64),
            ..good.clone()
        };
        assert_eq!(
            save_verified(&body[..], &other, &wrong),
            Err(UpdateError::HashMismatch)
        );
        let short = Download { size: 3, ..good };
        assert_eq!(
            save_verified(&body[..], &other, &short),
            Err(UpdateError::HashMismatch)
        );
        assert!(
            !other.exists() && !other.with_extension("part").exists(),
            "nothing is left behind"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
