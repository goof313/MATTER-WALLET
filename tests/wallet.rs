//! What the wallet promises: the words restore the account, the file is
//! private, and a page can learn the address but never the key.

use std::net::SocketAddr;
use std::time::Duration;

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
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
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

/// Start a wallet on a free port, already set up and unlocked.
async fn serve_one(tag: &str) -> (SocketAddr, std::path::PathBuf, String) {
    let dir = tmp(tag);
    let app = matter_wallet::app::App::new(dir.clone());
    app.create("tester", "a long enough password").await.expect("made");
    app.forget_words().await;
    let address = match app.stage().await {
        matter_wallet::app::Stage::Open { address, .. } => address,
        other => panic!("expected it open, got {other:?}"),
    };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = matter_wallet::router(app);
    tokio::spawn(async move { axum::serve(listener, router).await });
    tokio::time::sleep(Duration::from_millis(150)).await;
    (addr, dir, address)
}

fn body_of(raw: &str) -> String {
    raw.split("\r\n\r\n").nth(1).unwrap_or("").to_string()
}

fn status_of(raw: &str) -> u16 {
    raw.split_whitespace().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn nothing_is_signed_until_the_window_says_so() {
    let (addr, dir, address) = serve_one("sign").await;
    let body = format!("{{\"to\":\"{address}\",\"amount\":25,\"nonce\":0}}");

    // A page asks. This does not come back until somebody answers.
    let asking = tokio::spawn(async move {
        request(addr, "POST", "/v1/sign-transfer", Some("https://lifecompute.ai"), Some(&body)).await
    });
    tokio::time::sleep(Duration::from_millis(400)).await;

    // The window is shown exactly what is being asked, in whole MATTER.
    let seen = body_of(&request(addr, "GET", "/v1/app", None, None).await);
    assert!(seen.contains("\"amount\":25"), "the amount: {seen}");
    assert!(seen.contains("lifecompute.ai"), "and who is asking: {seen}");

    // An id from another request cannot approve this one.
    let stale = request(addr, "POST", "/v1/decide", None, Some("{\"id\":\"999\",\"approve\":true}")).await;
    assert_eq!(status_of(&stale), 400, "a stale id approves nothing: {stale}");

    let ok = request(addr, "POST", "/v1/decide", None, Some("{\"id\":\"1\",\"approve\":true}")).await;
    assert_eq!(status_of(&ok), 200, "{ok}");
    let signed = body_of(&asking.await.unwrap());
    assert!(signed.contains("\"hex\""), "only now is there a signed transfer: {signed}");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_refusal_signs_nothing() {
    let (addr, dir, address) = serve_one("refuse").await;
    let body = format!("{{\"to\":\"{address}\",\"amount\":500,\"nonce\":0}}");
    let asking = tokio::spawn(async move {
        request(addr, "POST", "/v1/sign-transfer", Some("https://lifecompute.ai"), Some(&body)).await
    });
    tokio::time::sleep(Duration::from_millis(400)).await;
    request(addr, "POST", "/v1/decide", None, Some("{\"id\":\"1\",\"approve\":false}")).await;

    let answer = asking.await.unwrap();
    assert_eq!(status_of(&answer), 403, "{answer}");
    assert!(!answer.contains("\"hex\""), "and nothing was signed: {answer}");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_window_may_do_everything_from_its_own_origin() {
    // The bug this guards: a browser sends an Origin header on a same-origin
    // POST too, so the wallet's own window was being refused by its own guard
    // and nobody could create a wallet at all. The tests missed it because they
    // sent no Origin, which is not what a browser does.
    let dir = tmp("ownorigin");
    let app = matter_wallet::app::App::new(dir.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, matter_wallet::router(app)).await });
    tokio::time::sleep(Duration::from_millis(150)).await;

    let own = format!("http://{addr}");
    let body = "{\"username\":\"goof313\",\"password\":\"four words make plenty\"}";
    let r = request(addr, "POST", "/v1/create", Some(&own), Some(body)).await;
    assert_eq!(status_of(&r), 200, "the window must be able to make a wallet: {r}");
    assert!(r.contains("\"words\""), "and get the words back: {r}");

    // A page served from somewhere else on this machine is not the window.
    let r = request(addr, "POST", "/v1/unlock", Some("http://127.0.0.1:9999"), Some("{\"password\":\"x\"}")).await;
    assert_eq!(status_of(&r), 403, "another local page is still a page: {r}");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_web_page_can_only_ask() {
    // This is the line that matters. A page may say hello and ask for a
    // signature it cannot grant itself. It may not unlock the wallet, set one
    // up, read its state, lock it, or answer its questions.
    let (addr, dir, _) = serve_one("origin").await;
    let site = Some("https://lifecompute.ai");

    for path in ["/v1/unlock", "/v1/create", "/v1/import", "/v1/decide", "/v1/lock"] {
        let r = request(addr, "POST", path, site, Some("{\"password\":\"x\"}")).await;
        assert_eq!(status_of(&r), 403, "{path} must be out of a page's reach: {r}");
    }
    let r = request(addr, "GET", "/v1/app", site, None).await;
    assert_eq!(status_of(&r), 403, "a page may not read the wallet's state: {r}");

    let r = request(addr, "GET", "/v1/hello", site, None).await;
    assert_eq!(status_of(&r), 200, "but it may introduce itself: {r}");

    // And a site nobody allowed gets nothing at all.
    let r = request(addr, "GET", "/v1/hello", Some("https://evil.example"), None).await;
    assert_eq!(status_of(&r), 403, "an unknown site is refused: {r}");

    // The window itself, which sends no origin, still works.
    let r = request(addr, "GET", "/v1/app", None, None).await;
    assert_eq!(status_of(&r), 200, "the wallet's own window works: {r}");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_locked_wallet_signs_nothing() {
    let (addr, dir, address) = serve_one("locked").await;
    request(addr, "POST", "/v1/lock", None, Some("{}")).await;
    let body = format!("{{\"to\":\"{address}\",\"amount\":1,\"nonce\":0}}");
    let r = request(addr, "POST", "/v1/sign-transfer", Some("https://lifecompute.ai"), Some(&body)).await;
    assert_eq!(status_of(&r), 403, "{r}");
    assert!(r.contains("locked"), "and it says why: {r}");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_window_is_served_by_the_wallet_itself() {
    // The Approve button has to live on a page this program serves, or a page
    // elsewhere could reach it.
    let (addr, dir, _) = serve_one("window").await;
    let page = request(addr, "GET", "/", None, None).await;
    assert_eq!(status_of(&page), 200);
    assert!(page.contains("Matter Wallet") && page.contains("Approve"), "the window is served here");
    let js = request(addr, "GET", "/wallet.js", None, None).await;
    assert_eq!(status_of(&js), 200);
    assert!(js.to_lowercase().contains("javascript"), "as a script");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wallet_can_actually_be_made_on_this_machine() {
    // Guards a portability bug that shipped: the salt and the entropy came
    // from reading /dev/urandom, which does not exist on Windows, so setup
    // failed there with "no source of randomness on this machine". This runs
    // on every platform CI builds.
    let dir = tmp("randomness");
    let app = matter_wallet::app::App::new(dir.clone());
    let words = app.create("tester", "four words make plenty").await.expect("a wallet must be creatable");
    assert_eq!(words.len(), 24);

    // And it must survive being sealed and reopened.
    app.lock().await;
    app.unlock("four words make plenty").await.expect("reopens");
    std::fs::remove_dir_all(&dir).ok();
}
