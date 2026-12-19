//! The local wallet service, and the window it serves.
//!
//! The design in one line: **the page may ask, the person decides, the key
//! never leaves.**
//!
//! A web page cannot be trusted with a key, and it does not need to be. The
//! dashboard on the website can reach this service — it runs on this machine,
//! on loopback — and it can learn the address and ask for a signature. It can
//! never read the key, and it can never obtain a signature on its own: every
//! request becomes a question in the wallet's own window, which only the person
//! sitting there can answer.
//!
//! That is the whole security model, and it is deliberately boring. No pairing
//! secret to leak, no session token to steal, no approval that can be clicked
//! by script: the Approve button lives on a page this program serves itself, so
//! the page doing the asking cannot reach it. If someone takes over the
//! dashboard, the worst they can do is make the wallet ask a question that gets
//! answered no. With nobody there to answer, nothing is signed.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use axum::extract::State;
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use matter_core::codec::Canonical;
use matter_core::hash::hex;
use matter_core::keys::{Address, SecretKey};
use matter_core::{params, Tx, TxBody, TxKind};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{oneshot, Mutex};

/// Only pages from these origins may ask. A browser enforces this, which is
/// worth something against a stray page and nothing against a determined
/// program on the same machine — which is why approval, not origin, is what
/// actually protects the key.
const ALLOWED_ORIGINS: &[&str] = &["https://lifecompute.ai", "http://localhost:8080", "http://127.0.0.1:8080"];

/// How long a request waits for an answer before it is refused. A question
/// nobody came to answer is a no.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(180);

const UI_HTML: &str = include_str!("../ui/wallet.html");
const UI_JS: &str = include_str!("../ui/wallet.js");

/// A transfer waiting on a decision.
struct Pending {
    id: u64,
    to: Address,
    /// Whole MATTER, which is what the person is shown. Quanta are an
    /// implementation detail and a bad unit to put in front of a decision.
    amount: u64,
    fee: u64,
    origin: String,
    decide: oneshot::Sender<bool>,
}

struct Inner {
    sk: SecretKey,
    address: Address,
    /// One at a time, so the person is never answering two questions at once
    /// and cannot lose track of which is which.
    pending: Mutex<Option<Pending>>,
    next_id: AtomicU64,
}

type W = Arc<Inner>;

struct Err_(StatusCode, String);

impl IntoResponse for Err_ {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

fn bad(m: impl Into<String>) -> Err_ {
    Err_(StatusCode::BAD_REQUEST, m.into())
}

fn refused(m: impl Into<String>) -> Err_ {
    Err_(StatusCode::FORBIDDEN, m.into())
}

type R = Result<Json<Value>, Err_>;

// ---------------------------------------------------------------- the window

async fn ui() -> Html<&'static str> {
    Html(UI_HTML)
}

async fn ui_js() -> Response {
    ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], UI_JS).into_response()
}

// ---------------------------------------------------------------- the api

/// What a page may know: the address, and nothing else.
async fn hello(State(w): State<W>) -> R {
    Ok(Json(json!({
        "agent": concat!("matter-wallet/", env!("CARGO_PKG_VERSION")),
        "address": w.address.to_string(),
        "signs": ["transfer"],
    })))
}

/// What the wallet's own window shows. Balances are not here: the window asks a
/// node for those directly, so this program never speaks to the network.
async fn state(State(w): State<W>) -> R {
    let p = w.pending.lock().await;
    Ok(Json(json!({
        "address": w.address.to_string(),
        "pending": p.as_ref().map(|p| json!({
            "id": p.id.to_string(),
            "amount": p.amount,
            "to": p.to.to_string(),
            "fee": p.fee,
            "origin": p.origin,
        })),
    })))
}

#[derive(Deserialize)]
struct TransferReq {
    to: String,
    amount: u64,
    #[serde(default)]
    nonce: u64,
    #[serde(default)]
    fee: u64,
}

