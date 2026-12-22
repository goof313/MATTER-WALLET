/**
 * The wallet's own window.
 *
 * Served by the wallet program itself, on loopback. It talks only to that
 * program, and the program holds the key. Pressing Approve here is the one
 * thing that causes a signature; a page on the open web can ask the wallet for
 * one, but it cannot reach into this window and press the button.
 *
 * With no wallet behind it, this shows a worked example instead, so the layout
 * can be looked at. The chip at the top says which you are seeing.
 */
(() => {
  "use strict";
  const $ = id => document.getElementById(id);
  const text = (el, v) => { if (el) el.textContent = v; };
  const num = n => (n === null || n === undefined) ? "—" : Number(n).toLocaleString("en");
  const short = a => (typeof a === "string" && a.length > 24) ? a.slice(0, 14) + "…" + a.slice(-10) : (a || "—");
  const show = (id, on) => { const e = $(id); if (e) e.hidden = !on; };

  /** The node this window asks for balances. The wallet program never does. */
  const NODE = localStorage.getItem("matter.node.url") || "http://127.0.0.1:30334";

  let demo = false;
  let pending = null;
  let signedCount = 0;
  let chain = { balance_matter: null, nonce: null, height: null };
  let movements = null;

  const DEMO = {
    stage: "open",
    username: "Goof",
    address: "matter1cws0r15g89cqrr1hp9j0syfb8zfn8g24dz8fxqsfbsr8wh4d7e6dhzcczg",
    pending: {
      id: "d41f", amount: 25, fee: 0,
      to: "matter17akcq98fky38agv64tpe45g6z6zbhc6nkyvbwhw48y0z49dx5qyykwg6ew",
      origin: "https://lifecompute.ai",
    },
  };

  async function get(path) {
    const c = new AbortController();
    const t = setTimeout(() => c.abort(), 3000);
    try {
      const r = await fetch(path, { signal: c.signal });
      if (!r.ok) throw new Error("HTTP " + r.status);
      return await r.json();
    } finally { clearTimeout(t); }
  }

  /** POST, returning the parsed body whether it succeeded or not. */
  async function post(path, body) {
    const r = await fetch(path, {
      method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body),
    });
    let data = {};
    try { data = await r.json(); } catch (e) { /* an empty body is fine */ }
    if (!r.ok) throw new Error(data.error || ("HTTP " + r.status));
    return data;
  }

  function screen(which) {
    for (const id of ["setup", "words", "unlock", "open"]) show(id, id === which);
    show("lock", which === "open");
  }

  async function fromNode(address) {
    try {
      const c = new AbortController();
      const t = setTimeout(() => c.abort(), 3000);
      const [a, s, h] = await Promise.all([
        fetch(NODE + "/v1/account/" + encodeURIComponent(address), { signal: c.signal }).then(r => r.json()),
        fetch(NODE + "/v1/status", { signal: c.signal }).then(r => r.json()),
        fetch(NODE + "/v1/history/" + encodeURIComponent(address), { signal: c.signal }).then(r => r.json()),
      ]);
      clearTimeout(t);
      chain = { balance_matter: a.balance_matter, nonce: a.nonce, height: s.height };
      // Newest first here, though the node serves oldest first: a wallet is read
      // from the top, and the thing you just did is the thing you want to see.
      movements = Array.isArray(h.movements) ? h.movements.slice().reverse() : [];
    } catch (e) {
      // No node reachable. The wallet still works; it just cannot show a
      // balance, and saying nothing beats showing a stale one.
      chain = { balance_matter: null, nonce: null, height: null };
      movements = null;
    }
  }

  /** Which side of the ledger a movement falls on. */
  const OUTGOING = new Set(["sent", "spent", "challenge lost"]);

  function paintHistory() {
    const list = $("history");
    // Unreachable node and an account that has simply never moved are different
    // things, and a wallet that conflates them tells its owner nothing.
    show($("historynote"), movements === null);
    if (movements === null) {
      list.replaceChildren();
      return;
    }
    if (movements.length === 0) {
      const none = document.createElement("li");
      none.className = "none";
      none.textContent = "Nothing yet.";
      list.replaceChildren(none);
      return;
    }
    list.replaceChildren(...movements.map(m => {
      const out = OUTGOING.has(m.kind);
      const li = document.createElement("li");

      const what = document.createElement("div");
      what.className = "what";
      const kind = document.createElement("span");
      kind.className = "kind";
      kind.textContent = m.kind;
      what.append(kind);
      if (m.counterparty) {
        const who = document.createElement("span");
        who.className = "who";
        who.textContent = (out ? "to " : "from ") + m.counterparty;
        what.append(who);
      }

      const amt = document.createElement("div");
      amt.className = "amt " + (out ? "out" : "in");
      amt.append(document.createTextNode((out ? "−" : "+") + m.amount_matter));
      const at = document.createElement("span");
      at.textContent = "block " + m.height;
      amt.append(at);

      li.append(what, amt);
      return li;
    }));
  }

  function paint(s) {
    const small = document.createElement("small");
    small.textContent = "MATTER";
    // Rebuilt rather than appended to, or the unit would stack up every poll.
    $("balance").replaceChildren(document.createTextNode(num(chain.balance_matter)), small);
    text($("address"), s.address);
    text($("nonce"), num(chain.nonce));
    text($("height"), num(chain.height));
    text($("signed"), num(signedCount));
    text($("mode"), demo ? "Example — no wallet running" : (s.username || "On this machine"));
    paintHistory();
  }

  function showPending(p) {
    pending = p;
    show("askpanel", !!p);
    if (!p) return;
    text($("ask-amount"), num(p.amount) + " MATTER");
    text($("ask-to"), p.to);
    text($("ask-fee"), p.fee ? num(p.fee) + " quanta" : "none");
    text($("ask-origin"), p.origin || "this window");
  }

  function showWords(words) {
    const list = $("wordlist");
    list.replaceChildren(...words.map(w => {
      const li = document.createElement("li");
      li.textContent = w;
      return li;
    }));
  }

  function addLog(entry) {
    show("nolog", false);
    const li = document.createElement("li");
    const left = document.createElement("span");
    left.textContent = entry.what;
    const right = document.createElement("span");
    right.className = "id";
    right.textContent = entry.when || short(entry.id);
    li.append(left, right);
    $("log").prepend(li);
  }

  async function refresh() {
    if (demo) return;
    let s;
    try { s = await get("/v1/app"); } catch (e) { return enterDemo(); }

    if (s.stage === "setup") { screen("setup"); return; }
    if (s.stage === "locked") {
      screen("unlock");
      text($("un-who"), s.username ? "Welcome back, " + s.username + "." : "Welcome back.");
      text($("un-addr"), s.address);
      return;
    }
    if (s.words && s.words.length) { screen("words"); showWords(s.words); return; }

    screen("open");
    await fromNode(s.address);
    paint(s);
    showPending(s.pending || null);
  }

  function enterDemo() {
    if (demo) return;
    demo = true;
    $("mode").classList.add("warn");
    screen("open");
    // The preview shows what activity looks like, rather than the "no node
    // reachable" note: in demo mode there is deliberately no node, and saying so
    // where an example belongs would read as a fault.
    movements = [
      { kind: "sent", amount_matter: "5.00000000", height: 2041, counterparty: "matter1qy9x…k3mv" },
      { kind: "block reward", amount_matter: "10.00000000", height: 2039, counterparty: null },
      { kind: "task payout", amount_matter: "64.00000000", height: 1980, counterparty: null },
      { kind: "received", amount_matter: "40.00000000", height: 1902, counterparty: "matter1f4ta…9whs" },
    ];
    paint(DEMO);
    showPending(DEMO.pending);
    show("nolog", false);
    addLog({ what: "Sent 40 MATTER", when: "2 hours ago" });
    addLog({ what: "Sent 5 MATTER", when: "11 minutes ago" });
  }

  function fail(id, e) {
    const el = $(id);
    el.textContent = e.message || String(e);
    el.hidden = false;
  }

  // ------------------------------------------------------------ setting up

  $("su-import-toggle").addEventListener("click", () => {
    const box = $("su-import");
    box.hidden = !box.hidden;
    $("su-import-toggle").textContent = box.hidden ? "I already have one" : "Make a new one instead";
  });

  function setupFields() {
    const name = $("su-name").value.trim();
    const p1 = $("su-pass").value;
    const p2 = $("su-pass2").value;
    $("su-err").hidden = true;
    if (!name) throw new Error("choose a name for this wallet");
    if (p1 !== p2) throw new Error("the two passwords are not the same");
    return { username: name, password: p1 };
  }

  $("su-create").addEventListener("click", async () => {
    try {
      const f = setupFields();
      const r = await post("/v1/create", f);
      showWords(r.words);
      screen("words");
    } catch (e) { fail("su-err", e); }
  });

  $("su-do-import").addEventListener("click", async () => {
    try {
      const f = setupFields();
      f.phrase = $("su-phrase").value.trim();
      await post("/v1/import", f);
      refresh();
    } catch (e) { fail("su-err", e); }
  });

  $("w-done").addEventListener("click", async () => {
    try { await post("/v1/written-down", {}); } catch (e) { /* refresh will show where we are */ }
    refresh();
  });

  $("un-go").addEventListener("click", async () => {
    $("un-err").hidden = true;
    $("un-go").disabled = true;
    try {
      await post("/v1/unlock", { password: $("un-pass").value });
      $("un-pass").value = "";
      refresh();
    } catch (e) { fail("un-err", e); }
    $("un-go").disabled = false;
  });
  $("un-pass").addEventListener("keydown", e => { if (e.key === "Enter") $("un-go").click(); });

  $("lock").addEventListener("click", async () => {
    try { await post("/v1/lock", {}); } catch (e) { /* refresh will show where we are */ }
    refresh();
  });

  // ------------------------------------------------------------ using it

  async function decide(approve) {
    if (!pending) return;
    $("approve").disabled = true;
    $("refuse").disabled = true;
    if (demo) {
      if (approve) { signedCount += 1; addLog({ what: "Sent " + DEMO.pending.amount + " MATTER", when: "just now" }); }
      text($("signed"), num(signedCount));
      showPending(null);
    } else {
      try { await post("/v1/decide", { id: pending.id, approve }); } catch (e) { /* it may have timed out */ }
      if (approve) signedCount += 1;
      showPending(null);
      refresh();
    }
    $("approve").disabled = false;
    $("refuse").disabled = false;
  }

  $("approve").addEventListener("click", () => decide(true));
  $("refuse").addEventListener("click", () => decide(false));
  $("refresh").addEventListener("click", refresh);

  $("copy").addEventListener("click", async () => {
    const a = $("address").textContent.trim();
    try { await navigator.clipboard.writeText(a); text($("copy"), "Copied"); }
    catch (e) { text($("copy"), "Select it above"); }
    setTimeout(() => text($("copy"), "Copy address"), 1600);
  });

  $("send").addEventListener("click", () => {
    const to = $("to").value.trim();
    const amount = Number($("amount").value.trim());
    if (!to || !amount) return;
    if (demo) { showPending({ id: "x", amount, to, fee: 0, origin: "this window" }); return; }
    // Asked for here, and still approved here: every request is treated the
    // same way, wherever it came from.
    post("/v1/sign-transfer", { to, amount, nonce: chain.nonce || 0 })
      .then(r => { addLog({ what: "Signed " + amount + " MATTER", when: short(r.id) }); refresh(); })
      .catch(() => refresh());
    setTimeout(refresh, 300);
  });

  refresh();
  setInterval(refresh, 2000);
})();
