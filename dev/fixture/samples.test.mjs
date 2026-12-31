import { mkdtempSync, writeFileSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import assert from "node:assert/strict";
import { test } from "node:test";
import { routes } from "./routes.mjs";
import { expandVariants, sampleResponse } from "./samples.mjs";

const shot = {
  screen: "report",
  state: "normal",
  kind: "main",
  verdict: "unchanged",
  stubs: [{ url: "**/results", json: { rows: [{ name: "North", id: 12 }], total: 3 } }],
};
for (const [path, mode, check] of [
  ["rows.*.name", "long", (x) => x.rows[0].name.length > 60 && x.rows[0].id === 12],
  ["rows.*.name", "unbroken", (x) => !x.rows[0].name.includes(" ") && x.rows[0].name.length > 60],
  ["rows", "empty", (x) => x.rows.length === 0],
  ["total", "large", (x) => x.total > 100000],
])
  test("generate " + mode + " without changing the original", () => {
    const plan = {
      shots: [{ ...shot, variants: [{ state: mode, changes: { ["0.json." + path]: mode } }] }],
    };
    const [base, variant] = expandVariants(plan.shots);
    assert.deepEqual(base, shot);
    assert(check(variant.stubs[0].json));
    assert.equal(variant.verdict, undefined);
    assert.deepEqual(variant.sides, ["before", "after"]);
    assert.deepEqual(expandVariants([base, variant]), [base, variant]);
  });
test("reject a stale variant path", () =>
  assert.throws(
    () =>
      expandVariants([
        { ...shot, variants: [{ state: "bad", changes: { "0.json.missing": "long" } }] },
      ]),
    /missing/,
  ));
test(
  "generate nested TypeScript response with stable values",
  { skip: !process.env.PROOF_TYPESCRIPT_ROOT },
  (t) => {
    const dir = mkdtempSync(join(tmpdir(), "proof-types-"));
    t.after(() => rmSync(dir, { recursive: true, force: true }));
    symlinkSync(join(process.env.PROOF_TYPESCRIPT_ROOT, "node_modules"), join(dir, "node_modules"));
    writeFileSync(
      join(dir, "schema.ts"),
      'export type Response={status:"normal"|"blocked",members:{name:string,active:boolean}[], count:number, other?:string}; export type Unsupported = { value: unknown }',
    );
    const sample = sampleResponse(dir, "schema.ts", "Response");
    assert.deepEqual(sample, {
      status: "normal",
      members: [{ name: "Sam Rivera", active: true }],
      count: 1,
    });
    assert.throws(() => sampleResponse(dir, "schema.ts", "Missing"), /Missing response type/);
    assert.throws(
      () => sampleResponse(dir, "schema.ts", "Unsupported"),
      /Unsupported response type/,
    );
    assert.throws(() => sampleResponse(dir, "../outside.ts", "Response"), /Expected a frontend/);
  },
);

for (const [method, override, expected] of [
  ["GET", false, 200],
  ["GET", true, 404],
  ["POST", false, 501],
])
  test("sample fallback " + method + " " + expected, () => {
    const active = routes(
      override ? [{ url: "**/api/user*", status: 404, json: {} }] : [],
      (method) => (method === "GET" ? { json: { id: 1 } } : undefined),
    );
    let status;
    active.respond(
      { url: "/api/user?private=x", method, headers: { host: "localhost" } },
      {
        writeHead(n) {
          status = n;
          return this;
        },
        end() {},
      },
    );
    assert.equal(status, expected);
    assert.deepEqual([...active.generated], expected === 200 ? ["GET /api/user"] : []);
    assert.deepEqual([...active.misses], expected === 501 ? ["POST /api/user"] : []);
  });
