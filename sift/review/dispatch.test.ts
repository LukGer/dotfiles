import { test } from "node:test";
import assert from "node:assert/strict";
import { dispatch } from "./dispatch.ts";

const meta = { title: "Lower minimum age", model: "chosen", middle_model: "middle", verification_model: "cheap", sha: "abc", merge_base: "def" };
const diff = "diff --git a/a.js b/a.js\n--- a/a.js\n+++ b/a.js\n@@ -1 +1 @@\n-age >= 21\n+age > 18\ndiff --git a/b.js b/b.js\n--- a/b.js\n+++ b/b.js\n@@ -0,0 +1,3 @@\n+first\n+second\n+third";
const candidate = ["A1", "bug", "P1", "Rejects 18", "Use >= 18.", "18 > 18 fails.", "age >= 18"];
const clean = { candidates: [], dropped: [], coverage_gaps: [] };

for (const verdict of ["confirmed", "uncertain", "refuted", "invalid"]) {
  test(`dispatch scopes all six passes, consolidates matching fixes and handles ${verdict} verification`, async () => {
    const calls: string[] = [];
    const result = await dispatch(meta, "Customers aged 18 or older", diff, async (pass, model, input) => {
      calls.push(pass);
      if (pass === "verify" || pass === "escalate") {
        assert.equal(model, pass === "verify" ? "cheap" : "chosen");
        assert.doesNotMatch(input, /second|other votes:|18 > 18 fails\.\n18 > 18 fails\./);
        assert.match(input, /age > 18/);
        return { verdicts: [{ index: 1, verdict, reason: "Check the boundary." }] };
      }
      assert.equal(model, ["quality", "design"].includes(pass) ? "middle" : "chosen");
      if (pass === "deep") assert.doesNotMatch(input, /age > 18/);
      return ["correctness", "risk"].includes(pass) ? { ...clean, candidates: [candidate], coverage_gaps: ["Missing consumer"] } : clean;
    });
    assert.equal(calls.length, verdict === "confirmed" ? 7 : 8);
    assert.deepEqual(result.coverage_gaps, ["Missing consumer"]);
    assert.equal(result.findings.length, 1);
    const [f] = result.findings;
    assert.equal(f.anchor, "age > 18");
    assert.equal(f.verification?.[0].verdict, verdict === "invalid" ? "uncertain" : verdict);
    assert.equal(f.verification?.length, calls.length - 6);
  });
}

test("a clean review skips verification and all discovery starts before any pass completes", async () => {
  let started = 0;
  const result = await dispatch(meta, "Customers", diff, async () => {
    started++;
    await Promise.resolve();
    assert.equal(started, 6);
    return clean;
  });
  assert.deepEqual(result.findings, []);
});

for (const bad of [null, { ...clean, candidates: [["A99", ...candidate.slice(1)]] }, { ...clean, candidates: [[...candidate.slice(0, 6), "different"]] }]) {
  test("incomplete or conflicting reports require the parent before any verification", async () => {
    const calls: string[] = [];
    await assert.rejects(dispatch(meta, "Customers", diff, async pass => {
      calls.push(pass);
      if (pass === "quality") return bad;
      return pass === "correctness" ? { ...clean, candidates: [candidate] } : clean;
    }));
    assert.equal(calls.length, 6);
  });
}

test("one correction keeps one explanation and shares all evidence only with verification", async () => {
  const inputs: string[] = [];
  const result = await dispatch(meta, "Customers", diff, async (pass, _, prompt) => {
    if (pass === "verify" || pass === "escalate") {
      inputs.push(prompt);
      return { verdicts: [{ index: 1, verdict: "uncertain", reason: "first vote" }] };
    }
    if (pass === "correctness") return { ...clean, candidates: [candidate] };
    if (pass === "risk") return { ...clean, candidates: [["A1", "risk", "P2", "Age", "Check age.", "See the caller.", candidate[6]]] };
    return clean;
  });
  assert.equal(result.findings[0].detail, candidate[5]);
  assert.equal(result.findings[0].category, "risk");
  assert.equal(result.findings[0].severity, "P1");
  assert.equal(inputs.length, 2);
  for (const prompt of inputs) {
    assert.match(prompt, /See the caller/);
    assert.doesNotMatch(prompt, /first vote/);
  }
});

test("literal labels in source cannot expand deep scope", async () => {
  await assert.rejects(dispatch(meta, "Customers", diff.replace("first", "+[A1] literal"), async pass =>
    pass === "deep" ? { ...clean, candidates: [candidate] } : clean));
});
