//! Matter Wallet.
//!
//! Double-click it. It opens your browser on a page it serves itself, and
//! everything happens there: making a wallet, importing one, unlocking it, and
//! approving anything that asks to be signed.
//!
//! It is a local program with a web page for a face, not a website. Nothing it
//! shows comes from anywhere but this machine, and the key never leaves it.
//!
//! There are command-line options, but you never need one.

// No console window when it is double-clicked on Windows. Anyone who wants the
// messages can run it from a terminal, where they still appear.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use matter_wallet::app::App;
use matter_wallet::{serve, vault};

const DEFAULT_PORT: u16 = 30335;

fn default_dir() -> PathBuf {
    // Where the platform expects an app to keep things, so backups and sync
    // tools find it where they look.
    if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join("MatterWallet")
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Library/Application Support/MatterWallet")
    } else {
        std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(".")).join(".matter-wallet")
    }
}

/// Open the page the way the platform opens anything.
fn open_browser(url: &str) {
    let r = if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else if cfg!(windows) {
        std::process::Command::new("cmd").args(["/C", "start", "", url]).spawn()
    } else {
        std::process::Command::new("xdg-open").arg(url).spawn()
    };
    if r.is_err() {
        println!("Open this in your browser: {url}");
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

/// Write a line to the log beside the wallet, and to the console if there is
/// one.
///
/// On Windows this runs without a console so that no black window flashes up
/// when it is double-clicked — which also means a failure at startup is
/// invisible, with nothing on screen and nothing to read. The log is what makes
/// it visible again. It is written before anything that can fail.
fn note(dir: &Path, line: &str) {
    println!("{line}");
    let path = log_path(dir);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "{line}");
    }
}

fn log_path(dir: &Path) -> PathBuf {
    dir.join("matter-wallet.log")
}

/// Stamp each run so an old failure is not mistaken for today's.
fn stamp() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("[run at unix {secs}]")
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("Matter Wallet {}", env!("CARGO_PKG_VERSION"));
        println!();
        println!("Run it with no arguments: it opens your browser and takes it from there.");
        println!();
        println!("  --dir PATH        keep the wallet somewhere else");
        println!("  --port N          serve on another port (default {DEFAULT_PORT})");
        println!("  --no-open         do not open a browser");
        println!("  --forgot-password what to do (nothing good; the 24 words are the way back)");
        return;
    }
    if args.iter().any(|a| a == "--forgot-password") {
        println!("There is no password reset, and that is on purpose: a reset anyone could use");
        println!("would be a reset a thief could use. The 24 words you wrote down when you made");
        println!("the wallet are the way back in. Move the old wallet file aside and import them.");
        println!();
        println!("The file is at: {}", vault::vault_path(&default_dir()).display());
        return;
    }

    let dir = flag(&args, "--dir").map(PathBuf::from).unwrap_or_else(default_dir);
    let port: u16 = flag(&args, "--port").and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT);
    // Loopback only, and not optional. This program holds a key and approves
    // signing in its own window; nothing off this machine should be able to
    // reach it at all.
    let addr = SocketAddr::from(([127, 0, 0, 1], port));

    note(&dir, &format!("\n{} matter-wallet {}", stamp(), env!("CARGO_PKG_VERSION")));

    let app = App::new(dir.clone());
    let rt = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => {
            note(&dir, &format!("could not start: {e}"));
            std::process::exit(1);
        }
    };

    rt.block_on(async move {
        let url = format!("http://{addr}");
        note(&dir, "Matter Wallet");
        note(&dir, &format!("  wallet files: {}", dir.display()));
        note(&dir, &format!("  window:       {url}"));
        if vault::exists(&dir) {
            note(&dir, "  this wallet is locked; unlock it in the window");
        } else {
            note(&dir, "  no wallet here yet; the window will walk you through making one");
        }
        // Bind before opening anything. Then the port is already accepting
        // when the browser is told about it, rather than a moment later and
        // with luck.
        let listener = match tokio::net::TcpListener::bind(addr).await {
            Ok(l) => l,
            Err(e) => {
                note(&dir, &format!("could not listen on {addr}: {e}"));
                note(&dir, &format!("another copy may already be running — try its window at {url}"));
                note(&dir, &format!("or start it on a different port: matter-wallet --port {}", port + 1));
                std::process::exit(1);
            }
        };
        if !args.iter().any(|a| a == "--no-open") {
            open_browser(&url);
        }
        if let Err(e) = serve::serve_on(listener, app).await {
            note(&dir, &format!("stopped serving: {e}"));
            std::process::exit(1);
        }
        note(&dir, "stopped");
    });
}
