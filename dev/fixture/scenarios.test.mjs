import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

test("draft scenarios from committed screen changes using only trusted navigation", (t) => {
  const cwd = mkdtempSync(join(tmpdir(), "proof-scenarios-"));
  t.after(() => rmSync(cwd, { recursive: true, force: true }));
  function write(path, text) {
    mkdirSync(dirname(join(cwd, path)), { recursive: true });
    writeFileSync(join(cwd, path), text);
  }
  const git = (...args) => execFileSync("git", args, { cwd, encoding: "utf8" }).trim();
  function commit() {
    git("add", "src");
    git(
      "-c",
      "user.name=Proof",
      "-c",
      "user.email=proof@example.test",
      "-c",
      "commit.gpgsign=false",
      "commit",
      "-qm",
      "fixture",
    );
    return git("rev-parse", "HEAD");
  }
  git("init", "-q");
  const source = "src/routes/_layout/orders.tsx";
  write(
    source,
    `import {Orders} from "~/Orders";\nexport const Route=createFileRoute('/_layout/orders')({component:Orders})`,
  );
  write("src/Orders.tsx", "export const Orders=()=>null;");
  write("src/routes/unrelated.tsx", "export const Route=createFileRoute('/other')({})");
  const base = commit();
  write(
    "src/Orders.tsx",
    `import {useOrders} from "./gen/hooks/useOrders";\nexport const Orders=()=>useOrders({ kind: "open" });`,
  );
  write("src/gen/hooks/useOrders.ts", `import {orders} from "../clients/orders.ts";`);
  write("src/gen/clients/orders.ts", "const res={ method: 'GET', url: `/orders` };");
  write(
    "src/Orders.browser.test.tsx",
    `it('shows open orders', async () => {
    await userEvent.click(screen.getByRole('button', { name: 'open' }));
    await userEvent.click(screen.getByRole('button', { name: 'untrusted' }));
  });`,
  );
  const head = commit();
  write("src/Orders.tsx", "throw Error('wrong checkout')");
  const visit = { path: "/app/orders", waitFor: { text: "Orders" } };
  const url = "**/orders?kind=open";
  for (const [method, json, expected] of [
    ["GET", [{ id: 1 }], ["loading", "request-fails", "empty"]],
    ["GET", {}, ["loading", "request-fails"]],
    ["POST", [], []],
  ]) {
    write(
      "pack.json",
      JSON.stringify({
        screens: {
          orders: { source, visit, buttons: { open: { text: "Open orders" } } },
          other: { source: "src/routes/unrelated.tsx", visit },
        },
        stubs: [{ url, method, json }],
      }),
    );
    const cli = fileURLToPath(new URL("../../bin/dev", import.meta.url));
    const plan = JSON.parse(
      execFileSync(
        cli,
        [
          "proof",
          "scenarios",
          base,
          head,
          "--pr",
          "https://example.test/1",
          "--fixtures",
          "pack.json",
        ],
        { cwd },
      ),
    );
    assert.deepEqual(
      plan.shots.map((s) => s.state),
      ["default", "select-open", ...expected],
    );
    assert.deepEqual(plan.discovery.tests, ["shows open orders"]);
    assert.deepEqual(
      plan.discovery.routes.map((r) => r.path),
      ["/orders"],
    );
    assert.equal(plan.shots[1].steps[0].click.name, "open");
    for (const shot of plan.shots.slice(2)) {
      assert.deepEqual(shot.sides, ["after"]);
      assert.equal(shot.steps[0].click.name, "open");
      assert.equal(shot.stubs[0].required, true);
      assert.equal(shot.stubs[0].url, url);
    }
  }
});

test("the agent selects exact states and can add an interaction without discovery", async () => {
  const { expandPlan } = await import("./plan.mjs");
  const probe = "**/orders?kind=open";
  const pack = {
    stubs: [{ url: probe, json: [{ id: 1 }] }],
    screens: { orders: { visit: { path: "/orders", waitFor: "main" }, buttons: { open: "h2" } } },
  };
  const capture = (states) => expandPlan({ probe, screens: { orders: states } }, pack);
  const shots = capture(["select-open", "empty", { state: "archive", path: "/archive" }]);
  assert.deepEqual(
    shots.map((s) => s.state),
    ["select-open", "empty", "archive"],
  );
  assert.equal(shots[1].steps[0].click.name, "open");
  assert.equal(shots[2].path, "/archive");
  assert.equal(capture(["empty"])[0].steps, undefined);
  assert.throws(() => capture(["typo"]), /Unknown state orders\/typo/);
});
