//! The wallet's local service: the window it serves, and the little the
//! outside world may ask of it.
//!
//! The design in one line: **the page may ask, the person decides, the key
//! never leaves.**
//!
//! Two kinds of endpoint live here and they are not treated alike.
//!
//! The *window's* endpoints — setting up, unlocking, approving — are served to
//! the wallet's own page and to nothing else. A request carrying any other
//! site's origin is refused outright, so a page on the web cannot try passwords
//! against your wallet or press your Approve button.
//!
//! The *asking* endpoints — who are you, and will you sign this — are the only
//! two a site may reach, and the second of them does nothing at all until a
//! person answers the question it raises.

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
use matter_core::keys::Address;
use matter_core::{params, Tx, TxBody, TxKind};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{oneshot, Mutex};

use crate::app::{App, Stage};
use crate::vault;

/// The only sites whose pages may ask this wallet anything.
const ALLOWED_ORIGINS: &[&str] = &["https://lifecompute.ai", "http://localhost:8080", "http://127.0.0.1:8080"];

/// The only two paths a site may reach. Everything else is the window's.
const PUBLIC_PATHS: &[&str] = &["/v1/hello", "/v1/sign-transfer"];

/// How long a request waits for an answer before it is refused. A question
/// nobody came to answer is a no.
const APPROVAL_TIMEOUT: Duration = Duration::from_secs(180);

const UI_HTML: &str = include_str!("../ui/wallet.html");
const UI_JS: &str = include_str!("../ui/wallet.js");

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

pub struct Service {
    app: Arc<App>,
    /// One at a time, so the person is never answering two questions at once.
    pending: Mutex<Option<Pending>>,
    next_id: AtomicU64,
}

type S = Arc<Service>;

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

fn locked() -> Err_ {
    Err_(StatusCode::FORBIDDEN, "the wallet is locked".into())
}

type R = Result<Json<Value>, Err_>;

// ---------------------------------------------------------------- the window

async fn ui() -> Html<&'static str> {
    Html(UI_HTML)
}

async fn ui_js() -> Response {
    ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], UI_JS).into_response()
}

/// Everything the window needs to draw itself.
async fn app_state(State(s): State<S>) -> R {
    let stage = s.app.stage().await;
    let pending = s.pending.lock().await;
    let (name, addr, which) = match &stage {
        Stage::Setup => (String::new(), String::new(), "setup"),
        Stage::Locked { username, address } => (username.clone(), address.clone(), "locked"),
        Stage::Open { username, address } => (username.clone(), address.clone(), "open"),
    };
    Ok(Json(json!({
        "stage": which,
        "username": name,
        "address": addr,
        "words": if which == "open" { s.app.words_to_write_down().await } else { None },
        "pending": pending.as_ref().map(|p| json!({
            "id": p.id.to_string(),
            "amount": p.amount,
            "to": p.to.to_string(),
            "fee": p.fee,
            "origin": p.origin,
        })),
    })))
}

#[derive(Deserialize)]
struct NewWallet {
    username: String,
    password: String,
    #[serde(default)]
    phrase: String,
}

async fn create(State(s): State<S>, Json(r): Json<NewWallet>) -> R {
    if r.username.trim().is_empty() {
        return Err(bad("choose a name for this wallet"));
    }
    let words = s.app.create(r.username.trim(), &r.password).await.map_err(|e| bad(e.to_string()))?;
    Ok(Json(json!({ "words": words })))
}

async fn import(State(s): State<S>, Json(r): Json<NewWallet>) -> R {
    if r.username.trim().is_empty() {
        return Err(bad("choose a name for this wallet"));
    }
    // The password is checked before the phrase, so somebody pasting 24 words
    // is not told to start over because of the password.
    vault::check_password(&r.password).map_err(|e| bad(e.to_string()))?;
    let address = s.app.import(r.username.trim(), &r.password, &r.phrase).await.map_err(|e| bad(e.to_string()))?;
    Ok(Json(json!({ "address": address })))
}

