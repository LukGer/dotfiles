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
      res.end('<!doctype html><style>button:hover{color:red}</style><body><button>Retry</button><main style="position:absolute;top:50px;width:80px;height:40px"></main><aside style="position:absolute;top:100px;width:80px;height:40px;overflow:auto"><div style="height:2000px"></div></aside><footer style="position:absolute;top:2000px;width:80px;height:40px">End</footer><script>'+
        'const target=document.querySelector("main");'+
        'if(!sessionStorage.used && !localStorage.used && !document.cookie)target.textContent='+JSON.stringify(label)+';'+
        'sessionStorage.used=localStorage.used="1";document.cookie="used=1";'+
        'history.replaceState(null,"","/");'+
        'document.querySelector("button").onclick=async()=>{target.textContent="Loading";target.textContent=await (await fetch("/api/data")).text()};'+
        'document.querySelector("aside").onscroll=e=>{if(e.target.scrollTop===120)e.target.dataset.scrolled="yes"};'+
        'window.onscroll=()=>{if(scrollY>500)document.querySelector("footer").textContent="Scrolled"};'+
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
    {
      ...shot,
      state: "rejection",
      steps: [{ evaluate: "Promise.reject(new Error('script failed'))" }],
    },
    { ...shot, state: "covered", rejectIfVisible: [{ role: "button", name: "Retry" }] },
    {
      ...shot,
      state: "container",
      steps: [{ scrollTo: { selector: "aside", top: 120 } }],
      clip: { selector: "aside", pad: 0 },
      waitFor: { selector: "aside[data-scrolled=yes]" },
    },
    {
      ...shot,
      state: "hover",
      steps: [{ hover: { selector: "button:has-text('Retry')" } }],
      waitFor: { selector: "button:hover + main", timeout: 600 },
    },
    {
      ...shot,
      state: "scroll",
      clip: { selector: "footer", pad: 0 },
      steps: [{ scrollTo: "footer" }],
      waitFor: { text: "Scrolled" },
    },
    {
      ...shot,
      state: "loading",
      steps: [
        { clickIfVisible: { text: "Absent", timeout: 30 } },
        { clickIfVisible: { role: "button", name: "Retry" } },
      ],
      stubs: [{ ...stub, delayMs: 800 }],
      waitFor: { text: "Loading", timeout: 500 },
    },
    {
      ...shot,
      state: "script",
      steps: [
        {
          evaluate:
            "window.testValue = ':visible >>'; document.querySelector('button').onkeydown = event => {event.preventDefault();document.querySelector('main').textContent = window.testValue + event.key}",
        },
        {
          evaluate:
            "new Promise(resolve => setTimeout(() => {window.testValue += ' ready ';resolve()}, 60))",
        },
        { focus: { role: "button", name: "Retry" } },
        { press: "Enter" },
      ],
      waitFor: { text: ":visible >> ready Enter", timeout: 500 },
    },
    {
      ...shot,
      state: "reload",
      path: "/",
      steps: [
        { evaluate: "localStorage.currency='EUR'; window.oldPage=true" },
        { goto: "/" },
        {
          evaluate:
            "if(!window.oldPage) document.querySelector('main').textContent=localStorage.currency",
        },
      ],
      waitFor: { text: "EUR", timeout: 500 },
    },
    {
      ...shot,
      state: "auto-step",
      steps: [
        {
          evaluate: `const main = document.querySelector('main');
            setTimeout(() => main.textContent = 'Changing', 60);
            setTimeout(() => main.textContent = 'Ready', 120)`,
        },
        { wait: "auto" },
        {
          evaluate:
            "if(document.querySelector('main').textContent!=='Ready') throw Error('too early')",
        },
      ],
      waitFor: { text: "Ready" },
    },
    ...Object.entries({
      fetch: "void fetch('/api/slow').then(done)",
      xhr: "const xhr=new XMLHttpRequest();xhr.open('GET','/api/slow');xhr.onload=done;xhr.send()",
    }).map(([api, request]) => ({
      ...shot,
      state: "auto-" + api,
      steps: [{ evaluate: "const done=()=>document.querySelector('button').remove();" + request }],
      stubs: [{ url: "**/api/slow", body: "ok", delayMs: 250 }],
      settleMs: "auto",
      rejectIfVisible: [{ role: "button", name: "Retry" }],
    })),
    { ...shot, state: "unused", stubs: [{ url: "**/api/other", required: true, json: [] }] },
    { ...shot, state: "unexpected-navigation", steps: [{ goto: "https://example.test/" }] },
  ];
  writeFileSync(join(dir, "plan.json"), JSON.stringify({ shots }));
  writeFileSync(
    join(dir, "fixtures.json"),
    JSON.stringify({ prefixes: ["/api"], localStorage: { currency: "USD" }, stubs: [stub] }),
  );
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
  assert.equal(entries.length, shots.length);
  assert.deepEqual(
    entries.filter((s) => !s.ok).map((s) => s.state),
    ["unknown", "rejection", "covered", "unused", "unexpected-navigation"],
    result.stderr,
  );
  assert.deepEqual(entries[3].misses, ["GET /api/unknown"]);
  assert.match(entries.at(-2).error, /Expected request never reached/);
  assert.match(entries.at(-1).error, /same-page/);
  assert.match(result.stderr, /script failed/);
  assert.match(result.stderr, /Unexpected overlay/);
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

