async (names) => {
  // The console's GraphQL operations are persisted queries: each request
  // names an operation and the signature of its query text. The console's
  // own scripts carry that text, `query Name(...) @Signature(bytes: "...")`.
  // Read the signatures of `names` from the scripts this page has loaded.
  const urls = new Set();
  const collect = (w) => {
    try {
      for (const e of w.performance.getEntriesByType("resource")) urls.add(e.name);
      for (const s of w.document.scripts) if (s.src) urls.add(s.src);
      for (let i = 0; i < w.frames.length; i++) collect(w.frames[i]);
    } catch (_) {}
  };
  collect(window);
  const scripts = [...urls].filter((u) => {
    try {
      const p = new URL(u);
      return p.protocol === "https:" && p.host === "www.gstatic.com" && p.pathname.startsWith("/_/mss/");
    } catch (_) {
      return false;
    }
  });
  const want = new Set(names);
  const found = {};
  for (const u of scripts) {
    let text;
    try {
      text = await (await fetch(u)).text();
    } catch (_) {
      continue;
    }
    for (const m of text.matchAll(/(?:query|mutation) (\w+)\([^)]*\)[^{]*?@Signature\(bytes: "([^"]+)"\)/g)) {
      if (want.has(m[1])) found[m[1]] = m[2];
    }
    if (Object.keys(found).length === want.size) break;
  }
  return { found, scripts: scripts.length };
}
