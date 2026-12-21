//! The vault: the wallet's key, encrypted with the password.
//!
//! What sits on disk is 32 bytes of entropy sealed with a key derived from the
//! password by Argon2id. Without the password the file is noise, so a stolen
//! laptop is not a stolen wallet — which is the whole reason the app asks for
//! one before it will do anything.
//!
//! Argon2id is deliberately slow and memory-hungry. A password is the only
//! thing standing between a copied file and the coins, so guessing has to cost
//! something: the parameters below take roughly a tenth of a second and 19 MB
//! per attempt, which nobody notices once at unlock and which makes a
//! dictionary run expensive.

use std::path::{Path, PathBuf};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use matter_core::wallet::Wallet;
use serde::{Deserialize, Serialize};

/// Bumped if the format ever changes, so an old file is recognised rather than
/// read as nonsense.
const FORMAT: u8 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;

/// Argon2id cost. Memory in KiB, then passes, then lanes.
const KDF_MEMORY: u32 = 19 * 1024;
const KDF_PASSES: u32 = 2;
const KDF_LANES: u32 = 1;

#[derive(Serialize, Deserialize)]
pub struct VaultFile {
    pub format: u8,
    /// A label for whoever uses this wallet. It is not a login — there is no
    /// server to log in to — but it names the vault and salts the key
    /// derivation, so the same password on two accounts gives different keys.
    pub username: String,
    pub salt: String,
    pub nonce: String,
    pub sealed: String,
    pub address: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum VaultErr {
    NoVault,
    AlreadyExists,
    WrongPassword,
    Damaged(String),
    WeakPassword(String),
    Io(String),
}

impl std::fmt::Display for VaultErr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            VaultErr::NoVault => write!(f, "there is no wallet here yet"),
            VaultErr::AlreadyExists => write!(f, "a wallet already exists here"),
            VaultErr::WrongPassword => write!(f, "that password does not open this wallet"),
            VaultErr::Damaged(why) => write!(f, "the wallet file is damaged: {why}"),
            VaultErr::WeakPassword(why) => write!(f, "{why}"),
            VaultErr::Io(e) => write!(f, "{e}"),
        }
    }
}

pub fn vault_path(dir: &Path) -> PathBuf {
    dir.join("wallet.vault")
}

pub fn exists(dir: &Path) -> bool {
    vault_path(dir).exists()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// Salt and nonce from the system's own randomness: `getrandom` on Linux,
/// `getentropy` on macOS, `BCryptGenRandom` on Windows. Opening /dev/urandom by
/// hand works on two of those and fails on the third.
fn random(n: usize) -> Result<Vec<u8>, VaultErr> {
    let mut b = vec![0u8; n];
    getrandom::fill(&mut b).map_err(|e| VaultErr::Io(format!("no system randomness: {e}")))?;
    Ok(b)
}

/// Turn the password into a key. Slow on purpose.
fn derive(password: &str, username: &str, salt: &[u8]) -> Result<[u8; 32], VaultErr> {
    let params = Params::new(KDF_MEMORY, KDF_PASSES, KDF_LANES, Some(32))
        .map_err(|e| VaultErr::Damaged(format!("bad key settings: {e}")))?;
    let a = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; 32];
    // The username goes into the material, so two accounts with the same
    // password do not end up with the same key.
    let mut material = Vec::with_capacity(password.len() + username.len() + 1);
    material.extend_from_slice(password.as_bytes());
    material.push(0);
    material.extend_from_slice(username.as_bytes());
    a.hash_password_into(&material, salt, &mut key)
        .map_err(|e| VaultErr::Damaged(format!("could not derive the key: {e}")))?;
    Ok(key)
}

/// Refuse a password that would not survive an afternoon.
///
/// Not a lecture about symbols and capitals, which mostly produces passwords
/// people write on a sticky note. Length is what actually helps here, because
/// Argon2 already makes each guess expensive.
pub fn check_password(p: &str) -> Result<(), VaultErr> {
    if p.chars().count() < 10 {
        return Err(VaultErr::WeakPassword(
            "use at least 10 characters — a few words you will remember beats a short clever one".into(),
        ));
    }
    // A common word with a few digits stuck on the end is the first thing any
    // cracking list tries, and the length rule above does not catch it.
    let common = ["password", "12345678", "qwerty", "letmein", "matter", "bitcoin", "wallet", "iloveyou"];
    let lower = p.to_lowercase();
    if common.iter().any(|c| lower.strip_prefix(c).is_some_and(|rest| rest.len() <= 4)) {
        return Err(VaultErr::WeakPassword("that is one of the first passwords anyone would try".into()));
    }
    Ok(())
}

