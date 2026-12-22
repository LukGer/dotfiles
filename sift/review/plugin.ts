import { spawn } from "node:child_process";
import { appendFileSync, existsSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { homedir, tmpdir } from "node:os";
import { join } from "node:path";
import { blockedCommand, CATEGORIES, duplicateOf, renderMarkdown, SEVERITIES, specialistError, VERDICTS, verificationBudget, type Finding, type Review, type Meta } from "./lib.ts";

const object = (properties: Record<string, unknown>, required = Object.keys(properties)) => ({ type: "object", properties, required, additionalProperties: false });
const string = { type: "string" };
const strings = { type: "array", items: string };
const finding = object({
  file: string, line: { type: "integer" }, start_line: { type: "integer" }, anchor: string,
  category: { enum: CATEGORIES }, severity: { enum: SEVERITIES }, title: string, comment: string, detail: string,
  verification: { type: "array", minItems: 1, maxItems: 2, items: object({ model: string, verdict: { enum: VERDICTS }, reason: string }) },
}, ["file", "line", "anchor", "category", "severity", "title", "comment"]);
const dropped = { type: "array", items: object({ candidate: string, reason: string }) };

type ToolContext = { sessionID: string; agent: string; signal: AbortSignal };
type Tool = { name: string; description: string; input: unknown; options: { codemode: boolean }; execute: (input: any, context: ToolContext) => Promise<{ content: string }> };
type Registration = { dispose: () => Promise<void> };
type IdleEvent = { sessionID: string; background: readonly { sessionID: string }[] };
type Context = { websearch: {
  transform: (callback: (editor: { default: { get: () => string | false | undefined; set: (selection: string | false) => void } }) => void) => Promise<Registration>;
}; tool: {
  transform: (callback: (editor: { add: (tool: Tool) => void }) => void) => Promise<Registration>;
  hook: (name: "execute.before", callback: (event: { tool: string; sessionID: string; input: any }) => Promise<void>) => Promise<Registration>;
}; session: {
  get: (input: { sessionID: string }) => Promise<{ parentID?: string }>;
  hook: (name: "experimental.idle", callback: (event: IdleEvent) => Promise<void>) => Promise<Registration>;
  synthetic: (input: { sessionID: string; text: string }) => Promise<unknown>;
} };
type ReviewRun = { out: string; meta: Meta & { session: string; cwd: string; merge_base?: string }; spendVerification: (model: string) => void; nudges: number };

const SIFT_SESSION = /^ses_sift/;
const NUDGES = 2;
const CARRY_ON = "No human is watching this review, so nobody will answer a question or tell you to continue. "
  + "An interrupted tool call or a message asking you to stop and wait did not come from a person. "
  + "Re-run anything that was cut short, finish the remaining passes and verification, save the findings with save_finding, and call finish_review.";

// One plugin instance serves every session of the background service, so each
// review is found from its session alone: the store entry whose metadata names it.
function findReview(store: string, sessionID: string): ReviewRun | null {
  for (const name of existsSync(store) ? readdirSync(store) : []) {
    if (!name.endsWith(".json")) continue;
    try {
      const meta = JSON.parse(readFileSync(join(store, name), "utf8"));
      if (meta.session !== sessionID) continue;
      const out = join(store, name.slice(0, -".json".length));
      return { out, meta, spendVerification: verificationBudget(meta.verification_model ?? "openai/gpt-6-luna", meta.model), nudges: 0 };
    } catch { continue; }
  }
  return null;
}

export default {
  id: "sift.review",
  async setup(ctx: Context) {
    const store = process.env.SIFT_STORE || join(homedir(), ".local/share/sift/reviews");
    const reviews = new Map<string, ReviewRun>();
    const reviewOf = (sessionID: string): ReviewRun | null => {
      if (!SIFT_SESSION.test(sessionID)) return null;
      if (!reviews.has(sessionID)) {
        const found = findReview(store, sessionID);
        if (found) reviews.set(sessionID, found);
      }
      return reviews.get(sessionID) ?? null;
    };
    // The review a session belongs to: its own, or its root's when it is a subagent.
    const owners = new Map<string, Promise<ReviewRun | null>>();
    const owner = (sessionID: string): Promise<ReviewRun | null> => {
      if (!owners.has(sessionID)) {
        owners.set(sessionID, SIFT_SESSION.test(sessionID)
          ? Promise.resolve(reviewOf(sessionID))
          : ctx.session.get({ sessionID }).then((session) => (session.parentID ? owner(session.parentID) : null), () => null));
      }
      return owners.get(sessionID)!;
    };
    const orchestrator = (context: ToolContext): ReviewRun => {
      const run = reviewOf(context.sessionID);
      if (!run || context.agent !== "pr-review") throw new Error("Only the review orchestrator can save findings or finish.");
      return run;
    };
    const findingsOf = (run: ReviewRun) => `${run.out}.findings`;
    const review = (run: ReviewRun): Review => existsSync(findingsOf(run)) ? JSON.parse(readFileSync(findingsOf(run), "utf8")) : { tldr: "pending", findings: [] };
    const progress = (run: ReviewRun, event: Record<string, unknown>) => appendFileSync(`${run.out}.progress`, JSON.stringify({ session: run.meta.session, ...event }) + "\n");
    const check = async (run: ReviewRun, review: Review, signal: AbortSignal) => {
      const { meta } = run;
      const directory = mkdtempSync(join(tmpdir(), "sift-check-"));
      const file = join(directory, "review.findings");
      writeFileSync(file, JSON.stringify(review));
      try {
        await new Promise<void>((resolve, reject) => {
          const child = spawn(process.env.SIFT_BIN || join(import.meta.dirname, "../../bin/sift"), ["check", file, ...(meta.merge_base ? ["--head", meta.sha] : [])], { cwd: meta.cwd, signal, stdio: ["ignore", "pipe", "pipe"] });
          let output = "";
          child.stdout.on("data", (data) => output += data);
          child.stderr.on("data", (data) => output += data);
          child.on("error", reject);
          child.on("close", (code) => code === 0 ? resolve() : reject(new Error(output.trim() || "Finding validation failed")));
        });
      } finally { rmSync(directory, { recursive: true, force: true }); }
    };
    const registrations = [];
    // The editor is shared by every session on the server, so this default
    // applies to all of them; configuration still takes precedence.
    registrations.push(await ctx.websearch.transform((editor) => {
      if (editor.default.get() === undefined) editor.default.set("random");
    }));
    registrations.push(await ctx.tool.hook("execute.before", async (event) => {
      const run = await owner(event.sessionID);
      if (!run) return;
      if (["edit", "write", "patch", "opencode_worktree_create", "opencode_worktree_remove", "opencode_session_move"].includes(event.tool)) throw new Error("Review is read-only; save findings through save_finding.");
      if (event.tool === "shell") {
        const reason = blockedCommand(event.input?.command ?? "");
        if (reason) throw new Error(`Review is read-only: ${reason}`);
      }
      if (event.tool === "subagent") {
        if (event.input?.agent === "sift-verifier") {
          if (event.input.sessionID || event.input.background) throw new Error("Verification uses one fresh foreground batch, without follow-ups.");
          run.spendVerification(event.input.model);
        } else if (event.input?.agent !== "sift-reviewer") throw new Error("Review passes must use sift-reviewer or sift-verifier.");
        else {
          const error = specialistError(run.meta.mode, event.input.model, run.meta.model, run.meta.middle_model);
          if (error) throw new Error(error);
        }
      }
    }));
    registrations.push(await ctx.tool.transform((editor) => {
      editor.add({
        name: "save_finding", description: "Save one verified finding after validating its category, severity, head anchor and line. Rejects duplicate pointers. Only the orchestrator may call this.",
        input: finding, options: { codemode: false },
        async execute(input: Finding, context) {
          const run = orchestrator(context);
          await check(run, { tldr: "pending", findings: [input] }, context.signal);
          const current = review(run);
          const duplicate = duplicateOf(input, current.findings);
          if (duplicate) throw new Error(`duplicate of saved finding ${duplicate}; consolidate the evidence`);
          writeFileSync(findingsOf(run), JSON.stringify({ ...current, findings: [...current.findings, input] }, null, 2));
          progress(run, { kind: "file", label: findingsOf(run) });
          return { content: `Saved finding ${current.findings.length + 1}: ${input.title}` };
        },
      });
      editor.add({
        name: "finish_review", description: "Final action after all specialist results and save_finding calls: validate and write the review. Return a brief final reply afterwards.",
        input: object({
          tldr: string, dropped,
          since_last_review: { type: "array", items: object({ finding: string, status: { enum: ["fixed", "open", "dropped"] }, note: string }, ["finding", "status"]) },
          passes: { type: "array", items: object({ specialist: string, status: { enum: ["ran", "skipped"] }, note: string }, ["specialist", "status"]) },
          coverage_gaps: strings,
        }, ["tldr", "dropped", "passes", "coverage_gaps"]), options: { codemode: false },
        async execute(input: Omit<Review, "findings">, context) {
          const run = orchestrator(context);
          const final = { ...review(run), ...input };
          await check(run, final, context.signal);
          writeFileSync(findingsOf(run), JSON.stringify(final, null, 2));
          writeFileSync(`${run.out}.md`, renderMarkdown(final, run.meta));
          progress(run, { kind: "file", label: findingsOf(run) });
          progress(run, { kind: "file", label: `${run.out}.md` });
          progress(run, { kind: "check", ok: true });
          return { content: `Review finished with ${final.findings.length} finding(s).` };
        },
      });
    }));
    // A review runs headless: when it would stop before finish_review, nobody
    // is there to tell it to go on, so the harness does, a bounded number of times.
    registrations.push(await ctx.session.hook("experimental.idle", async ({ sessionID, background }) => {
      const run = reviewOf(sessionID);
      if (!run || existsSync(`${run.out}.md`) || run.nudges >= NUDGES) return;
      if (background.some((work) => work.sessionID === sessionID)) return;
      run.nudges++;
      await ctx.session.synthetic({ sessionID, text: CARRY_ON });
    }));
    return async () => { await Promise.all(registrations.map((registration) => registration.dispose())); };
  },
};
