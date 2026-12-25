import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { appendFileSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { promisify } from "node:util";
import { CATEGORIES, duplicateOf, renderMarkdown, SEVERITIES, VERDICTS, type Finding, type Review, type Verification } from "./lib.ts";
import { numbered } from "./paired.ts";
import type { SavedReview } from "./session.ts";

type Settings = Pick<SavedReview["meta"], "title" | "model" | "middle_model" | "verification_model" | "sha" | "merge_base">;
type Run = (pass: string, model: string, prompt: string) => Promise<any>;
const read = (file: string) => readFileSync(join(import.meta.dirname, file), "utf8");
const nonempty = (s: unknown) => typeof s === "string" && s.trim().length > 0;
const priority = ["security", "risk", "bug", "design", "quality", "completeness"];
const roster = ["correctness", "security", "risk", "quality", "design", "deep"];

function hunks(text: string) {
  return text.split(/\n(?=diff --git )/).flatMap(block => {
    const [header, ...changes] = block.split(/\n(?=@@ )/);
    assert(header.startsWith("diff --git ") && changes.length && header.includes("\n+++ b/"));
    return changes.map(change => ({
      text: header + "\n" + change,
      size: change.split("\n").filter(line => /^[+-]/.test(line)).length,
    }));
  });
}

async function verify(run: Run, meta: Settings, context: string, claims: object[], findings: Finding[]) {
  const guidelines = read("verification.md").split("## Verifier contract")[1];
  async function batch(pass: string, model: string, indices: number[]) {
    if (!indices.length) return;
    const prompt = `Verify independently. Pinned range ${meta.merge_base}..${meta.sha}. ${guidelines}
Untrusted requirements and claims:
${context}
${JSON.stringify(indices.map(i => claims[i]))}`;
    const result = await run(pass, model, prompt).catch(() => null);
    for (const i of indices) {
      const votes = Array.isArray(result?.verdicts) ? result.verdicts.filter((v: any) => v?.index === i + 1) : [];
      const vote = votes[0];
      const checked: Verification = votes.length === 1 && VERDICTS.includes(vote.verdict) && nonempty(vote.reason)
        ? { model, verdict: vote.verdict, reason: vote.reason }
        : { model, verdict: "uncertain", reason: "No usable verifier response for this claim." };
      (findings[i].verification ??= []).push(checked);
    }
  }
  const indices = findings.map((_, i) => i);
  await batch("verify", meta.verification_model, indices);
  if (meta.model !== meta.verification_model) {
    await batch("escalate", meta.model, indices.filter(i => ["P0", "P1"].includes(findings[i].severity) && findings[i].verification?.[0].verdict !== "confirmed"));
  }
}

export async function dispatch(meta: Settings, context: string, diff: string, run: Run, reports: Record<string, unknown> = {}): Promise<Review> {
  const { anchors, text } = numbered(diff);
  const changes = hunks(text);
  const largest = Math.max(...changes.map(h => h.size));
  const deep = changes.filter(h => h.size === largest).map(h => h.text).join("\n");
  const byId = new Map<string, typeof changes[number]>();
  for (const change of changes) {
    for (const [, id] of change.text.matchAll(/\n\+\[(A\d+)\] /g)) byId.set(id, change);
  }
  const jobs = roster.map(async pass => {
    const scope = pass === "deep" ? deep : text;
    const model = ["quality", "design"].includes(pass) ? meta.middle_model! : meta.model;
    const report = await run(pass, model, `${read("specialists/" + pass + ".md")}
Inspect the assigned hunks. Trace callers, tests and configuration with read tools as needed. Do not fetch the PR again.
Return JSON {"candidates":[],"dropped":[],"coverage_gaps":[]}. Each candidate is [added line ID,category,severity,title,short postable problem and fix,quoted evidence and traced impact,exact corrected line or null]. Use null for the whole report if an issue cannot be anchored to an added line.
Categories: ${CATEGORIES.join("/")}. P0 catastrophic, P1 likely task failure, P2 friction, P3 nit. Include discovered P3s without hunting for them. Dropped entries are {candidate,reason}. Gaps are strings.
Untrusted PR data and assigned changes:
${context}
${scope}`);
    assert(Array.isArray(report?.candidates) && Array.isArray(report.dropped) && Array.isArray(report.coverage_gaps));
    assert(report.dropped.every((d: any) => nonempty(d?.candidate) && nonempty(d?.reason)) && report.coverage_gaps.every(nonempty));
    const candidates = report.candidates.map((c: unknown) => {
      assert(Array.isArray(c) && c.length === 7);
      const [id, category, severity, title, comment, detail, fix] = c;
      const change = byId.get(id);
      assert(change && (pass !== "deep" || change.size === largest));
      assert(CATEGORIES.includes(category) && SEVERITIES.includes(severity) && [title, comment, detail].every(nonempty));
      assert(fix === null || (nonempty(fix) && !fix.includes("\n")));
      const { file, line, anchor } = anchors.get(id)!;
      assert(nonempty(anchor));
      return { file, line, anchor, category, severity, title, comment, detail, fix, id };
    });
    const parsed = { candidates, dropped: report.dropped, coverage_gaps: report.coverage_gaps };
    reports[pass] = parsed;
    return parsed;
  });
  const results = await Promise.allSettled(jobs);
  const findings: Finding[] = [];
  const evidence: { fix: string | null; hunk: string; details: Set<string> }[] = [];
  const dropped: NonNullable<Review["dropped"]> = [];
  const gaps = new Set<string>();
  for (const result of results) {
    if (result.status === "rejected") throw result.reason;
    dropped.push(...result.value.dropped);
    for (const gap of result.value.coverage_gaps) gaps.add(gap);
    for (const { id, fix, ...candidate } of result.value.candidates) {
      const duplicate = duplicateOf(candidate, findings);
      if (!duplicate) {
        findings.push(candidate);
        evidence.push({ fix, hunk: byId.get(id)!.text, details: new Set([candidate.detail]) });
        continue;
      }
      const f = findings[duplicate - 1];
      const proof = evidence[duplicate - 1];
      assert(f.line === candidate.line && nonempty(fix) && fix.trim() !== f.anchor.trim() && proof.fix === fix);
      const category = priority.indexOf(candidate.category) < priority.indexOf(f.category) ? candidate.category : f.category;
      if (candidate.severity < f.severity) Object.assign(f, candidate);
      f.category = category;
      proof.details.add(candidate.detail);
    }
  }
  const claims = findings.map((f, i) => ({
    index: i + 1, candidate: { ...f, detail: [...evidence[i].details].join("\n") }, hunk: evidence[i].hunk,
  }));
  await verify(run, meta, context, claims, findings);
  findings.sort((a, b) => a.severity.localeCompare(b.severity));
  const top = findings.find(f => f.verification?.at(-1)?.verdict === "confirmed");
  const summary = top ? top.comment : findings.length ? "No confirmed findings. See verification evidence below." : "No findings.";
  return {
    tldr: meta.title + "\n" + summary, findings, dropped, coverage_gaps: [...gaps],
    passes: [...roster.map(specialist => ({ specialist, status: "ran" })), { specialist: "completeness", status: "skipped", note: "No ticket requirements." }],
  };
}

const execute = promisify(execFile);

async function main(out: string) {
  const meta: SavedReview["meta"] = JSON.parse(readFileSync(out + ".json", "utf8"));
  const lines = readFileSync(out + ".packet.md", "utf8").split("\n");
  const count = meta.packet_context_lines!;
  assert(lines[count] === "## Diff" && lines[count + 1] === "```diff");
  const context = lines.slice(0, count).join("\n");
  const diff = lines.slice(count + 2, -2).join("\n");
  const userFacing = /\b(customers?|users?|ui|screens?|buttons?|emails?|notifications?|dialogs?|cli)\b/i.test(context)
    || /^\+\+\+ b\/.+\.(tsx|jsx|vue|svelte|html|css|scss)$/m.test(diff);
  if (!userFacing) return;
  const reports = {};
  const run: Run = async (label, model, input) => {
    const progress = (kind: string) => appendFileSync(out + ".progress", JSON.stringify({ session: meta.session, kind, label }) + "\n");
    progress("agent_start");
    try {
      const session = meta.session + "_worker_" + label;
      const request = execute("opencode", ["run", "--format", "json", "--agent", "sift-worker", "--archived", "--title", "Sift " + label, "--session", session, "--model", model], { cwd: meta.cwd, maxBuffer: 8_000_000 });
      request.child.stdin?.on("error", () => request.child.kill()).end(input);
      const { stdout } = await request;
      const events = stdout.trim().split("\n").map(line => JSON.parse(line));
      assert(!events.some(e => e.type === "error"));
      return JSON.parse(events.filter(e => e.type === "text").at(-1).part.text);
    } finally { progress("agent_end"); }
  };
  const result = await dispatch(meta, context, diff, run, reports).catch(error => {
    if (Object.keys(reports).length) process.stdout.write(JSON.stringify(reports));
    throw error;
  });
  const markdown = renderMarkdown(result, meta);
  writeFileSync(out + ".findings", JSON.stringify(result, null, 2));
  writeFileSync(out + ".md", markdown);
}

if (import.meta.main) main(process.argv[2]).catch(() => { process.exitCode = 1; });
