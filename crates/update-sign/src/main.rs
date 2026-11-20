//! Release tool for ClassPing's self-update (phase 4d). Never shipped.
//!
//! ```text
//! update-sign keygen <dir>
//!     Make the signing key pair. The secret key is encrypted with
//!     $CLASSPING_UPDATE_KEY_PASSWORD; prints the public key to build into
//!     the app. Refuses to overwrite an existing key.
//! update-sign manifest <out.json> <version> <notes> <platform>=<file>=<url>...
//!     Write latest.json with each installer's size and SHA-256.
//! update-sign sign <file>
//!     Write <file>.minisig with the secret key in $CLASSPING_UPDATE_SECRET_KEY
//!     (the key file's text) and $CLASSPING_UPDATE_KEY_PASSWORD.
//! ```

use std::io::Read;
use std::path::Path;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

type Result<T> = std::result::Result<T, String>;

fn env(name: &str) -> Result<String> {
    std::env::var(name)
        .ok()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| format!("set {name}"))
}

fn keygen(dir: &Path, password: String) -> Result<String> {
    let secret_path = dir.join("classping-update.key");
    let public_path = dir.join("classping-update.pub");
    if secret_path.exists() || public_path.exists() {
        return Err(format!(
            "{} already has a key; refusing to replace it",
            dir.display()
        ));
    }
    let pair = minisign::KeyPair::generate_encrypted_keypair(Some(password)).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let secret = pair
        .sk
        .to_box(Some("ClassPing update signing key"))
        .map_err(|e| e.to_string())?;
    std::fs::write(&secret_path, secret.to_string()).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&secret_path, std::fs::Permissions::from_mode(0o600));
    }
    let public = pair.pk.to_box().map_err(|e| e.to_string())?;
    std::fs::write(&public_path, public.to_string()).map_err(|e| e.to_string())?;
    Ok(pair.pk.to_base64())
}

/// Size and lowercase-hex SHA-256 of a stream.
fn digest(mut reader: impl Read) -> Result<(u64, String)> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        size += n as u64;
        hasher.update(&buf[..n]);
    }
    Ok((
        size,
        hasher.finalize().iter().map(|b| format!("{b:02x}")).collect(),
    ))
}

/// latest.json for `version`, from `platform=file=url` entries.
fn manifest(
    version: &str,
    notes: &str,
    entries: &[String],
    open: impl Fn(&str) -> Result<std::fs::File>,
) -> Result<Value> {
    let mut downloads = Map::new();
    for entry in entries {
        let mut parts = entry.splitn(3, '=');
        let (Some(platform), Some(file), Some(url)) = (parts.next(), parts.next(), parts.next()) else {
            return Err(format!("expected platform=file=url, got {entry}"));
        };
        let (size, sha256) = digest(open(file)?)?;
        downloads.insert(
            platform.into(),
            json!({ "url": url, "sha256": sha256, "size": size }),
        );
    }
    if downloads.is_empty() {
        return Err("no downloads given".into());
    }
    Ok(json!({ "version": version, "notes": notes, "downloads": downloads }))
}

fn sign(file: &Path, secret: &str, password: String) -> Result<()> {
    let sk_box = minisign::SecretKeyBox::from_string(secret).map_err(|e| e.to_string())?;
    let sk = sk_box
        .into_secret_key(Some(password))
        .map_err(|e| e.to_string())?;
    let data = std::fs::File::open(file).map_err(|e| e.to_string())?;
    let sig = minisign::sign(None, &sk, data, Some("ClassPing update manifest"), None)
        .map_err(|e| e.to_string())?;
    let out = format!("{}.minisig", file.display());
    std::fs::write(&out, sig.into_string()).map_err(|e| e.to_string())
}

fn run(args: &[String]) -> Result<()> {
    match args {
        [cmd, dir] if cmd == "keygen" => {
            let public = keygen(Path::new(dir), env("CLASSPING_UPDATE_KEY_PASSWORD")?)?;
            println!("Public key (build into the app as CLASSPING_UPDATE_PUBLIC_KEY):\n{public}");
            Ok(())
        }
        [cmd, out, version, notes, entries @ ..] if cmd == "manifest" => {
            let value = manifest(version, notes, entries, |f| std::fs::File::open(f).map_err(|e| format!("{f}: {e}")))?;
            std::fs::write(out, format!("{value:#}\n")).map_err(|e| e.to_string())
        }
        [cmd, file] if cmd == "sign" => sign(
            Path::new(file),
            &env("CLASSPING_UPDATE_SECRET_KEY")?,
            env("CLASSPING_UPDATE_KEY_PASSWORD")?,
        ),
        _ => Err("usage: update-sign keygen <dir> | manifest <out> <version> <notes> <platform=file=url>... | sign <file>".into()),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(error) = run(&args) {
        eprintln!("update-sign: {error}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keygen_then_sign_produces_what_the_app_accepts() {
        let dir = std::env::temp_dir().join(format!("classping-update-sign-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let password = || "correct horse".to_string();
        let public = keygen(&dir, password()).unwrap();
        assert!(keygen(&dir, password()).is_err(), "never replaces a key");

        let installer = dir.join("ClassPing-0.2.0-macOS.dmg");
        std::fs::write(&installer, b"dmg bytes").unwrap();
        let entry = format!(
            "macos={}=https://github.com/perzival-22/ClassPing_Rust/releases/download/v0.2.0/ClassPing-0.2.0-macOS.dmg",
            installer.display()
        );
        let value = manifest("0.2.0", "Notes", &[entry], |f| {
            std::fs::File::open(f).map_err(|e| e.to_string())
        })
        .unwrap();
        let latest = dir.join("latest.json");
        std::fs::write(&latest, value.to_string()).unwrap();
        let secret = std::fs::read_to_string(dir.join("classping-update.key")).unwrap();
        assert!(
            sign(&latest, &secret, "wrong".into()).is_err(),
            "the password is required"
        );
        sign(&latest, &secret, password()).unwrap();

        let body = std::fs::read(&latest).unwrap();
        let sig = std::fs::read_to_string(dir.join("latest.json.minisig")).unwrap();
        classping_sync::update::verify(&body, &sig, &public).unwrap();
        let release = classping_sync::update::newer_release(&body, "0.1.0", "macos")
            .unwrap()
            .unwrap();
        assert_eq!(release.download.size, 9);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