async fn written_down(State(s): State<S>) -> R {
    s.app.forget_words().await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct Password {
    password: String,
}

async fn unlock(State(s): State<S>, Json(p): Json<Password>) -> R {
    // A wrong password costs a full Argon2 derivation, which is the point: it
    // makes guessing expensive even from the machine itself.
    s.app.unlock(&p.password).await.map_err(|e| refused(e.to_string()))?;
    Ok(Json(json!({ "ok": true })))
}

async fn lock(State(s): State<S>) -> R {
    s.app.lock().await;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct Decision {
    id: String,
    approve: bool,
}

/// The window answering a request. Window-only, so a site cannot answer for you.
async fn decide(State(s): State<S>, Json(d): Json<Decision>) -> R {
    s.app.touch().await;
    let mut slot = s.pending.lock().await;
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

// ---------------------------------------------------------------- the asking

async fn hello(State(s): State<S>) -> R {
    let stage = s.app.stage().await;
    let (address, open) = match stage {
        Stage::Open { address, .. } => (address, true),
        Stage::Locked { address, .. } => (address, false),
        Stage::Setup => (String::new(), false),
    };
    Ok(Json(json!({
        "agent": concat!("matter-wallet/", env!("CARGO_PKG_VERSION")),
        "address": address,
        "unlocked": open,
        "signs": ["transfer"],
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

async fn sign_transfer(State(s): State<S>, headers: axum::http::HeaderMap, Json(req): Json<TransferReq>) -> R {
    if s.app.key().await.is_none() {
        return Err(locked());
    }
    let to = Address::parse(&req.to).map_err(|_| bad("the recipient is not a matter1 address"))?;
    let quanta = req
        .amount
        .checked_mul(params::QUANTA_PER_MATTER)
        .ok_or_else(|| bad("that amount is larger than every coin that will ever exist"))?;
    let origin =
        headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()).unwrap_or("this wallet's window").to_string();

    let (tx_decide, rx_decide) = oneshot::channel();
    let id = s.next_id.fetch_add(1, Ordering::Relaxed);
    {
        let mut slot = s.pending.lock().await;
        if slot.is_some() {
            return Err(refused("the wallet is already asking about another transfer"));
        }
        *slot = Some(Pending { id, to, amount: req.amount, fee: req.fee, origin, decide: tx_decide });
    }

    let approved = tokio::select! {
        r = rx_decide => r.unwrap_or(false),
        _ = tokio::time::sleep(APPROVAL_TIMEOUT) => false,
    };
    s.pending.lock().await.take();

    if !approved {
        return Err(refused("you refused that at the wallet"));
    }
    // Fetched again rather than held: if the wallet locked while the question
    // was on screen, nothing is signed.
    let Some(sk) = s.app.key().await else { return Err(locked()) };
    let tx = Tx::sign(
        TxBody { nonce: req.nonce, from: sk.public(), fee: req.fee, kind: TxKind::Transfer { to, amount: quanta } },
        &sk,
    );
    Ok(Json(json!({ "id": hex(&tx.id()), "hex": hex(&tx.encode()) })))
}

// ---------------------------------------------------------------- origins

/// Is this request the wallet's own window?
///
/// A browser sends an Origin header on a same-origin POST as well as a
/// cross-origin one, so "has an Origin" does not mean "comes from a website".
/// The window is recognised by its origin matching the address it was served
/// from — which is what makes it the window and not a page pretending to be.
fn is_own_window(origin: &str, host: Option<&str>) -> bool {
    host.is_some_and(|h| origin == format!("http://{h}") || origin == format!("https://{h}"))
}

/// Decide what a request may touch.
///
/// The wallet's own window may do anything. A request with no Origin is a local
/// tool, and may too. Any other site may reach the two public paths if it is on
/// the list, and nothing else at all — not unlocking, not approving, not
/// setting up.
async fn guard(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let path = req.uri().path().to_string();
    let origin = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let host = req.headers().get(header::HOST).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let public = PUBLIC_PATHS.contains(&path.as_str());

    let Some(origin) = origin else { return next.run(req).await };
    if is_own_window(&origin, host.as_deref()) {
        return next.run(req).await;
    }
    let allowed = ALLOWED_ORIGINS.contains(&origin.as_str());

    if req.method() == Method::OPTIONS {
        let mut r = StatusCode::NO_CONTENT.into_response();
        if allowed && public {
            add_cors(&mut r, &origin);
        }
        return r;
    }
    if !allowed || !public {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "a web page may not do that; use the wallet's own window" })),
        )
            .into_response();
    }
    let mut r = next.run(req).await;
    add_cors(&mut r, &origin);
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

pub fn router(app: Arc<App>) -> Router {
    let s: S = Arc::new(Service { app, pending: Mutex::new(None), next_id: AtomicU64::new(1) });
    Router::new()
        .route("/", get(ui))
        .route("/wallet.js", get(ui_js))
        .route("/v1/app", get(app_state))
        .route("/v1/create", post(create))
        .route("/v1/import", post(import))
        .route("/v1/written-down", post(written_down))
        .route("/v1/unlock", post(unlock))
        .route("/v1/lock", post(lock))
        .route("/v1/decide", post(decide))
        .route("/v1/hello", get(hello))
        .route("/v1/sign-transfer", post(sign_transfer))
        .layer(axum::middleware::from_fn(guard))
        .with_state(s)
}

pub async fn serve(addr: SocketAddr, app: Arc<App>) -> std::io::Result<()> {
    serve_on(tokio::net::TcpListener::bind(addr).await?, app).await
}

/// Serve on a port that is already listening.
///
/// The launcher binds first and opens the browser only afterwards, so the
/// window can never arrive before the door is open. Waiting a fixed moment and
/// hoping loses that race on a slow start, and the person gets "connection
/// refused" from a program that is about to work perfectly.
pub async fn serve_on(listener: tokio::net::TcpListener, app: Arc<App>) -> std::io::Result<()> {
    axum::serve(listener, router(app)).await
}
