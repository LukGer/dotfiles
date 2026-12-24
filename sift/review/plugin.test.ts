import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, existsSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CATEGORIES, SEVERITIES, VERDICTS } from "./lib.ts";

// Findings are checked by the debug build that `cargo test` leaves behind.
process.env.SIFT_BIN = join(import.meta.dirname, "../desktop/target/debug/sift");
const SESSION = "ses_sifttest";
const META = { repo: "o/r", pr: 7, sha: "abc", session: SESSION, title: "Example", tool: "opencode", model: "openai/gpt-6.2-sol#high", verification_model: "openai/gpt-6-luna", middle_model: "openai/gpt-6.1-terra#high", mode: "specialists" };

// A shared OpenCode server with one sift review in its store. The plugin finds the
// review from the session alone, so nothing reaches it through the environment.
async function server(t: any, { selection = undefined as string | false | undefined, sessions = {} as Record<string, { parentID?: string }> } = {}) {
  const store = mkdtempSync(join(tmpdir(), "sift-opencode-test-"));
  const out = join(store, "20260101-000000__o_r__7__opencode-test");
  writeFileSync(`${out}.json`, JSON.stringify({ ...META, cwd: store }));
  const previous = process.env.SIFT_STORE;
  process.env.SIFT_STORE = store;
  t.after(() => {
    rmSync(store, { recursive: true, force: true });
    if (previous === undefined) delete process.env.SIFT_STORE;
    else process.env.SIFT_STORE = previous;
  });
  const tools = new Map<string, any>();
  const hooks = new Map<string, any>();
  const synthetic: { sessionID: string; text: string }[] = [];
  const open = new Set<object>();
  const registration = () => {
    const held = { dispose: async () => { open.delete(held); } };
    open.add(held);
    return held;
  };
  const plugin = (await import("./plugin.ts")).default;
  const cleanup = await plugin.setup({
    websearch: {
      transform: async (f: any) => { f({ default: { get: () => selection, set: (value: any) => selection = value } }); return registration(); },
    },
    tool: {
      transform: async (f: any) => { f({ add: (tool: any) => tools.set(tool.name, tool) }); return registration(); },
      hook: async (name: string, f: any) => { hooks.set(name, f); return registration(); },
    },
    session: {
      get: async ({ sessionID }: { sessionID: string }) => sessions[sessionID] ?? {},
      hook: async (name: string, f: any) => { hooks.set(name, f); return registration(); },
      synthetic: async (message: { sessionID: string; text: string }) => { synthetic.push(message); },
    },
  });
  return {
    out, tools, synthetic, cleanup,
    selection: () => selection,
    open: () => open.size,
    before: (event: any) => hooks.get("execute.before")({ sessionID: SESSION, ...event }),
    idle: (event: any) => hooks.get("experimental.idle")({ sessionID: SESSION, background: [], ...event }),
  };
}

test("the words for findings are the ones that sift check and the reviewer know", async (t) => {
  const s = await server(t);
  const save = (input: any) => s.tools.get("save_finding").execute({ ...finding, ...input }, orchestrator);
  const verification = [{ model: "m", verdict: "unknown", reason: "r" }];
  for (const [input, words] of [[{ category: "unknown" }, CATEGORIES], [{ severity: "unknown" }, SEVERITIES], [{ verification }, VERDICTS]] as const) {
    await assert.rejects(save(input), (error: Error) => error.message.endsWith(` ${words.join(", ")}`));
  }
  const reviewer = readFileSync(join(import.meta.dirname, "agents/sift-reviewer.md"), "utf8");
  for (const words of [CATEGORIES, SEVERITIES]) assert.ok(reviewer.includes(`(${words.join("/")})`));
});

const orchestrator = { sessionID: SESSION, agent: "pr-review", signal: new AbortController().signal };
const finding = { file: "a.ts", line: 2, anchor: "bad()", category: "bug", severity: "P1", title: "Crash", comment: "Handle the missing value." };
const finish = { tldr: "Fix the crash.", dropped: [], passes: [{ specialist: "correctness", status: "ran" }], coverage_gaps: [] };

for (const configured of [undefined, false, "tavily", "random"]) {
  test(`web search needs no provider form (configured: ${configured})`, async (t) => {
    const s = await server(t, { selection: configured });
    assert.equal(s.selection(), configured ?? "random", "Web Search would ask for a provider in a headless review");
    assert.notEqual(s.open(), 0);
    await s.cleanup();
    assert.equal(s.open(), 0, "every registration is disposed");
  });
}