test("parallel captures share one app and isolate server-side and browser requests", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "proof-pool-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  writeFileSync(
    join(dir, "app.mjs"),
    `
    import { appendFileSync } from 'node:fs';
    appendFileSync('starts', 'x');
    export async function listener(req, res) {
      await new Promise(resolve => setTimeout(resolve, 30));
      const first = await fetch('http://127.0.0.1:' + process.env.PORT + '/api/value');
      res.setHeader('content-type', 'text/html');
      res.end('<main>'+await first.text()+'</main><script>fetch("/api/value").then(r=>r.text()).then(v=>document.querySelector("main").append(v))</script>');
    }
  `,
  );
  const shots = ["red", "green", "blue", "yellow"].map((state) => ({
    screen: "colors",
    state,
    path: "/",
    waitFor: { text: state + "!", exact: true, timeout: 800 },
    stubs: [
      { url: "**/api/value", body: "!" },
      { url: "**/api/value", body: state, times: 1, delayMs: 60 },
    ],
  }));
  writeFileSync(join(dir, "plan.json"), JSON.stringify({ shots }));
  writeFileSync(join(dir, "fixtures.json"), JSON.stringify({ prefixes: ["/api"] }));
  const result = spawnSync(
    fileURLToPath(new URL("../../bin/dev", import.meta.url)),
    [
      "proof",
      "fixture",
      "plan.json",
      "--fixtures",
      "fixtures.json",
      "--output",
      "out",
      "--listener",
      "app.mjs",
      "--jobs",
      "2",
      "--port",
      String(41000 + (process.pid % 10000)),
    ],
    { cwd: dir, encoding: "utf8", timeout: 30000 },
  );
  assert.equal(result.status, 0, result.stderr);
  const manifest = JSON.parse(readFileSync(join(dir, "out/manifest.json")));
  assert.equal(manifest.workers, 2);
  assert.deepEqual(
    manifest.shots.map((s) => s.state),
    shots.map((s) => s.state),
  );
  assert.equal(readFileSync(join(dir, "starts"), "utf8"), "x");
});

test("visual checks flag only matching states on the same screen and viewport without changing verdicts", async (t) => {
  const { states } = await import("./states.mjs");
  const dir = mkdtempSync(join(tmpdir(), "proof-checks-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const main = { screen: "map", state: "default", expectChange: true };
  const shots = [
    main,
    { screen: "map", kind: "state", state: "empty", viewports: ["mobile", "desktop"] },
    { screen: "list", state: "default" },
  ];
  const manifest = { commit: "abcd", shots: [] };
  for (const [screen, state, viewport, side] of [
    ["map", "default", "desktop", "before"],
    ["map", "default", "desktop", "after"],
    ["map", "empty", "mobile", "after"],
    ["map", "empty", "desktop", "after"],
    ["list", "default", "desktop", "before"],
    ["list", "default", "desktop", "after"],
  ]) {
    const file = join(dir, manifest.shots.length + ".png");
    writeFileSync(file, Buffer.alloc(24));
    manifest.shots.push({ screen, state, viewport, side, file, ok: true });
  }
  const result = states({ shots }, manifest, (rows) =>
    rows.map((r, i) => ({ ...r, num: "V" + (i + 1) })),
  );
  assert.deepEqual(
    result.checks.map((c) => [c.reason, c.states.map((s) => s.num)]),
    [
      ["identical-states", ["V1", "V3"]],
      ["expected-change", ["V1"]],
    ],
  );
  assert.deepEqual(
    result.rows.map((r) => r.verdict),
    ["unchanged", "shown", "shown", "unchanged"],
  );
});

test("assemble joins independent visits in coverage order before any capture", (t) => {
  const dir = mkdtempSync(join(tmpdir(), "proof-visits-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const save = (name, value) => writeFileSync(join(dir, name + ".json"), JSON.stringify(value));
  const assemble = () =>
    spawnSync(fileURLToPath(new URL("../../bin/dev", import.meta.url)), ["proof", "assemble", "plan.json", "."], {
      cwd: dir,
      encoding: "utf8",
    });
  const screens = { orders: ["default", { state: "open", viewports: ["mobile"] }], profile: ["default"] };
  const meta = { mode: "reviewer", pr: { headSha: "abc" } };
  const orders = { path: "/orders", steps: [{ click: "#open" }], waitFor: { text: "Total" } };
  const profile = { path: "/profile", waitFor: "#name", stubs: [{ url: "**/user", json: { id: 1 } }] };
  save("plan", { meta, screens });
  save("profile", profile);
  save("unused", { path: "/ignored" });
  for (const [visit, error] of [
    [null, /orders.json/],
    [{ ...orders, sides: ["after"] }, /sides/],
    [{ ...orders, steps: [{ evaluate: "1" }] }, /declarative/],
    [{ ...orders, waitFor: "" }, /waitFor/],
    [{ ...orders, path: "//example.com" }, /local path/],
    [{ ...orders, steps: [{ action: "click", locator: "#open" }] }, /one action/],
    [{ ...orders, steps: [{ click: { locator: "#open" } }] }, /locator for click/],
    [{ ...orders, steps: [{ fill: { selector: "#name" } }] }, /fill value/],
    [{ ...orders, rejectIfVisible: { text: "Error" } }, /rejectIfVisible/],
    [{ ...orders, scenarios: { "GET /orders": { count: 51 } } }, /orders.*count/],
    [{ ...orders, scenarios: { "GET /orders": { mode: "invalid" } } }, /orders.*mode/],
  ]) {
    if (visit) save("orders", visit);
    const result = assemble();
    assert.notEqual(result.status, 0);
    assert.equal(result.stdout, "");
    assert.match(result.stderr, error);
  }
  save("orders", orders);
  const result = assemble();
  assert.equal(result.status, 0, result.stderr);
  const plan = JSON.parse(result.stdout);
  assert.deepEqual(Object.keys(plan.screens), Object.keys(screens));
  assert.deepEqual(plan, {
    meta,
    screens: {
      orders: { states: screens.orders, visit: orders },
      profile: { states: screens.profile, visit: profile },
    },
  });
});
