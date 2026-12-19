//! Where the wallet keeps its key, and how it is written to disk.
//!
//! The whole wallet is 32 bytes. Everything else — the address, the signing
//! key, the 24 words — is derived from them, so those 32 bytes are the only
//! thing that has to survive, and the only thing worth protecting.

use std::path::{Path, PathBuf};

use matter_core::keys::{Address, SecretKey};
use matter_core::wallet::Wallet;

pub fn default_dir() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join(".matter-wallet")
}

pub fn key_path(dir: &Path) -> PathBuf {
    dir.join("wallet.seed")
}

/// Write a file only this user can read. A wallet in a world-readable file is
/// not a wallet.
pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    std::fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("cannot restrict {}: {e}", path.display()))?;
    }
    Ok(())
}

pub fn save(dir: &Path, w: &Wallet) -> Result<(), String> {
    write_private(&key_path(dir), &w.entropy())
}

pub fn load(dir: &Path) -> Result<Wallet, String> {
    let p = key_path(dir);
    let raw = std::fs::read(&p).map_err(|_| format!("no wallet in {} — run: matter-wallet new", dir.display()))?;
    let e: [u8; 32] = raw.try_into().map_err(|_| format!("{} is not a 32-byte wallet", p.display()))?;
    Ok(Wallet::from_entropy(e))
}

pub fn address(dir: &Path) -> Result<Address, String> {
    Ok(load(dir)?.address())
}

pub fn secret_key(dir: &Path) -> Result<SecretKey, String> {
    Ok(load(dir)?.secret_key())
}

/// Print the phrase in numbered columns, which is how somebody copies 24 words
/// onto paper without losing their place.
pub fn show_phrase(w: &Wallet) {
    let words = w.words();
    println!("\nWrite these 24 words down, in order, and keep them somewhere safe.");
    println!("They are the only way to recover this wallet. Anyone who has them has your coins.\n");
    let rows = words.len() / 4;
    for r in 0..rows {
        let mut line = String::new();
        for c in 0..4 {
            let i = c * rows + r;
            line.push_str(&format!("{:>3}. {:<12}", i + 1, words[i]));
        }
        println!("  {}", line.trim_end());
    }
    println!();
}
