import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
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