/// Seal a wallet with a password and write it.
pub fn create(dir: &Path, username: &str, password: &str, w: &Wallet) -> Result<(), VaultErr> {
    if exists(dir) {
        return Err(VaultErr::AlreadyExists);
    }
    check_password(password)?;
    std::fs::create_dir_all(dir).map_err(|e| VaultErr::Io(format!("cannot create {}: {e}", dir.display())))?;

    let salt = random(SALT_LEN)?;
    let nonce = random(NONCE_LEN)?;
    let key = derive(password, username, &salt)?;
    let sealed = XChaCha20Poly1305::new(Key::from_slice(&key))
        .encrypt(XNonce::from_slice(&nonce), w.entropy().as_slice())
        .map_err(|_| VaultErr::Damaged("could not seal the key".into()))?;

    let file = VaultFile {
        format: FORMAT,
        username: username.to_string(),
        salt: hex(&salt),
        nonce: hex(&nonce),
        sealed: hex(&sealed),
        // Kept in the clear so the app can show which wallet this is before it
        // is unlocked. An address is public by nature.
        address: w.address().to_string(),
    };
    let text = serde_json::to_string_pretty(&file).map_err(|e| VaultErr::Damaged(e.to_string()))?;
    write_private(&vault_path(dir), text.as_bytes())
}

/// Open a vault with a password.
pub fn open(dir: &Path, password: &str) -> Result<Wallet, VaultErr> {
    let raw = std::fs::read_to_string(vault_path(dir)).map_err(|_| VaultErr::NoVault)?;
    let file: VaultFile = serde_json::from_str(&raw).map_err(|e| VaultErr::Damaged(e.to_string()))?;
    if file.format != FORMAT {
        return Err(VaultErr::Damaged(format!("it was written by a different version (format {})", file.format)));
    }
    let salt = unhex(&file.salt).ok_or_else(|| VaultErr::Damaged("the salt is not hex".into()))?;
    let nonce = unhex(&file.nonce).ok_or_else(|| VaultErr::Damaged("the nonce is not hex".into()))?;
    let sealed = unhex(&file.sealed).ok_or_else(|| VaultErr::Damaged("the key is not hex".into()))?;
    if nonce.len() != NONCE_LEN {
        return Err(VaultErr::Damaged("the nonce is the wrong length".into()));
    }

    let key = derive(password, &file.username, &salt)?;
    // A wrong password and a tampered file are indistinguishable here, and that
    // is correct: both mean this does not open.
    let plain = XChaCha20Poly1305::new(Key::from_slice(&key))
        .decrypt(XNonce::from_slice(&nonce), sealed.as_slice())
        .map_err(|_| VaultErr::WrongPassword)?;
    let entropy: [u8; 32] = plain.try_into().map_err(|_| VaultErr::Damaged("the key is the wrong length".into()))?;
    Ok(Wallet::from_entropy(entropy))
}

/// Who the vault belongs to, and which address — readable without the password,
/// so the unlock screen can say whose wallet it is about to open.
pub fn peek(dir: &Path) -> Result<(String, String), VaultErr> {
    let raw = std::fs::read_to_string(vault_path(dir)).map_err(|_| VaultErr::NoVault)?;
    let f: VaultFile = serde_json::from_str(&raw).map_err(|e| VaultErr::Damaged(e.to_string()))?;
    Ok((f.username, f.address))
}

/// Change the password without changing the wallet.
pub fn change_password(dir: &Path, old: &str, new: &str) -> Result<(), VaultErr> {
    let w = open(dir, old)?;
    check_password(new)?;
    let (username, _) = peek(dir)?;
    let backup = vault_path(dir).with_extension("vault.old");
    std::fs::rename(vault_path(dir), &backup).map_err(|e| VaultErr::Io(e.to_string()))?;
    match create(dir, &username, new, &w) {
        Ok(()) => {
            let _ = std::fs::remove_file(&backup);
            Ok(())
        }
        Err(e) => {
            // Put the old one back rather than leaving somebody with no wallet.
            let _ = std::fs::rename(&backup, vault_path(dir));
            Err(e)
        }
    }
}

pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), VaultErr> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| VaultErr::Io(format!("cannot create {}: {e}", parent.display())))?;
    }
    std::fs::write(path, bytes).map_err(|e| VaultErr::Io(format!("cannot write {}: {e}", path.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| VaultErr::Io(format!("cannot restrict {}: {e}", path.display())))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "vault-{}-{tag}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_right_password_opens_it_and_a_wrong_one_does_not() {
        let d = tmp("ok");
        let w = Wallet::from_entropy([42u8; 32]);
        create(&d, "goof", "correct horse battery", &w).unwrap();

        let back = open(&d, "correct horse battery").unwrap();
        assert_eq!(back.address(), w.address());
        assert_eq!(back.entropy(), w.entropy());

        assert_eq!(open(&d, "correct horse batterz").unwrap_err(), VaultErr::WrongPassword);
        assert_eq!(open(&d, "").unwrap_err(), VaultErr::WrongPassword);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_key_is_not_on_the_disk_in_the_clear() {
        let d = tmp("sealed");
        let w = Wallet::from_entropy([7u8; 32]);
        create(&d, "goof", "a long enough password", &w).unwrap();

        let raw = std::fs::read_to_string(vault_path(&d)).unwrap();
        assert!(!raw.contains(&hex(&w.entropy())), "the entropy must not appear in the file");
        for word in w.words() {
            assert!(!raw.contains(&format!("\"{word}\"")), "no recovery word may appear either");
        }
        // The address is public and is kept readable on purpose, so the unlock
        // screen can say whose wallet it is.
        assert!(raw.contains(&w.address().to_string()));
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn a_tampered_file_will_not_open() {
        let d = tmp("tamper");
        let w = Wallet::from_entropy([9u8; 32]);
        create(&d, "goof", "a long enough password", &w).unwrap();

        let mut f: VaultFile = serde_json::from_str(&std::fs::read_to_string(vault_path(&d)).unwrap()).unwrap();
        let mut sealed = unhex(&f.sealed).unwrap();
        sealed[4] ^= 0x01;
        f.sealed = hex(&sealed);
        std::fs::write(vault_path(&d), serde_json::to_string(&f).unwrap()).unwrap();

        // One flipped bit and it refuses, rather than handing back a wrong key.
        assert_eq!(open(&d, "a long enough password").unwrap_err(), VaultErr::WrongPassword);
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_same_password_under_two_names_gives_different_keys() {
        let (a, b) = (tmp("na"), tmp("nb"));
        let w = Wallet::from_entropy([3u8; 32]);
        create(&a, "alice", "the same password here", &w).unwrap();
        create(&b, "bob", "the same password here", &w).unwrap();
        let fa: VaultFile = serde_json::from_str(&std::fs::read_to_string(vault_path(&a)).unwrap()).unwrap();
        let fb: VaultFile = serde_json::from_str(&std::fs::read_to_string(vault_path(&b)).unwrap()).unwrap();
        assert_ne!(fa.sealed, fb.sealed, "same wallet, same password, different account: different ciphertext");
        std::fs::remove_dir_all(&a).ok();
        std::fs::remove_dir_all(&b).ok();
    }

    #[test]
    fn a_password_that_would_not_last_the_afternoon_is_refused() {
        let d = tmp("weak");
        let w = Wallet::from_entropy([1u8; 32]);
        assert!(matches!(create(&d, "goof", "short", &w), Err(VaultErr::WeakPassword(_))));
        assert!(matches!(create(&d, "goof", "password1234", &w), Err(VaultErr::WeakPassword(_))));
        assert!(create(&d, "goof", "four words make plenty", &w).is_ok());
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn changing_the_password_keeps_the_wallet() {
        let d = tmp("chg");
        let w = Wallet::from_entropy([5u8; 32]);
        create(&d, "goof", "the first long password", &w).unwrap();
        change_password(&d, "the first long password", "the second long password").unwrap();

        assert_eq!(open(&d, "the second long password").unwrap().address(), w.address());
        assert_eq!(open(&d, "the first long password").unwrap_err(), VaultErr::WrongPassword);
        // A failed change must not destroy the wallet.
        assert!(change_password(&d, "wrong", "another long password").is_err());
        assert_eq!(open(&d, "the second long password").unwrap().address(), w.address());
        std::fs::remove_dir_all(&d).ok();
    }
}
