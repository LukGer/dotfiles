import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, symlinkSync, writeFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { synthetic } from "./synthetic.mjs";

test(
  "discover a new generated client and isolate each scenario",
  { skip: !process.env.PROOF_TYPESCRIPT_ROOT },
  (t) => {
    const root = mkdtempSync(join(tmpdir(), "proof-client-"));
    t.after(() => rmSync(root, { recursive: true, force: true }));
    symlinkSync(
      join(process.env.PROOF_TYPESCRIPT_ROOT, "node_modules"),
      join(root, "node_modules"),
    );
    for (const dir of ["clients", "types"])
      mkdirSync(join(root, "src/gen", dir), { recursive: true });
    writeFileSync(
      join(root, "src/gen/clients/list.ts"),
      "import type { ListResponse } from '../types/List.ts'; const route={method:'POST',url:`/teams/${id}/members`}; await request<ListResponse,Error>(route)",
    );
    writeFileSync(
      join(root, "src/gen/types/List.ts"),
      'export type ListResponse={users:{id:string,firstName?:string,email?:string,status:"active"|"paused"}[],userCount:number}; export type DetailResponse={teamId:string, name:string, active:boolean}',
    );
    const client = (name, url) =>
      writeFileSync(
        join(root, "src/gen/clients", name + ".ts"),
        "import type { DetailResponse } from '../types/List.ts'; const route={method:'GET',url:`" +
          url +
          "`}; await request<DetailResponse,Error>(route)",
      );
    client("detail", "/teams/${teamId}");
    client("duplicate", "/same/${teamId}");
    client("ambiguous", "/same/${id}");
    const resolve = synthetic(root, { prefix: "/api" });
    for (const id of ["one", "two"])
      assert.equal(resolve("GET", "/api/teams/" + id).json.teamId, id);
    assert.equal(resolve("GET", "/api/same/one"), undefined);
    assert.equal(resolve("GET", "/api/unknown"), undefined);
    const call = (scenario) =>
      resolve("POST", "/api/teams/4/members", { "POST /teams/:id/members": scenario });
    for (const [mode, count] of [
      ["empty", 0],
      ["dense", 12],
      ["default", 1],
    ]) {
      const { json } = call({ mode });
      assert.equal(json.users.length, count);
      assert.equal(json.userCount, count);
      assert.equal(new Set(json.users.map((x) => x.id)).size, count);
    }
    const { json } = call({ items: [{ status: "paused" }, {}] });
    assert.equal(json.users[0].status, "paused");
    assert.equal(json.users[0].firstName, "Sam");
    assert.equal(json.users[0].id, call({}).json.users[0].id);
    assert.equal(call({ mode: "forbidden" }).status, 403);
    assert.ok(call({ mode: "long" }).json.users[0].firstName.length > 12);
    assert.equal(call({ mode: "error" }).status, 500);
    assert.ok(call({ mode: "loading" }).delayMs);
    assert.equal(resolve("GET", "/api/teams/4/members"), undefined);
    assert.equal(resolve("POST", "/other/teams/4/members"), undefined);
    assert.equal(resolve("POST", "/api/teams/4/members"), undefined);
    assert.throws(() => call({ count: 100000 }));
    assert.throws(() => call({ items: [{ status: "invalid" }] }));
  },
);
