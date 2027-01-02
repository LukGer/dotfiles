import { mkdtempSync, writeFileSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import assert from "node:assert/strict";
import { test } from "node:test";
import { routes } from "./routes.mjs";
import { compileSample, expandVariants, sampleResponse } from "./samples.mjs";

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
      `export type Response = {
        status: "normal" | "blocked", members: { name: string, active: boolean }[],
        count: number, other?: string
      };
      export type Unsupported = { value: unknown };
      export type Booking = {
        canCancel: boolean;
        cancellationDeadlineAt: string | null;
        actions: ({ type: "a" } | { type: "b" })[];
        period: { start: string; end: string; timezone: string }
      };
      export type Recursive = { next: Recursive }`,
    );
    const booking = compileSample(dir, "schema.ts", "Booking");
    const fields = { canCancel: false, cancellationDeadlineAt: null };
    assert.deepEqual(booking({ mode: "empty", fields }), {
      ...fields,
      actions: [],
      period: { start: "2026-01-01T00:00:00Z", end: "2026-01-31T23:59:59Z", timezone: "UTC" },
    });
    for (const [scenario, error] of [
      [{}, /Unsupported response type at actions/],
      [{ mode: "empty", fields: { canCancel: "no" } }, /Invalid sample value/],
      [{ mode: "empty", fields: { renamed: true } }, /Unknown sample field/],
      [{ count: 2, items: [{}] }, /Invalid sample count/],
    ]) assert.throws(() => booking(scenario), error);
    assert.throws(() => sampleResponse(dir, "schema.ts", "Recursive"), /too complex/);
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
