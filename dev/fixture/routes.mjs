function pattern(glob) {
  const escaped = glob.replace(/[.+?^$|(){}[\]\\]/g, "\\$&");
  return new RegExp("^" + escaped.replace(/\*\*|\*/g, (s) => (s === "*" ? "[^/]*" : ".*")) + "$");
}

export function routes(stubs, sample) {
  const rules = stubs
    .map((stub) => ({
      ...stub,
      matches: pattern(stub.url),
      used: false,
      remaining: stub.times ?? Infinity,
    }))
    .reverse();
  const misses = new Set();
  const hits = new Set();
  const generated = new Set();
  const pending = new Set();
  function respond(req, res) {
    const key = req.method + " " + req.url.split("?")[0];
    const url = "http://" + req.headers.host + req.url;
    let rule = rules.find(
      (r) =>
        r.remaining > 0 &&
        (!r.method || r.method.toUpperCase() === req.method) &&
        r.matches.test(url),
    );
    if (rule) {
      rule.used = true;
      rule.remaining--;
    } else if (sample) {
      try {
        rule = sample(req.method, req.url.split("?")[0]);
        if (rule) generated.add(key);
      } catch (error) {
        console.error("Could not generate", key, error.message);
      }
    }
    if (!rule) {
      misses.add(key);
      res.writeHead(501, { "content-type": "application/json" }).end("{}");
      return;
    }
    hits.add(key);
    function send() {
      if (rule.abort) return res.destroy();
      const json = rule.json !== undefined;
      const type = json ? "application/json" : (rule.contentType ?? "text/plain");
      res.writeHead(rule.status ?? 200, { "content-type": type, "cache-control": "no-store" });
      res.end(json ? JSON.stringify(rule.json) : (rule.body ?? ""));
    }
    if (!rule.delayMs) return send();
    const timer = setTimeout(send, rule.delayMs);
    pending.add(res);
    res.on("close", () => {
      clearTimeout(timer);
      pending.delete(res);
    });
  }
  return {
    respond,
    unused: () => rules.find((r) => r.required && !r.used)?.url,
    generated,
    misses,
    hits,
    close() {
      for (const res of pending) res.destroy();
    },
  };
}
