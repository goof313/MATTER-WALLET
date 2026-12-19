/**
 * The wallet's own window.
 *
 * Served by the wallet program itself, on loopback. It talks only to that
 * program, and the program holds the key. Pressing Approve here is the one
 * thing that causes a signature; a page on the open web can ask, but it cannot
 * reach into this window and press it.
 *
 * With no wallet behind it, this falls back to a worked example so the layout
 * can be seen. The chip at the top says which you are looking at.
 */
(() => {
  "use strict";
  const $ = id => document.getElementById(id);
  const text = (el, v) => { if (el) el.textContent = v; };
  const num = n => (n === null || n === undefined) ? "—" : Number(n).toLocaleString("en");
  const short = a => (typeof a === "string" && a.length > 24) ? a.slice(0, 14) + "…" + a.slice(-10) : (a || "—");

  let demo = false;
  let pending = null;
  let signedCount = 0;

  const DEMO = {
    address: "matter1cws0r15g89cqrr1hp9j0syfb8zfn8g24dz8fxqsfbsr8wh4d7e6dhzcczg",
    balance_matter: 1284, nonce: 7, height: 1942,
    pending: {
      id: "d41f",
      amount: 25,
      to: "matter17akcq98fky38agv64tpe45g6z6zbhc6nkyvbwhw48y0z49dx5qyykwg6ew",
      fee: 0,
      origin: "https://lifecompute.ai",
    },
    log: [
      { id: "3ab619dde3f3a3d3", what: "Sent 5 MATTER", when: "11 minutes ago" },
      { id: "101c1361e542b967", what: "Sent 40 MATTER", when: "2 hours ago" },
    ],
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

  async function post(path, body) {
    const r = await fetch(path, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(body),
    });
    if (!r.ok) throw new Error("HTTP " + r.status);
    return await r.json();
  }

  function showPending(p) {
    pending = p;
    $("askpanel").hidden = !p;
    if (!p) return;
    text($("ask-amount"), num(p.amount) + " MATTER");
    text($("ask-to"), p.to);
    text($("ask-fee"), p.fee ? num(p.fee) + " quanta" : "none");
    text($("ask-origin"), p.origin || "a local program");
  }

  function addLog(entry) {
    $("nolog").hidden = true;
    const li = document.createElement("li");
    const left = document.createElement("span");
    left.textContent = entry.what;
    const right = document.createElement("span");
    right.className = "id";
    right.textContent = entry.when ? entry.when : short(entry.id);
    li.append(left, right);
    $("log").prepend(li);
  }

  function paint(s) {
    // Rebuilt rather than appended to, or the unit would stack up on every poll.
    const small = document.createElement("small");
    small.textContent = "MATTER";
    $("balance").replaceChildren(document.createTextNode(num(s.balance_matter)), small);
    text($("address"), s.address);
    text($("nonce"), num(s.nonce));
    text($("height"), num(s.height));
    text($("signed"), num(signedCount));
  }

  /** The node this window asks for balances. The wallet program never does. */
  const NODE = localStorage.getItem("matter.node.url") || "http://127.0.0.1:30334";
  let chain = { balance_matter: null, nonce: null, height: null };

  async function fromNode(address) {
    try {
      const c = new AbortController();
      const t = setTimeout(() => c.abort(), 3000);
      const [a, s] = await Promise.all([
        fetch(NODE + "/v1/account/" + encodeURIComponent(address), { signal: c.signal }).then(r => r.json()),
        fetch(NODE + "/v1/status", { signal: c.signal }).then(r => r.json()),
      ]);
      clearTimeout(t);
      chain = { balance_matter: a.balance_matter, nonce: a.nonce, height: s.height };
    } catch (e) {
      // No node reachable. The wallet still works; it just cannot show a
      // balance, and saying nothing is better than showing a stale one.
      chain = { balance_matter: null, nonce: null, height: null };
    }
  }

  async function refresh() {
    if (demo) return;
    try {
      const s = await get("/v1/state");
      await fromNode(s.address);
      paint({ address: s.address, ...chain });
      showPending(s.pending || null);
    } catch (e) {
      enterDemo();
    }
  }

  function enterDemo() {
    if (demo) return;
    demo = true;
    const chip = $("mode");
    chip.textContent = "Example — no wallet running";
    chip.classList.add("warn");
    paint(DEMO);
    showPending(DEMO.pending);
    $("nolog").hidden = true;
    for (const e of DEMO.log.slice().reverse()) addLog(e);
  }

  async function decide(approve) {
    if (!pending) return;
    $("approve").disabled = true;
    $("refuse").disabled = true;
    if (demo) {
      if (approve) { signedCount += 1; addLog({ what: "Sent " + DEMO.pending.amount + " MATTER", when: "just now" }); }
      text($("signed"), num(signedCount));
      showPending(null);
    } else {
      try {
        const r = await post("/v1/decide", { id: pending.id, approve });
        if (approve && r.id) { signedCount += 1; addLog({ what: "Signed", when: short(r.id) }); }
      } catch (e) { /* the request may have timed out at the wallet */ }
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
    try { await navigator.clipboard.writeText(a); $("copy").textContent = "Copied"; }
    catch (e) { $("copy").textContent = "Select it above"; }
    setTimeout(() => { $("copy").textContent = "Copy address"; }, 1600);
  });
  $("send").addEventListener("click", async () => {
    const to = $("to").value.trim();
    const amount = Number($("amount").value.trim());
    if (!to || !amount) return;
    if (demo) { showPending({ id: "x", amount, to, fee: 0, origin: "this window" }); return; }
    // Asked for from this window, and still approved from this window: the
    // wallet treats every request the same way, wherever it came from.
    post("/v1/sign-transfer", { to, amount, nonce: chain.nonce || 0 })
      .then(r => { signedCount += 1; addLog({ what: "Signed " + amount + " MATTER", when: short(r.id) }); refresh(); })
      .catch(() => refresh());
    setTimeout(refresh, 300);
  });

  refresh();
  setInterval(refresh, 2000);
})();
