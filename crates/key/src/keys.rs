//! The two keys updates are signed with, and the signing. The files are minisign's own: the secret one is locked with the password.
use minisign::{KeyPair, SecretKeyBox};
use std::io::{Cursor, Error, Result};
use std::path::{Path, PathBuf};

pub const MAIN: &str = "rune.key";
pub const BACKUP: &str = "rune-backup.key";
pub const SHORTEST: usize = 10;

fn bad(e: impl std::fmt::Display) -> Error { Error::other(e.to_string()) }
/// A file that must not be there yet: a key is never written over.
fn put(path: &Path, text: &str) -> Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()
}

/// Makes both keys in `folder` and writes their public halves to `public`, one a line.
pub fn make(folder: &Path, public: &Path, password: &str) -> Result<()> {
    std::fs::create_dir_all(folder)?;
    let files = [MAIN, BACKUP].map(|n| folder.join(n));
    if let Some(f) = files.iter().find(|f| f.exists()) { return Err(Error::new(std::io::ErrorKind::AlreadyExists, f.display().to_string())); }
    let mut all = String::new();
    for f in &files {
        let k = KeyPair::generate_encrypted_keypair(Some(password.into())).map_err(bad)?;
        let locked = k.sk.to_box(Some("Rune: the secret half. Never send it to anyone.")).map_err(bad)?.to_string();
        // It opens again before it counts.
        open(&locked, password)?;
        put(f, &locked)?;
        all += &format!("{}\n", k.pk.to_base64());
    }
    std::fs::write(public, all)
}
fn open(locked: &str, password: &str) -> Result<minisign::SecretKey> { SecretKeyBox::from_string(locked).map_err(bad)?.into_secret_key(Some(password.into())).map_err(bad) }

/// The manifest's signature by the key in `file`.
pub fn sign(file: &Path, password: &str, manifest: &[u8]) -> Result<String> {
    let sk = open(&std::fs::read_to_string(file)?, password)?;
    let pk = minisign::PublicKey::from_secret_key(&sk).map_err(bad)?;
    let s = minisign::sign(Some(&pk), &sk, Cursor::new(manifest), Some("Rune update"), Some("Rune update")).map_err(bad)?;
    Ok(s.to_string())
}
/// Where the keys lie: Documents\Rune-Keys, or RUNE_KEYS (the backup's own drive).
pub fn folder() -> PathBuf {
    std::env::var_os("RUNE_KEYS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join("Documents").join("Rune-Keys"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_key_signs_for_its_public_half_and_opens_with_its_password_alone() {
        let d = std::env::temp_dir().join(format!("rune-keys-{}", std::process::id()));
        let public = d.join("public.txt");
        make(&d, &public, "correct horse").unwrap();
        assert!(make(&d, &public, "another one").is_err(), "never written over");
        let keys = std::fs::read_to_string(&public).unwrap();
        let keys: Vec<&str> = keys.lines().collect();
        assert!(keys.len() == 2 && keys[0] != keys[1]);
        let text = b"{}";
        for (n, f) in [MAIN, BACKUP].iter().enumerate() {
            let s = sign(&d.join(f), "correct horse", text).unwrap();
            assert!(rune_share::update::signed_by(&[keys[n]], text, &s) && !rune_share::update::signed_by(&[keys[1 - n]], text, &s));
            assert!(!rune_share::update::signed_by(&[keys[n]], b"{ }", &s));
        }
        assert!(sign(&d.join(MAIN), "wrong", text).is_err());
        std::fs::remove_dir_all(d).unwrap();
    }
}
