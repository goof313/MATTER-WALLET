# MATTER-WALLET

The wallet for [Matter Network](https://github.com/goof313/MATTER-NETWORK). It holds the key,
signs when you say so, and lets a web dashboard ask without ever seeing it.

```
cargo build --release
matter-wallet new                  # creates a wallet, prints 24 words
matter-wallet serve                # opens the wallet on http://127.0.0.1:30335
```

Open `http://127.0.0.1:30335` for the wallet window — balance, address, send, and the
approvals. Then open the dashboard at `lifecompute.ai/matter/dashboard/` and press
**Connect wallet** to let the site ask this wallet to sign.

## The whole security model

**The page may ask, the person decides, the key never leaves.**

A web page cannot be trusted with a key, and it does not need to be. The dashboard can reach this
wallet — it runs on your machine, on loopback — and it can learn your address and ask for a
signature. It can never read the key, and it can never obtain a signature on its own. Every request
becomes a question in the wallet's own window:

> **Approve this?**
> **Send** 25 MATTER
> **To** matter17akcq98fky38agv64tpe45g6z6zbhc6nkyvbwhw48y0z49dx5qyykwg6ew
> **Asked by** https://lifecompute.ai
>
> [ Approve and sign ]  [ Refuse ]

That is deliberately boring. There is no pairing secret to leak, no session token to steal, and no
approval a script can click — the Approve button lives on a page this program serves itself, so the
page doing the asking cannot reach it. If the dashboard is taken over, the worst it can do is make
your wallet ask a question you will answer no to.

The window is not required. The same question prints in the terminal, and typing `yes` there
answers it; whichever answers first wins. If nobody answers at all, the request is refused after
three minutes. A wallet with nobody there does not sign.

Only one question is ever outstanding. A second page asking while you are deciding is turned away
rather than queued, so you are never answering two things at once and cannot approve the wrong one.

Two smaller guards sit in front of that one. The service listens on loopback only and refuses to
start on any other address, so nothing off your machine can even ask. And it answers CORS only for
the dashboard's own origin, which stops a stray page in your browser from trying.

## The words are the wallet

A Matter wallet is 32 bytes. Written down, those bytes are 24 words from the standard English list,
with a checksum so a mistyped word is caught rather than silently opening somebody else's empty
account. `matter-wallet restore` rebuilds the wallet from them, and asks for them at a prompt rather
than on the command line, because a shell keeps a history.

Wrong words get a useful answer, not one generic error:

```
"eagel" is not one of the recovery words — check the spelling
a recovery phrase is 24 words; this one has 3
those are all real words, but not in that order — check for a swapped or wrong word
```

The key file is written `0600`.

## It does not touch the network

The wallet signs; a node relays. `matter-wallet send` prints a signed transaction and the one
command that hands it to a node. Keeping the two apart means a wallet never needs a node's database,
and a node never needs a wallet's key.

```
matter-wallet send matter1... 5 --nonce 0
```

The nonce has to match the account's next one, which any node will tell you at `/v1/account/<address>`.

## Commands

| | |
|---|---|
| `matter-wallet new` | Create a wallet and print its 24 words |
| `matter-wallet restore` | Rebuild one from those words |
| `matter-wallet address` | Print the address |
| `matter-wallet serve` | Let the dashboard ask this wallet to sign |
| `matter-wallet send <to> <amount> --nonce N` | Sign a transfer from the command line |

`--dir PATH` puts the wallet somewhere other than `~/.matter-wallet`.

## Not launched

Matter Network is unlaunched software. There is no token, no sale and nothing to buy.