test("review tools validate, deduplicate, and finish only in the orchestrator", async (t) => {
  const s = await server(t);
  const save = (input: any, context = orchestrator) => s.tools.get("save_finding").execute(input, context);
  await assert.rejects(save(finding, { ...orchestrator, agent: "sift-reviewer" }), /orchestrator/);
  await assert.rejects(save(finding, { ...orchestrator, sessionID: "ses_other" }), /orchestrator/);
  await assert.rejects(save({ ...finding, category: "invalid" }), /category/);
  assert.equal(existsSync(`${s.out}.findings`), false);
  await save({ ...finding, verification: [{ model: "openai/gpt-6-luna", verdict: "uncertain", reason: "Caller configuration unavailable." }] });
  await assert.rejects(save(finding), /duplicate/);
  await s.tools.get("finish_review").execute(finish, orchestrator);
  const saved = JSON.parse(readFileSync(`${s.out}.findings`, "utf8"));
  assert.equal(saved.findings.length, 1);
  assert.equal(saved.findings[0].verification[0].verdict, "uncertain");
  assert.match(readFileSync(`${s.out}.md`, "utf8"), /uncertain.*Caller configuration unavailable/);
});

test("specialist and verification passes keep to the review's models and budget", async (t) => {
  const s = await server(t);
  const pass = (input: any) => s.before({ tool: "subagent", input });
  await pass({ agent: "sift-reviewer", model: "openai/gpt-6.1-terra#high" });
  await assert.rejects(pass({ agent: "sift-reviewer", model: "openai/gpt-6-luna" }), /middle model/);
  await assert.rejects(pass({ agent: "sift-verifier", model: "openai/gpt-6.2-sol#high" }), /cheap|verification model/);
  for (const extra of [{ sessionID: "old" }, { background: true }]) {
    await assert.rejects(pass({ agent: "sift-verifier", model: "openai/gpt-6-luna", ...extra }), /fresh foreground/);
  }
  await pass({ agent: "sift-verifier", model: "openai/gpt-6-luna" });
  await assert.rejects(pass({ agent: "sift-verifier", model: "openai/gpt-6-luna" }), /already|once/);
  await pass({ agent: "sift-verifier", model: "openai/gpt-6.2-sol#high" });
  await assert.rejects(pass({ agent: "sift-verifier", model: "openai/gpt-6.2-sol#high" }), /already|once/);
});

test("a run that continues a review follows its new metadata", async (t) => {
  const s = await server(t);
  const pass = () => s.before({ tool: "subagent", input: { agent: "sift-reviewer", model: META.middle_model } });
  await pass();
  writeFileSync(`${s.out}.json`, JSON.stringify({ ...META, mode: "single" }));
  await assert.rejects(pass(), /one pass/);
  writeFileSync(`${s.out}.json`, JSON.stringify({ ...META, verification_model: "acme/small" }));
  await s.before({ tool: "subagent", input: { agent: "sift-verifier", model: "acme/small" } });
});

for (const session of ["ses_child", "ses_grandchild"]) {
  test(`${session} is asked about again when a lookup failed`, async (t) => {
    const sessions: Record<string, any> = { ses_grandchild: { parentID: "ses_child" }, get ses_child() { throw new Error("service busy"); } };
    const s = await server(t, { sessions });
    const edit = () => s.before({ tool: "edit", input: { path: "a" }, sessionID: session });
    await edit();
    Object.defineProperty(sessions, "ses_child", { value: { parentID: SESSION } });
    await assert.rejects(edit(), /read-only/);
  });
}

const writes = [["edit", { path: "a" }], ["shell", { command: "git commit -am x" }], ["subagent", { agent: "general" }]] as const;
for (const [session, guarded] of [[SESSION, true], ["ses_child", true], ["ses_grandchild", true], ["ses_mine", false], ["ses_siftunknown", false]] as const) {
  test(`read-only guard ${guarded ? "covers" : "skips"} ${session}`, async (t) => {
    const s = await server(t, { sessions: { ses_child: { parentID: SESSION }, ses_grandchild: { parentID: "ses_child" } } });
    for (const [tool, input] of writes) {
      const call = s.before({ tool, input, sessionID: session });
      if (guarded) await assert.rejects(call, /read-only|sift-reviewer/);
      else await call;
    }
    await s.before({ tool: "shell", input: { command: "git diff" }, sessionID: session });
  });
}

test("an unfinished review is told to carry on instead of waiting for a human", async (t) => {
  const s = await server(t);
  await s.idle({ background: [{ kind: "subagent", sessionID: SESSION, childSessionID: "ses_child", agent: "sift-reviewer", description: "Quality pass" }] });
  await s.idle({ sessionID: "ses_mine" });
  assert.deepEqual(s.synthetic, [], "only an unfinished review's own idle, with nothing of its own still running, needs a nudge");
  for (let i = 0; i < 5; i++) await s.idle({});
  assert.equal(s.synthetic.length, 2, "the nudges are bounded, so a review that cannot finish still ends");
  assert.ok(s.synthetic.every((m) => m.sessionID === SESSION && /no human/i.test(m.text) && /finish_review/.test(m.text)));
});

test("a finished review goes idle without a nudge", async (t) => {
  const s = await server(t);
  await s.tools.get("finish_review").execute(finish, orchestrator);
  await s.idle({});
  assert.deepEqual(s.synthetic, []);
});
