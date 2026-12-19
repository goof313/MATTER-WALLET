//! The app's own state: locked, unlocked, or not set up yet.
//!
//! Everything the window does goes through here, so there is one place that
//! knows whether a key is in memory and one place that can take it out again.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use matter_core::keys::SecretKey;
use matter_core::wallet::Wallet;
use tokio::sync::Mutex;

use crate::vault;

/// Lock again after this long untouched. Long enough not to be infuriating,
/// short enough that a wallet left open on a desk does not stay open all day.
pub const IDLE_LOCK: Duration = Duration::from_secs(15 * 60);

pub struct App {
    pub dir: PathBuf,
    inner: Mutex<Unlocked>,
}

#[derive(Default)]
struct Unlocked {
    key: Option<Arc<SecretKey>>,
    /// Shown once, right after a wallet is made, so the words can be written
    /// down and confirmed. Cleared as soon as that is done and never written
    /// anywhere.
    show_once: Option<Vec<String>>,
    last_touched: Option<Instant>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// No wallet on this machine: offer to make or import one.
    Setup,
    /// A wallet exists but is sealed.
    Locked { username: String, address: String },
    /// Open, with the key in memory.
    Open { username: String, address: String },
}

impl App {
    pub fn new(dir: PathBuf) -> Arc<App> {
        Arc::new(App { dir, inner: Mutex::new(Unlocked::default()) })
    }

    pub async fn stage(&self) -> Stage {
        if !vault::exists(&self.dir) {
            return Stage::Setup;
        }
        let (username, address) = vault::peek(&self.dir).unwrap_or_default();
        let mut g = self.inner.lock().await;
        // Idle time is checked here rather than on a timer, so a wallet that
        // nobody is looking at cannot stay open by accident.
        if let (Some(_), Some(t)) = (&g.key, g.last_touched) {
            if t.elapsed() > IDLE_LOCK {
                *g = Unlocked::default();
            }
        }
        if g.key.is_some() {
            Stage::Open { username, address }
        } else {
            Stage::Locked { username, address }
        }
    }

    /// The signing key, if the wallet is open. Touching it keeps it open.
    pub async fn key(&self) -> Option<Arc<SecretKey>> {
        let mut g = self.inner.lock().await;
        if let Some(t) = g.last_touched {
            if t.elapsed() > IDLE_LOCK {
                *g = Unlocked::default();
                return None;
            }
        }
        g.last_touched = Some(Instant::now());
        g.key.clone()
    }

    pub async fn touch(&self) {
        let mut g = self.inner.lock().await;
        if g.key.is_some() {
            g.last_touched = Some(Instant::now());
        }
    }

    pub async fn unlock(&self, password: &str) -> Result<(), vault::VaultErr> {
        let w = vault::open(&self.dir, password)?;
        let mut g = self.inner.lock().await;
        g.key = Some(Arc::new(w.secret_key()));
        g.last_touched = Some(Instant::now());
        Ok(())
    }

    pub async fn lock(&self) {
        *self.inner.lock().await = Unlocked::default();
    }

    /// Make a wallet, seal it, and hold its words for one showing.
    pub async fn create(&self, username: &str, password: &str) -> Result<Vec<String>, vault::VaultErr> {
        let w = Wallet::create().map_err(|e| vault::VaultErr::Io(e.to_string()))?;
        vault::create(&self.dir, username, password, &w)?;
        let words = w.words();
        let mut g = self.inner.lock().await;
        g.key = Some(Arc::new(w.secret_key()));
        g.show_once = Some(words.clone());
        g.last_touched = Some(Instant::now());
        Ok(words)
    }

    /// Bring in an existing wallet from its words.
    pub async fn import(&self, username: &str, password: &str, phrase: &str) -> Result<String, vault::VaultErr> {
        let w = Wallet::from_phrase(phrase).map_err(|e| vault::VaultErr::WeakPassword(e.to_string()))?;
        vault::create(&self.dir, username, password, &w)?;
        let address = w.address().to_string();
        let mut g = self.inner.lock().await;
        g.key = Some(Arc::new(w.secret_key()));
        g.last_touched = Some(Instant::now());
        Ok(address)
    }

    /// The words, once, straight after making a wallet.
    pub async fn words_to_write_down(&self) -> Option<Vec<String>> {
        self.inner.lock().await.show_once.clone()
    }

    /// Called when the person says they have written them down.
    pub async fn forget_words(&self) {
        self.inner.lock().await.show_once = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "app-{}-{tag}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[tokio::test]
    async fn a_fresh_machine_asks_to_set_up_then_opens() {
        let d = tmp("flow");
        let app = App::new(d.clone());
        assert_eq!(app.stage().await, Stage::Setup);

        let words = app.create("goof", "a long enough password").await.unwrap();
        assert_eq!(words.len(), 24);
        assert!(app.words_to_write_down().await.is_some(), "shown once, to write down");
        app.forget_words().await;
        assert!(app.words_to_write_down().await.is_none(), "and not again");

        assert!(matches!(app.stage().await, Stage::Open { .. }));
        app.lock().await;
        assert!(matches!(app.stage().await, Stage::Locked { .. }));
        assert!(app.key().await.is_none(), "locked means no key in memory");

        assert!(app.unlock("wrong password here").await.is_err());
        assert!(app.key().await.is_none());
        app.unlock("a long enough password").await.unwrap();
        assert!(app.key().await.is_some());
        std::fs::remove_dir_all(&d).ok();
    }

    #[tokio::test]
    async fn an_imported_wallet_is_the_same_wallet() {
        let d1 = tmp("i1");
        let made = App::new(d1.clone());
        let words = made.create("goof", "a long enough password").await.unwrap();
        let address = match made.stage().await {
            Stage::Open { address, .. } => address,
            other => panic!("expected it open, got {other:?}"),
        };

        let d2 = tmp("i2");
        let moved = App::new(d2.clone());
        let back = moved.import("goof on laptop", "a different long password", &words.join(" ")).await.unwrap();
        assert_eq!(back, address, "the words carry the account to another machine");
        std::fs::remove_dir_all(&d1).ok();
        std::fs::remove_dir_all(&d2).ok();
    }
}
