async (req) => {
  // One of the console's own API requests, made from the signed-in page.
  // Nothing here leaves the page but the status and the body, with every
  // key that mentions a secret removed.
  const origin = location.origin;
  const cookie = (name) => {
    const hit = document.cookie.split("; ").find((c) => c.startsWith(name + "="));
    return hit ? hit.slice(name.length + 1) : "";
  };
  const sid = cookie("SAPISID") || cookie("__Secure-3PAPISID");
  if (!sid) return { signedOut: true };
  const sha1 = async (text) => {
    const d = await crypto.subtle.digest("SHA-1", new TextEncoder().encode(text));
    return Array.from(new Uint8Array(d), (b) => b.toString(16).padStart(2, "0")).join("");
  };
  const ts = Math.floor(Date.now() / 1000);
  const hash = await sha1(`${ts} ${sid} ${origin}`);
  const auth = `SAPISIDHASH ${ts}_${hash} SAPISID1PHASH ${ts}_${hash} SAPISID3PHASH ${ts}_${hash}`;

  // The account index and API key the console's own requests use, read
  // from the requests this page (and its same-origin frames) has made.
  const urls = [];
  const collect = (w) => {
    try {
      for (const e of w.performance.getEntriesByType("resource")) urls.push(e.name);
      for (let i = 0; i < w.frames.length; i++) collect(w.frames[i]);
    } catch (_) {}
  };
  collect(window);
  const host = new URL(req.url).host;
  const keyOf = (u) => {
    try {
      const p = new URL(u);
      return p.host.endsWith(".clients6.google.com") ? p.searchParams.get("key") : null;
    } catch (_) {
      return null;
    }
  };
  const sameHost = urls.filter((u) => u.includes("//" + host + "/"));
  const key = [...sameHost, ...urls].map(keyOf).find(Boolean);
  if (!key) return { error: "the page has made no API request to learn the console's key from yet" };
  const authuser = new URL(location.href).searchParams.get("authuser") || "0";

  const url = new URL(req.url);
  url.searchParams.set("key", key);
  let r;
  try {
    r = await fetch(url.toString(), {
      method: req.method,
      credentials: "include",
      headers: Object.assign(
        { Authorization: auth, "X-Goog-AuthUser": authuser },
        req.body == null ? {} : { "Content-Type": "application/json" }
      ),
      body: req.body == null ? undefined : JSON.stringify(req.body),
    });
  } catch (e) {
    return { error: String(e && e.message ? e.message : e) };
  }
  const text = await r.text();
  let body = null;
  try {
    body = text ? JSON.parse(text) : null;
  } catch (_) {}
  const scrub = (v) => {
    if (Array.isArray(v)) return v.map(scrub);
    if (v && typeof v === "object") {
      const o = {};
      for (const [k, x] of Object.entries(v)) if (!/secret/i.test(k)) o[k] = scrub(x);
      return o;
    }
    // A client secret's own shape, wherever it sits.
    if (typeof v === "string" && v.startsWith("GOC" + "SPX-")) return "[removed]";
    return v;
  };
  return { status: r.status, body: scrub(body) };
}
