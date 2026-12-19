//! The local wallet service: how a dashboard asks this wallet to sign.
//!
//! The design in one line: **the page may ask, the person decides, the key
//! never leaves.**
//!
//! A web page cannot be trusted with a key, and it does not need to be. The
//! dashboard on the website can reach this service — it runs on this machine,
//! on loopback — and it can learn the address and ask for a signature. It can
//! never read the key, and it can never obtain a signature on its own: every
//! request stops at the terminal running this wallet, prints what it would do
//! in plain words, and waits for the person to type yes.
//!
//! That is the whole security model, and it is deliberately boring. No pairing
//! secret to leak, no session token to steal, no approval that can be clicked
//! by script. If someone takes over the page, the worst they can do is make the
//! wallet ask a question that the person will answer no to.

use std::net::SocketAddr;
use std::sync::Arc;

use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use matter_core::codec::Canonical;
use matter_core::hash::hex;
use matter_core::keys::{Address, SecretKey};
use matter_core::{params, Tx, TxBody, TxKind};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::Mutex;

/// Only pages from these origins may talk to the wallet. A browser enforces
/// this, which is worth something against a stray page, and nothing against a
/// determined program on the same machine — which is why approval, not origin,
/// is what actually protects the key.
const ALLOWED_ORIGINS: &[&str] = &["https://lifecompute.ai", "http://localhost:8080", "http://127.0.0.1:8080"];

struct Inner {
    sk: SecretKey,
    address: Address,
    /// One request at a time. Two pages cannot queue up approvals and have the
    /// person lose track of which one they are answering.
    gate: Mutex<()>,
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

/// What the page knows about this wallet: its address, and nothing else.
async fn hello(axum::extract::State(w): axum::extract::State<W>) -> R {
    Ok(Json(json!({
        "agent": concat!("matter-wallet/", env!("CARGO_PKG_VERSION")),
        "address": w.address.to_string(),
        "signs": ["transfer"],
    })))
}

#[derive(Deserialize)]
struct TransferReq {
    to: String,
    /// Whole MATTER. Quanta are an implementation detail and a bad unit to put
    /// in front of a person approving a payment.
    amount: u64,
    nonce: u64,
    #[serde(default)]
    fee: u64,
}

/// Sign a transfer, if the person at the keyboard says so.
///
/// Returns the signed transaction as canonical bytes in hex. The page relays it
/// to a node; this wallet never speaks to the network at all.
async fn sign_transfer(axum::extract::State(w): axum::extract::State<W>, Json(req): Json<TransferReq>) -> R {
    let to = Address::parse(&req.to).map_err(|_| bad("the recipient is not a matter1 address"))?;
    let amount = req
        .amount
        .checked_mul(params::QUANTA_PER_MATTER)
        .ok_or_else(|| bad("that amount is larger than every coin that will ever exist"))?;

    let _one_at_a_time = w.gate.lock().await;
    let approved = ask(&format!(
        "\n  Send {} MATTER\n  to    {}\n  fee   {} quanta, nonce {}\n",
        req.amount, to, req.fee, req.nonce
    ))
    .await;
    if !approved {
        return Err(refused("you declined that at the wallet"));
    }

    let tx = Tx::sign(
        TxBody { nonce: req.nonce, from: w.sk.public(), fee: req.fee, kind: TxKind::Transfer { to, amount } },
        &w.sk,
    );
    println!("  signed {}\n", hex(&tx.id()));
    Ok(Json(json!({ "id": hex(&tx.id()), "hex": hex(&tx.encode()) })))
}

/// Put the request in front of the person and wait. Anything other than a clear
/// yes is a no, including end-of-input: a wallet with nobody watching must not
/// sign.
async fn ask(what: &str) -> bool {
    use tokio::io::{AsyncBufReadExt, BufReader};
    println!("\n─── a page is asking this wallet to sign ───{what}");
    println!("  Type  yes  to sign, anything else to refuse.");
    let mut line = String::new();
    let mut r = BufReader::new(tokio::io::stdin());
    match r.read_line(&mut line).await {
        Ok(0) | Err(_) => {
            println!("  no answer — refused.");
            false
        }
        Ok(_) => {
            let yes = matches!(line.trim().to_lowercase().as_str(), "yes" | "y");
            println!("  {}", if yes { "approved." } else { "refused." });
            yes
        }
    }
}

/// Allow exactly the origins above, and only the methods the wallet uses.
async fn cors(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let origin = req.headers().get(header::ORIGIN).and_then(|v| v.to_str().ok()).map(str::to_owned);
    let allowed = origin.as_deref().map(|o| ALLOWED_ORIGINS.contains(&o)).unwrap_or(false);

    // A preflight has to be answered before the real request is ever sent.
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
    let state: W = Arc::new(Inner { sk, address, gate: Mutex::new(()) });
    Router::new()
        .route("/v1/hello", get(hello))
        .route("/v1/sign-transfer", post(sign_transfer))
        .layer(axum::middleware::from_fn(cors))
        .with_state(state)
}

pub async fn serve(addr: SocketAddr, sk: SecretKey) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router(sk)).await
}
