import { test } from "node:test";
import assert from "node:assert/strict";
import { documentVerdict, jiraGap, numbered, reconcile, reviewRules } from "./paired.ts";

const source = "  return age > 18";
const fix = "  return age >= 18";
const diff = `diff --git a/a.ts b/a.ts
--- a/a.ts
+++ b/a.ts
@@ -6,2 +6,2 @@
 function eligible(age) {
-${fix}
+${source}
`;
const finding = ["A1", "bug", "P1", "Age limit", "Include 18-year-olds.", fix];
const proof = ["A1", fix, "18 > 18 is false."];
const { anchors, text } = numbered(diff);
const review = (claims: unknown, proofs: unknown) => reconcile(anchors, ["Summary", claims], proofs, "verifier");

test("independent passes agree on a correction at a changed head line", () => {
  const result = review([finding], [proof]);
  assert.ok(text.includes(`+[A1] ${source}`));
  assert.equal(result.findings[0].line, 7);
  assert.equal(result.findings[0].file, "a.ts");
  assert.equal(result.findings[0].anchor, source);
  assert.deepEqual(result.findings[0].verification, [{ model: "verifier", verdict: "confirmed", reason: proof[2] }]);
  assert.deepEqual(review([], []).findings, []);
});

for (const [why, claims, proofs] of [
  ["missing proof", [finding], []],
  ["additional issue", [], [proof]],
  ["different fix", [finding], [["A1", "return true", "Reason"]]],
  ["wrong line", [finding], [["A2", fix, "Reason"]]],
  ["duplicate", [finding, finding], [proof, proof]],
  ["malformed", [[]], [[]]],
  ["needs context", null, []],
  ["unknown ID", [["A2", ...finding.slice(1)]], [["A2", ...proof.slice(1)]]],
]) test(`defer to full review: ${why}`, () => assert.throws(() => review(claims, proofs)));

test("labels stay unique across hunks and files and resolve to the head", () => {
  const { anchors } = numbered(diff + `@@ -20 +21,2 @@
 existing
+more
diff --git a/new.ts b/new.ts
new file mode 100644
--- /dev/null
+++ b/new.ts
@@ -0,0 +1 @@
+new
`);
  assert.deepEqual([...anchors].map(([id, a]) => [id, a.file, a.line, a.anchor]), [
    ["A1", "a.ts", 7, source], ["A2", "a.ts", 22, "more"], ["A3", "new.ts", 1, "new"],
  ]);
});

test("Jira requirements stay with the full agent unless access is explicitly unavailable", () => {
  assert.equal(jiraGap("", ""), "");
  assert.match(jiraGap("ABC-1", "⚠ atlassian  needs authentication\n"), /ABC-1/);
  for (const servers of ["", "atlassian connected", "⚠ atlassian needs authentication\njira connected"]) {
    assert.throws(() => jiraGap("ABC-1", servers));
  }
});

test("documentation claims keep the verifier's verdict and escalate disputed blockers", () => {
  const claims = (severity: string) => ["Summary", [["A1", "quality", severity, "Missing exception", "Clarify the scope."]]];
  const verify = (severity: string, verdict: string) =>
    reconcile(anchors, claims(severity), [["A1", verdict, "Evidence"]], "verifier", true);
  for (const verdict of ["uncertain", "refuted"]) {
    assert.equal(verify("P2", verdict).findings[0].verification?.[0].verdict, verdict);
    assert.throws(() => verify("P1", verdict));
  }
  assert.throws(() => verify("P2", "unknown"));
  assert.equal(verify("P1", "confirmed").findings[0].verification?.[0].verdict, "confirmed");
  assert.deepEqual(reconcile(anchors, ["Clean", []], [], "verifier", true).findings, []);
});

test("document reviews keep exclusions and reporting rules from long local workflows", () => {
  const unrelated = "Run a specialist. ".repeat(500);
  const scope = "Exclude generated files.";
  const reporting = "Follow AGENTS.md for writing a finding.";
  assert.equal(reviewRules([unrelated, scope, reporting].join("\n\n")), [scope, reporting].join("\n\n"));
  assert.equal(reviewRules(unrelated), unrelated);
});

test("refuting a documentation claim requires a verbatim counterexample", () => {
  const passage = "The change requires a second click.";
  for (const [reason, expected] of [
    ["There is no such condition.", "uncertain"],
    ['It says "any repeated action".', "uncertain"],
    ['It explicitly "requires a second click".', "refuted"],
  ]) {
    assert.equal(documentVerdict("refuted", reason, passage), expected);
  }
  assert.equal(documentVerdict("confirmed", "Supported.", passage), "confirmed");
});
