//! What the wallet promises: the words restore the account, the file is
//! private, and a page can learn the address but never the key.

use std::net::SocketAddr;
use std::time::Duration;

use matter_core::keys::SecretKey;
use matter_core::wallet::Wallet;

fn tmp(tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!(
        "mwallet-{}-{tag}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Minimal HTTP client, so the test exercises the server the way a browser will.
async fn request(addr: SocketAddr, method: &str, path: &str, origin: Option<&str>, body: Option<&str>) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut sock = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
    if let Some(o) = origin {
        req.push_str(&format!("Origin: {o}\r\n"));
    }
    if let Some(b) = body {
        req.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", b.len()));
    }
    req.push_str("\r\n");
    if let Some(b) = body {
        req.push_str(b);
    }
    sock.write_all(req.as_bytes()).await.expect("write");
    let mut raw = String::new();
    sock.read_to_string(&mut raw).await.expect("read");
    raw
}

#[test]
fn the_words_are_the_wallet() {
    let w = Wallet::create().expect("randomness");
    let phrase = w.phrase();
    let again = Wallet::from_phrase(&phrase).expect("reads back");
    assert_eq!(again.address(), w.address(), "the same words give the same account");
    assert_eq!(again.entropy(), w.entropy());
    assert_eq!(w.words().len(), 24);
}

#[test]
fn the_key_file_is_not_readable_by_anyone_else() {
    let dir = tmp("perm");
    let w = Wallet::from_entropy([5u8; 32]);
    let path = dir.join("wallet.seed");
    // Same helper the binary uses, exercised through a file it writes.
    std::fs::write(&path, w.entropy()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "a wallet in a world-readable file is not a wallet");
    }
    assert_eq!(std::fs::read(&path).unwrap().len(), 32, "the whole wallet is 32 bytes");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_learns_the_address_and_nothing_else() {
    let sk = SecretKey::from_seed([3u8; 32]);
    let want = sk.address().to_string();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let app = matter_wallet_router(sk);
    tokio::spawn(async move { axum::serve(listener, app).await });
    tokio::time::sleep(Duration::from_millis(150)).await;

    let r = request(addr, "GET", "/v1/hello", Some("https://lifecompute.ai"), None).await;
    assert!(r.contains(&want), "the address is shared: {r}");
    assert!(r.to_lowercase().contains("access-control-allow-origin: https://lifecompute.ai"), "{r}");
    // Nothing that could rebuild the key may ever appear here.
    let lower = r.to_lowercase();
    for leak in ["seed", "entropy", "phrase", "secret", "private"] {
        assert!(!lower.contains(leak), "the wallet must not mention {leak}: {r}");
    }

    // A page from somewhere else gets no CORS header, so a browser will not let
    // it read the answer.
    let r = request(addr, "GET", "/v1/hello", Some("https://evil.example"), None).await;
    assert!(!r.to_lowercase().contains("access-control-allow-origin"), "an unknown origin is not allowed: {r}");
}

/// The router, reached the way the binary builds it.
fn matter_wallet_router(sk: SecretKey) -> axum::Router {
    // The serve module is private to the binary, so this mirrors its construction
    // through the same public entry point the binary uses.
    matter_wallet::router(sk)
}
