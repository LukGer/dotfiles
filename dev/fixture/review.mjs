import { sidesFor } from "./shots.mjs";
import { execFileSync, spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import {
  existsSync,
  mkdirSync,
  readFileSync,
  renameSync,
  rmSync,
  statSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { homedir } from "node:os";
import { basename, join, relative, resolve } from "node:path";
import { parseArgs } from "node:util";
import { fileURLToPath } from "node:url";
import { captureDocuments } from "./documents.mjs";
import { states } from "./states.mjs";

const start = performance.now();
const env = { ...process.env };
const { positionals, values } = parseArgs({
  allowPositionals: true,
  options: {
    prepare: { type: "boolean" },
    documents: { type: "string" },
    fixtures: { type: "string" },
    output: { type: "string" },
    scripts: { type: "string" },
    cache: { type: "string" },
    port: { type: "string", default: "18755" },
  },
});
const git = (...args) => execFileSync("git", args, { encoding: "utf8" }).trim();
const root = git("rev-parse", "--show-toplevel");
const app = relative(root, process.cwd());
const cache = resolve(values.cache ?? join(homedir(), ".cache/sift/proof-builds"));
if (!app) throw Error("Run from the frontend package directory");
function checkCommit(sha) {
  if (!/^[a-f0-9]{40}$/.test(sha) || git("rev-parse", "--verify", sha + "^{commit}") !== sha)
    throw Error("Expected a locally available full commit SHA");
}
const tool = (name) => fileURLToPath(new URL(name + ".mjs", import.meta.url));
async function run(command, args, cwd) {
  const child = spawn(command, args, { cwd, env, stdio: "inherit" });
  const [code] = await once(child, "exit");
  if (code !== 0) throw Error(basename(args[0]) + " failed in " + cwd);
}
const dependencies = [root, process.cwd()].map((d) => join(d, "node_modules"));
async function build(commit) {
  const key = createHash("sha256")
    .update(readFileSync(tool("build")))
    .update(
      JSON.stringify([
        root,
        app,
        commit,
        process.version,
        env.NODE_ENV,
        ...dependencies.map((path) => statSync(path).mtimeMs),
      ]),
    )
    .digest("hex");
  const source = join(cache, key);
  const pkg = join(source, app);
  const listener = join(pkg, ".proof/listener.mjs");
  if (existsSync(listener)) return { listener, cached: true };
  mkdirSync(cache, { recursive: true });
  mkdirSync(source, { mode: 0o700 });
  try {
    const configs = git("-C", root, "ls-tree", "--name-only", commit)
      .split("\n")
      .filter((f) => /^tsconfig.*\.json$/.test(f));
    const archive = spawn("git", ["archive", commit, "--", app, ...configs], {
      cwd: root,
      stdio: ["ignore", "pipe", "inherit"],
    });
    const extract = spawn("tar", ["-xf", "-", "-C", source], {
      stdio: ["pipe", "inherit", "inherit"],
    });
    archive.stdout.pipe(extract.stdin);
    const results = await Promise.all([once(archive, "close"), once(extract, "close")]);
    if (results.some(([code]) => code !== 0)) throw Error("Could not export " + commit);
    symlinkSync(dependencies[0], join(source, "node_modules"));
    symlinkSync(dependencies[1], join(pkg, "node_modules"));
    await run(process.execPath, [tool("build"), ".proof"], pkg);
    return { listener, cached: false };
  } catch (error) {
    rmSync(source, { recursive: true, force: true });
    throw error;
  }
}
if (values.prepare) {
  if (!positionals.length || positionals.length > 2)
    throw Error("Expected --prepare HEAD [MERGE_BASE]");
  positionals.forEach(checkCommit);
  await Promise.all([...new Set(positionals)].map(build));
  console.log("Prepared in " + Math.round(performance.now() - start) + "ms");
  process.exit(0);
}
if (positionals.length !== 1 || !values.fixtures || !values.output)
  throw Error("Run dev proof review PLAN --fixtures FILE --output NEW_DIRECTORY from the frontend");
const scripts = resolve(values.scripts ?? join(root, ".agents/skills/visual-review/scripts"));
const out = resolve(values.output);
const read = (file) => JSON.parse(readFileSync(file, "utf8"));
const plan = read(positionals[0]);
const fixtures = resolve(values.fixtures);
read(fixtures);
const head = plan.meta?.pr?.headSha;
const base = plan.meta?.mergeBase;
const sides = [...new Set(plan.shots.flatMap(sidesFor))];
if (
  plan.meta?.mode !== "reviewer" ||
  !plan.meta.pr?.url ||
  !sides.includes("after") ||
  sides.some((s) => !["before", "after"].includes(s))
)
  throw Error("Expected a reviewer plan for a frontend package");
checkCommit(head);
checkCommit(base);
const { numberStates } = await import(join(scripts, "page-kit.mjs"));
const port = Number(values.port);
mkdirSync(out, { mode: 0o700 });
mkdirSync(join(out, "raw"));
const snapshot = join(out, "plan.json");
writeFileSync(snapshot, JSON.stringify({ ...plan, repo: root, out }));
const times = {};
const adapter = values.documents ? await import(resolve(values.documents)) : null;
const isDocument = (shot) => adapter?.screens.includes(shot.screen);
const pages = plan.shots.filter((shot) => !isDocument(shot));
const browserPlan = adapter ? join(out, "browser.json") : snapshot;
if (adapter) writeFileSync(browserPlan, JSON.stringify({ ...plan, shots: pages, repo: root, out }));
async function capture(side) {
  const commit = side === "before" ? base : head;
  const { listener, cached } = await build(commit);
  const ready = performance.now();
  const dir = join(out, side);
  await run(
    process.execPath,
    [
      tool("run"),
      browserPlan,
      "--fixtures",
      fixtures,
      "--output",
      dir,
      "--side",
      side,
      "--listener",
      listener,
      "--port",
      String(port + (side === "before" ? 8 : 0)),
    ],
    process.cwd(),
  );
  const manifest = read(join(dir, "manifest.json"));
  times[side] = {
    commit,
    cached,
    readyMs: Math.round(ready - start),
    captureMs: Math.round(performance.now() - ready),
  };
  const entries = manifest.shots.map((shot) => {
    const file = join(out, "raw", basename(shot.file));
    renameSync(shot.file, file);
    return { ...shot, file };
  });
  rmSync(dir, { recursive: true });
  return entries;
}
const tasks = [...new Set(pages.flatMap(sidesFor))].map(capture);
if (adapter) {
  tasks.push(
    captureDocuments(adapter, plan.shots.filter(isDocument), { root, head, base, out }).then(
      (entries) => {
        times.documentsMs = Math.round(performance.now() - start);
        return entries;
      },
    ),
  );
}
const results = await Promise.allSettled(tasks);
if (adapter) rmSync(browserPlan);
for (const result of results) if (result.status === "rejected") throw result.reason;
const shots = results.flatMap((r) => r.value);
if (new Set(shots.map((s) => s.file)).size !== shots.length)
  throw Error("Duplicate capture filename");
const manifest = { plan: snapshot, commit: head, generated: new Date().toISOString(), shots };
writeFileSync(join(out, "manifest.json"), JSON.stringify(manifest, null, 2));
const captured = performance.now();
const data = states(plan, manifest, numberStates);
writeFileSync(join(out, "states.json"), JSON.stringify(data, null, 2));
await run(process.execPath, [join(scripts, "visual-states.mjs"), out], root);
times.composeMs = Math.round(performance.now() - captured);
times.totalMs = Math.round(performance.now() - start);
writeFileSync(join(out, "timings.json"), JSON.stringify(times, null, 2));
console.log(shots.length + " captures, " + data.rows.length + " rows in " + times.totalMs + "ms");
