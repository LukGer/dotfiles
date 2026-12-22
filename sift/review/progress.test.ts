import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import plugin, { progress, type ToolEvent } from "./progress.ts";

const call = (tool: string, input: unknown, output?: string): ToolEvent =>
  ({ tool, sessionID: "s1", input, ...(output === undefined ? {} : { status: "completed", result: { output } }) });

for (const [phase, event, expected] of [
  ["before", call("subagent", { agent: "security-review", description: "Security pass" }), { kind: "agent_start", label: "Security pass" }],
  ["after", call("subagent", { agent: "security-review", description: "Security pass" }), { kind: "agent_end", label: "Security pass" }],
  ["after", call("edit", { path: "/store/r.findings" }), { kind: "file", label: "/store/r.findings" }],
  ["after", call("write", { path: "/store/r.md" }), { kind: "file", label: "/store/r.md" }],
  ["after", call("shell", { command: "sift check /store/r.findings" }, "ok: 0 finding(s)"), { kind: "check", ok: true }],
  ["after", call("shell", { command: "sift check /store/r.findings" }, "tldr: missing"), { kind: "check", ok: false }],
  ["after", call("shell", { command: "sift check /store/r.findings" }), { kind: "check", ok: false }],
  ["after", call("read", { path: "/x" }), { kind: "tool", label: "read" }],
  ["before", call("read", { path: "/x" }), null],
] as const) {
  test(`${phase} ${event.tool} ${JSON.stringify(event.input)} is ${JSON.stringify(expected)}`, () => {
    assert.deepEqual(progress(phase, event), expected);
  });
}

for (const [session, recorded] of [["ses_sift1", true], ["ses_child", true], ["ses_other", false], ["ses_child2", false]] as const) {
  test(`tool calls of ${session} are ${recorded ? "" : "not "}recorded`, async (t) => {
    const store = mkdtempSync(join(tmpdir(), "sift-progress-test-"));
    const previous = process.env.SIFT_STORE;
    process.env.SIFT_STORE = store;
    t.after(() => {
      rmSync(store, { recursive: true, force: true });
      if (previous === undefined) delete process.env.SIFT_STORE;
      else process.env.SIFT_STORE = previous;
    });
    const base = join(store, "20261021-120000__owner_repo__42__opencode");
    writeFileSync(`${base}.json`, JSON.stringify({ repo: "owner/repo", pr: 42, session: "ses_sift1" }));
    const hooks = new Map<string, (event: ToolEvent) => Promise<void>>();
    const sessions: Record<string, { parentID?: string }> = { ses_child: { parentID: "ses_sift1" }, ses_child2: { parentID: "ses_other" } };
    await plugin.setup({
      tool: { hook: async (name, callback) => { hooks.set(name, callback); return { dispose: async () => {} }; } },
      session: { get: async ({ sessionID }) => sessions[sessionID] ?? {} },
    });
    const event = (tool: string, input: unknown, output?: string) => ({ ...call(tool, input, output), sessionID: session });
    await hooks.get("execute.before")!(event("subagent", { agent: "bugs", description: "Bug pass" }));
    await hooks.get("execute.after")!(event("shell", { command: "sift check x" }, "ok: 1 finding(s)"));
    await hooks.get("execute.after")!({ ...event("read", { path: "/x" }), status: "error" });
    assert.equal(existsSync(`${base}.progress`), recorded);
    if (recorded) {
      const lines = readFileSync(`${base}.progress`, "utf8").trim().split("\n").map((line) => JSON.parse(line));
      assert.deepEqual(lines.map((line) => [line.session, line.kind]), [["ses_sift1", "agent_start"], ["ses_sift1", "check"], ["ses_sift1", "tool"]]);
    }
  });
}
