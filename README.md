# MATTER-WALLET

The wallet for [Matter Network](https://github.com/goof313/MATTER-NETWORK). It holds your key,
signs when you say so, and lets the dashboard ask without ever seeing it.

## Getting it

Download the file for your computer from
[Releases](https://github.com/goof313/MATTER-WALLET/releases), unpack it, and run
`matter-wallet`. There is nothing to install and no terminal to use: it opens your browser on a
page it serves itself, and everything happens there.

First run asks for a name and a password, then offers to **make a new wallet** or **import one you
already have** from its 24 words. After that it opens locked, and the password unlocks it.

Building it yourself, if you would rather: `cargo build --release`.

## On the Matter website

Matter Network's site has a page for this wallet: **https://lifecompute.ai/matter/wallet/**

The wallet itself still runs on your computer. Its window is served from there
(`http://127.0.0.1:30335`), and your key never leaves it, so that page is not a copy of the
wallet. It is a way to use it: it connects to the wallet you have running, shows your address,
balance and history (the balance and history come from a node, `http://127.0.0.1:30334` by
default), and asks the wallet to sign a transfer. You still press **Approve** in the wallet's
own window. The page then shows the signed transaction and the command that hands it to your
node, because a node lets a browser read but not write.

The site's [dashboard](https://lifecompute.ai/matter/dashboard/) connects to the wallet the
same way.

### A second wallet, in the browser

There is also a **web wallet** at **https://lifecompute.ai/matter/web-wallet/**. It makes the key
in your browser tab from the same 24 words, so it opens the same account as this program: open
your existing wallet there with its words, or make a new one. Nothing is stored in the browser,
and closing the tab forgets the key. It signs a transfer and shows you the command that hands it
to your node. It is the convenient one, not the safest: its code is loaded from the website each
time, so keep larger amounts in this program, which keeps the key encrypted on your own machine.

Use Chrome, Edge or Firefox for the website pages: Safari does not let a secure page talk to a
program on your own machine.

### If nothing opens

The window runs without a console on Windows, so that no black box flashes up
when you double-click it — which also means a failure at startup has nowhere to
appear. It writes one instead. Look in the wallet folder for
**`matter-wallet.log`**; the last lines say what went wrong.

The usual cause is that the port is taken, often by a copy of the wallet that is
already running. Try `http://127.0.0.1:30335` first, and if that is not it, start
it on another port with `--port 30336`.

## Your key is encrypted on disk

What sits on your disk is 32 bytes sealed with a key derived from your password by Argon2id — slow
and memory-hungry on purpose, because a password is the only thing between a copied file and your
coins. Without it the file is noise. A stolen laptop is not a stolen wallet.

There is no password reset, and that is deliberate: a reset you could use is a reset a thief could
use. The 24 words are the way back in.

The wallet locks itself after fifteen minutes untouched, and the key leaves memory when it does.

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

If nobody answers, the request is refused after three minutes. A wallet with nobody there does not
sign, and neither does a locked one.

**A web page can only ask.** Two endpoints are reachable from a site — who are you, and will you
sign this — and nothing else is. Unlocking, setting up, reading the wallet's state and answering
its questions are served to the wallet's own window and refused to every site, so a page cannot try
passwords against your wallet or press your Approve button. A site that is not on the allow list
gets nothing at all.

Only one question is ever outstanding. A second page asking while you are deciding is turned away
rather than queued, so you are never answering two things at once and cannot approve the wrong one.

Two smaller guards sit in front of that one. The service listens on loopback only and refuses to
start on any other address, so nothing off your machine can even ask. And it answers CORS only for
the dashboard's own origin, which stops a stray page in your browser from trying.

## The words are the wallet

A Matter wallet is 32 bytes. Written down, those bytes are 24 words from the standard English list,
with a checksum so a mistyped word is caught rather than silently opening somebody else's empty
account. The wallet window rebuilds the wallet from them: choose to bring in an existing wallet and
type the words there. They are never taken on the command line, because a shell keeps a history.

Wrong words get a useful answer, not one generic error:

```
"eagel" is not one of the recovery words — check the spelling
a recovery phrase is 24 words; this one has 3
those are all real words, but not in that order — check for a swapped or wrong word
```

The key file is written `0600`.

## It does not touch the network

The wallet signs; a node relays. The wallet never needs a node's database, and a node never needs
a wallet's key. A transfer is signed in one of two places:

- In the wallet window's own Send box. That only signs; it does not keep the signed transaction, so
  it is for checking the wallet works, not for sending.
- When a page on the Matter website asks. Open **https://lifecompute.ai/matter/wallet/**, press
  Connect, and ask for a transfer. The question appears in the wallet window with the amount and
  the address; nothing is signed until you press Approve there. The page then shows the signed
  transaction and gives you the one command that hands it to your own node. A node new enough to
  accept sends from the website also gets a **Send to my node** button.

The nonce has to match the account's next one. The page fills it in from your node; by hand it is
at `/v1/account/<address>` on any node. A transfer also has to pay the node's minimum fee (10 quanta
per byte, 53,280 quanta for a transfer), and the page fills that in too.

## Options

You never need one. They exist anyway.

| | |
|---|---|
| `--dir PATH` | Keep the wallet somewhere else |
| `--port N` | Serve the window on another port (default 30335) |
| `--no-open` | Do not open a browser |
| `--forgot-password` | What to do about it (the 24 words) |

The wallet is kept in `%APPDATA%\MatterWallet` on Windows,
`~/Library/Application Support/MatterWallet` on macOS, and `~/.matter-wallet` on Linux.

## Not launched

Matter Network is unlaunched software. There is no token, no sale and nothing to buy.
