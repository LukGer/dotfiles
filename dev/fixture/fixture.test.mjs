import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

test("fixture captures isolate visits, override responses and reject unhandled requests", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "proof-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  writeFileSync(
    join(dir, "app.mjs"),
    `
    export async function listener(req,res){
      const response=await fetch("http://127.0.0.1:"+process.env.PORT+"/api/data");
      const label=await response.text();
      res.setHeader("Content-Type","text/html");
      res.end('<body><button>Retry</button><main style="width:80px;height:40px"></main><script>'+
        'const target=document.querySelector("main");'+
        'if(!sessionStorage.used && !localStorage.used && !document.cookie)target.textContent='+JSON.stringify(label)+';'+
        'sessionStorage.used=localStorage.used="1";document.cookie="used=1";'+
        'history.replaceState(null,"","/");'+
        'document.querySelector("button").onclick=async()=>target.textContent=await (await fetch("/api/data")).text();'+
        '</script>');
    }
  `,
  );
  const stub = { url: "**/api/data", method: "GET", body: "fallback" };
  const shot = {
    screen: "demo",
    path: "/#link",
    clip: { selector: "main", pad: 0 },
    waitFor: { text: "fallback", exact: true },
  };
  const shots = [
    {
      ...shot,
      state: "override",
      stubs: [{ ...stub, body: "override" }],
      waitFor: { text: "override" },
    },
    { ...shot, state: "clean" },
    {
      ...shot,
      state: "retry",
      stubs: [{ ...stub, times: 1, status: 500, body: "failed" }],
      steps: [{ waitFor: { text: "failed" } }, { click: { role: "button", name: "Retry" } }],
    },
    { ...shot, state: "unknown", path: "/api/unknown?private=yes" },
    { ...shot, state: "script", steps: [{ evaluate: "1" }] },
  ];
  writeFileSync(join(dir, "plan.json"), JSON.stringify({ shots }));
  writeFileSync(join(dir, "fixtures.json"), JSON.stringify({ prefixes: ["/api"], stubs: [stub] }));
  const result = spawnSync(
    fileURLToPath(new URL("../../bin/dev", import.meta.url)),
    [
      "proof",
      "fixture",
      "plan.json",
      "--fixtures",
      "fixtures.json",
      "--output",
      "result",
      "--listener",
      "app.mjs",
      "--jobs",
      "1",
      "--port",
      String(20000 + (process.pid % 20000)),
    ],
    { cwd: dir, encoding: "utf8", timeout: 60000 },
  );
  assert.equal(result.status, 1, result.stderr);
  const { shots: entries } = JSON.parse(readFileSync(join(dir, "result/manifest.json")));
  assert.deepEqual(
    entries.map((s) => s.ok),
    [true, true, true, false, false],
    result.stderr,
  );
  assert.deepEqual(entries[3].misses, ["GET /api/unknown"]);
  assert.match(entries[4].error, /Unsupported step evaluate/);
  for (const entry of entries.filter((s) => s.ok)) {
    const png = readFileSync(entry.file);
    assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [160, 80]);
  }
});

test("Sift rows pair revisions, keep one screen title and require every planned image", async (t) => {
  const { states } = await import("./states.mjs");
  const dir = mkdtempSync(join(tmpdir(), "proof-rows-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const main = { screen: "profile", screenTitle: "User profile", state: "default" };
  const detail = {
    ...main,
    screenTitle: "Another title",
    state: "error",
    kind: "state",
    viewports: ["mobile"],
  };
  const shots = [main, detail, { ...detail, state: "validation", verdict: "not-applicable" }];
  const manifest = { commit: "a123456789012345", shots: [] };
  const render = () => states({ shots }, manifest, (rows) => rows);
  for (const [side, state, viewport] of [
    ["before", "default", "desktop"],
    ["after", "default", "desktop"],
    ["after", "error", "mobile"],
  ]) {
    const file = join(dir, side + state + ".png");
    const header = Buffer.alloc(24);
    header.writeUInt32BE(viewport === "mobile" ? 780 : 2880, 16);
    writeFileSync(file, header);
    manifest.shots.push({ screen: "profile", side, state, viewport, ok: true, file });
  }
  const { rows, headline } = render();
  assert.match(headline, /a12345678901/);
  assert.deepEqual(
    rows.map((r) => [r.screen, r.verdict, r.layout]),
    [
      ["User profile", "unchanged", "stack"],
      ["User profile", "shown", "side"],
      ["User profile", "not-applicable", "side"],
    ],
  );
  assert.equal(rows[1].before, null);
  assert.equal(rows[1].after.src, "raw/aftererror.png");
  manifest.shots.pop();
  assert.throws(render, /Missing after image/);
});

test("documents render both revisions, expand tall emails and rasterize a single Letter PDF", async (t) => {
  const { captureDocuments } = await import("./documents.mjs");
  const out = mkdtempSync(join(tmpdir(), "proof-docs-"));
  t.after(() => rmSync(out, { recursive: true, force: true }));
  mkdirSync(join(out, "raw"));
  const context = { out, head: "new", base: "old" };
  const shots = [
    { screen: "mail", state: "paid", viewports: ["desktop", "mobile"] },
    { screen: "receipt", state: "guest", kind: "state" },
    { screen: "receipt", state: "empty", verdict: "not-applicable" },
  ];
  const calls = [];
  const adapter = {
    render({ commit, screen }) {
      calls.push([commit, screen]);
      if (screen === "receipt") return { pdf: true, html: "<p>Receipt</p>" };
      return {
        widths: { desktop: 680, mobile: 390 },
        html:
          '<body style="margin:0"><div style="height:1100px">' +
          commit +
          "</div><script>document.body.remove()</script>",
      };
    },
  };
  const entries = await captureDocuments(adapter, shots, context);
  assert.deepEqual(calls, [
    ["old", "mail"],
    ["new", "mail"],
    ["new", "receipt"],
  ]);
  assert.deepEqual(
    entries.map(({ file }) => {
      const bytes = readFileSync(file);
      return [bytes.readUInt32BE(16), bytes.readUInt32BE(20)];
    }),
    [
      [1360, 2200],
      [780, 2200],
      [1360, 2200],
      [780, 2200],
      [1224, 1584],
    ],
  );
  assert.equal(readFileSync(entries.at(-1).pdf, "ascii").slice(0, 5), "%PDF-");
  for (const [html, reason] of [
    ['<div style="height:1300px">overflow</div>', /exceeds page/],
    ['<img src="https://invalid.example/missing.png">', /Missing document image/],
  ]) {
    await assert.rejects(
      captureDocuments({ render: () => ({ html, pdf: true }) }, [shots[1]], context),
      reason,
    );
    assert(!existsSync(join(out, "documents.json")));
  }
});