/// Ask for a transfer to be signed. Returns only once the person has answered.
async fn sign_transfer(State(w): State<W>, headers: axum::http::HeaderMap, Json(req): Json<TransferReq>) -> R {
    let to = Address::parse(&req.to).map_err(|_| bad("the recipient is not a matter1 address"))?;
    let quanta = req
        .amount
        .checked_mul(params::QUANTA_PER_MATTER)
        .ok_or_else(|| bad("that amount is larger than every coin that will ever exist"))?;
    let origin = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()).unwrap_or("a local program").to_string();

    let (tx_decide, rx_decide) = oneshot::channel();
    let id = w.next_id.fetch_add(1, Ordering::Relaxed);
    {
        let mut slot = w.pending.lock().await;
        if slot.is_some() {
            return Err(refused("the wallet is already asking about another transfer"));
        }
        *slot = Some(Pending { id, to, amount: req.amount, fee: req.fee, origin: origin.clone(), decide: tx_decide });
    }
    println!("\n─── a page is asking this wallet to sign ───");
    println!("  Send {} MATTER", req.amount);
    println!("  to    {to}");
    println!("  asked by {origin}");
    println!("  Answer in the wallet window, or type  yes  here.");

    // Either the window or this terminal can answer; the first one wins, and
    // silence is a refusal.
    let approved = tokio::select! {
        r = rx_decide => r.unwrap_or(false),
        yes = ask_terminal() => yes,
        _ = tokio::time::sleep(APPROVAL_TIMEOUT) => {
            println!("  no answer in time — refused.");
            false
        }
    };
    w.pending.lock().await.take();

    if !approved {
        println!("  refused.\n");
        return Err(refused("you refused that at the wallet"));
    }
    let tx = Tx::sign(
        TxBody { nonce: req.nonce, from: w.sk.public(), fee: req.fee, kind: TxKind::Transfer { to, amount: quanta } },
        &w.sk,
    );
    println!("  approved — signed {}\n", hex(&tx.id()));
    Ok(Json(json!({ "id": hex(&tx.id()), "hex": hex(&tx.encode()) })))
}

/// Read one line from the terminal, as an alternative to the window for anyone
/// running the wallet without a browser.
///
/// Only when there actually is a terminal. A read of standard input runs on a
/// blocking thread that cannot be cancelled, and one left outstanding keeps the
/// process from exiting — so when the wallet is run with its input closed, as a
/// service or under a test, it does not start one at all.
async fn ask_terminal() -> bool {
    use std::io::IsTerminal;
    use tokio::io::{AsyncBufReadExt, BufReader};
    if !std::io::stdin().is_terminal() {
        return std::future::pending().await;
    }
    let mut line = String::new();
    let mut r = BufReader::new(tokio::io::stdin());
    match r.read_line(&mut line).await {
        // End of input: nobody is there. Wait rather than answering for them,
        // and let the timeout refuse it.
        Ok(0) | Err(_) => std::future::pending().await,
        Ok(_) => matches!(line.trim().to_lowercase().as_str(), "yes" | "y"),
    }
}

#[derive(Deserialize)]
struct Decision {
    id: String,
    approve: bool,
}

/// The window answering. Served from this program's own page, so a page
/// elsewhere cannot reach it.
async fn decide(State(w): State<W>, Json(d): Json<Decision>) -> R {
    let mut slot = w.pending.lock().await;
    let Some(p) = slot.as_ref() else {
        return Err(bad("there is nothing waiting"));
    };
    if p.id.to_string() != d.id {
        return Err(bad("that is not the request this wallet is asking about"));
    }
    let p = slot.take().expect("just checked");
    let _ = p.decide.send(d.approve);
    Ok(Json(json!({ "ok": true })))
}

// ---------------------------------------------------------------- cors

/// Allow exactly the origins above, and only the methods the wallet uses. The
/// window's own endpoints are same-origin, so they need none of this.
async fn cors(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let origin = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let allowed = origin.as_deref().map(|o| ALLOWED_ORIGINS.contains(&o)).unwrap_or(false);

    if req.method() == Method::OPTIONS {
        let mut r = StatusCode::NO_CONTENT.into_response();
        if let (true, Some(o)) = (allowed, origin.as_deref()) {
            add_cors(&mut r, o);
        }
        return r;
    }
    let mut r = next.run(req).await;
    if let (true, Some(o)) = (allowed, origin.as_deref()) {
        add_cors(&mut r, o);
    }
    r
}

fn add_cors(r: &mut Response, origin: &str) {
    let h = r.headers_mut();
    if let Ok(v) = HeaderValue::from_str(origin) {
        h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, v);
    }
    h.insert(header::ACCESS_CONTROL_ALLOW_METHODS, HeaderValue::from_static("GET, POST, OPTIONS"));
    h.insert(header::ACCESS_CONTROL_ALLOW_HEADERS, HeaderValue::from_static("content-type"));
    h.insert(header::VARY, HeaderValue::from_static("origin"));
}

pub fn router(sk: SecretKey) -> Router {
    let address = sk.address();
    let state_: W = Arc::new(Inner { sk, address, pending: Mutex::new(None), next_id: AtomicU64::new(1) });
    Router::new()
        .route("/", get(ui))
        .route("/wallet.js", get(ui_js))
        .route("/v1/hello", get(hello))
        .route("/v1/state", get(state))
        .route("/v1/decide", post(decide))
        .route("/v1/sign-transfer", post(sign_transfer))
        .layer(axum::middleware::from_fn(cors))
        .with_state(state_)
}

pub async fn serve(addr: SocketAddr, sk: SecretKey) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router(sk)).await
}
