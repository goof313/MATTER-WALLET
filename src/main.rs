//! matter-wallet — holds a Matter Network key and signs with it, when told to.
//!
//!   matter-wallet new            make a wallet and print its 24 words
//!   matter-wallet restore        rebuild one from those words
//!   matter-wallet address        print the address
//!   matter-wallet serve          let a dashboard ask this wallet to sign
//!   matter-wallet send <to> <n>  sign a transfer from the command line
//!
//! The wallet does not speak to the network. It signs; a node relays. Keeping
//! those apart means a wallet never needs a node's database, and a node never
//! needs a wallet's key.

use matter_wallet::{serve, store};

use std::net::SocketAddr;
use std::path::PathBuf;

use matter_core::codec::Canonical;
use matter_core::hash::hex;
use matter_core::keys::Address;
use matter_core::wallet::Wallet;
use matter_core::{params, Tx, TxBody, TxKind};

fn dir_from(args: &[String]) -> PathBuf {
    args.iter()
        .position(|a| a == "--dir")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(store::default_dir)
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

fn new_wallet(dir: &std::path::Path) -> Result<(), String> {
    if store::key_path(dir).exists() {
        return Err(format!(
            "{} already holds a wallet. Move it aside first if you mean to replace it.",
            store::key_path(dir).display()
        ));
    }
    let w = Wallet::create().map_err(|e| e.to_string())?;
    store::save(dir, &w)?;
    println!("Wallet created in {}", dir.display());
    println!("Address  {}", w.address());
    store::show_phrase(&w);
    Ok(())
}

fn restore(dir: &std::path::Path) -> Result<(), String> {
    if store::key_path(dir).exists() {
        return Err(format!(
            "{} already holds a wallet. Move it aside first if you mean to replace it.",
            store::key_path(dir).display()
        ));
    }
    // Read the words from a prompt, never from the command line: a shell keeps
    // a history, and a recovery phrase does not belong in it.
    println!("Type or paste your 24 recovery words, then press Enter:");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).map_err(|e| format!("could not read the phrase: {e}"))?;
    let w = Wallet::from_phrase(&line).map_err(|e| e.to_string())?;
    store::save(dir, &w)?;
    println!("Wallet restored.");
    println!("Address  {}", w.address());
    println!("\nIts balance is whatever the chain says it is: point a node at the network and let it sync.");
    Ok(())
}

fn send(dir: &std::path::Path, to: &str, amount: &str, nonce: u64, fee: u64) -> Result<(), String> {
    let sk = store::secret_key(dir)?;
    let to = Address::parse(to).map_err(|_| "the recipient is not a matter1 address".to_string())?;
    let whole: u64 = amount.parse().map_err(|_| format!("the amount should be whole MATTER, got {amount}"))?;
    let quanta = whole
        .checked_mul(params::QUANTA_PER_MATTER)
        .ok_or("that amount is larger than every coin that will ever exist")?;
    let tx = Tx::sign(TxBody { nonce, from: sk.public(), fee, kind: TxKind::Transfer { to, amount: quanta } }, &sk);
    println!("From    {}", sk.address());
    println!("To      {to}");
    println!("Amount  {whole} MATTER   (nonce {nonce}, fee {fee})");
    println!("Id      {}", hex(&tx.id()));
    println!("Hex     {}\n", hex(&tx.encode()));
    println!("Hand it to any node to relay:");
    println!("  curl -s http://127.0.0.1:30334/v1/tx -H 'content-type: application/json' \\");
    println!("    -d '{{\"hex\":\"{}\"}}'", hex(&tx.encode()));
    Ok(())
}

fn usage() -> ! {
    eprintln!("usage:");
    eprintln!("  matter-wallet new                       [--dir PATH]");
    eprintln!("  matter-wallet restore                   [--dir PATH]");
    eprintln!("  matter-wallet address                   [--dir PATH]");
    eprintln!("  matter-wallet serve   [--listen 127.0.0.1:30335] [--dir PATH]");
    eprintln!("  matter-wallet send <matter1address> <amount> --nonce N [--fee quanta]");
    std::process::exit(2);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = dir_from(&args);

    let r = match args.first().map(String::as_str) {
        Some("new") => new_wallet(&dir),
        Some("restore") => restore(&dir),
        Some("address") => store::address(&dir).map(|a| println!("{a}")),
        Some("send") => {
            let (to, amount) = (args.get(1).cloned(), args.get(2).cloned());
            match (to, amount, flag(&args, "--nonce").and_then(|n| n.parse().ok())) {
                (Some(to), Some(amount), Some(nonce)) => {
                    let fee = flag(&args, "--fee").and_then(|f| f.parse().ok()).unwrap_or(0);
                    send(&dir, &to, &amount, nonce, fee)
                }
                _ => Err("send needs an address, an amount and --nonce N (get it from /v1/account)".into()),
            }
        }
        Some("serve") => {
            let listen = flag(&args, "--listen").unwrap_or_else(|| "127.0.0.1:30335".into());
            match (listen.parse::<SocketAddr>(), store::secret_key(&dir)) {
                (Err(_), _) => Err(format!("--listen wants host:port, got {listen}")),
                (_, Err(e)) => Err(e),
                (Ok(addr), Ok(sk)) => {
                    if !addr.ip().is_loopback() {
                        eprintln!("ERROR: refusing to listen on {addr}.");
                        eprintln!("This wallet holds a key and approves signing at this terminal. It listens on");
                        eprintln!("loopback only, so nothing off this machine can even ask.");
                        std::process::exit(1);
                    }
                    println!("Wallet  {}", sk.address());
                    println!("Serving http://{addr}  — open the dashboard and press Connect wallet.");
                    println!("Every signature is approved here, in this window. The key never leaves it.\n");
                    let rt = tokio::runtime::Runtime::new().expect("runtime");
                    rt.block_on(serve::serve(addr, sk)).map_err(|e| format!("cannot listen on {addr}: {e}"))
                }
            }
        }
        _ => usage(),
    };

    if let Err(e) = r {
        eprintln!("ERROR: {e}");
        std::process::exit(1);
    }
}
