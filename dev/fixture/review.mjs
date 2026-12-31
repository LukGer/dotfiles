import { runFixture } from "./run.mjs";
import { expandPlan } from "./plan.mjs";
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

const [stage, started, ...args] = process.argv.slice(2);
const start = Number(started);
const stages = stage === "compose" ? JSON.parse(args.shift()) : [];
if (stage === "plan") console.log = console.error;
const send = (tasks) => process.stdout.write(JSON.stringify(tasks));
const env = { ...process.env };
const { positionals, values } = parseArgs({
  args,
  allowPositionals: true,
  options: {
    jobs: { type: "string" },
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
async function review() {
  if (values.prepare) {
    if (!positionals.length || positionals.length > 2)
      throw Error("Expected --prepare HEAD [MERGE_BASE]");
    positionals.forEach(checkCommit);
    if (stage === "plan") return send([...new Set(positionals)]);
    if (!positionals.includes(stage)) throw Error("Unexpected build target");
    await build(stage);
    return;
  }
  if (positionals.length !== 1 || !values.fixtures || !values.output)
    throw Error(
      "Run dev proof review PLAN --fixtures FILE --output NEW_DIRECTORY from the frontend",
    );
  const out = resolve(values.output);
  const snapshot = join(out, "plan.json");
  const browserPlan = values.documents ? join(out, "browser.json") : snapshot;
  const read = (file) => JSON.parse(readFileSync(file, "utf8"));
  const fixtures = resolve(values.fixtures);
  const plan = read(stage === "plan" ? positionals[0] : snapshot);
  const head = plan.meta?.pr?.headSha;
  const base = plan.meta?.mergeBase;
  const { documents } = values;
  if (stage === "plan") {
    plan.shots = expandPlan(plan, read(fixtures));
    delete plan.screens;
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
    mkdirSync(out, { mode: 0o700 });
    mkdirSync(join(out, "raw"));
    const saved = { ...plan, repo: root, out };
    writeFileSync(snapshot, JSON.stringify(saved));
    let pages = plan.shots;
    if (documents) {
      const adapter = await import(resolve(documents));
      pages = pages.filter((shot) => !adapter.screens.includes(shot.screen));
      writeFileSync(browserPlan, JSON.stringify({ ...saved, shots: pages }));
    }
    const tasks = [...new Set(pages.flatMap(sidesFor))];
    if (documents) tasks.push("documents");
    return send(tasks);
  }
  const dir = join(out, stage);
  if (stage === "documents") {
    const adapter = await import(resolve(documents));
    const shots = await captureDocuments(
      adapter,
      plan.shots.filter((shot) => adapter.screens.includes(shot.screen)),
      { root, head, base, out },
    );
    mkdirSync(dir);
    writeFileSync(join(dir, "manifest.json"), JSON.stringify({ shots }));
    writeFileSync(join(dir, "timings.json"), JSON.stringify(Date.now() - start));
    return;
  }
  if (stage === "before" || stage === "after") {
    const commit = stage === "before" ? base : head;
    const { listener, cached } = await build(commit);
    const ready = Date.now();
    await runFixture([
      browserPlan,
      "--fixtures",
      fixtures,
      "--output",
      dir,
      "--side",
      stage,
      ...(values.jobs === undefined ? [] : ["--jobs", values.jobs]),
      "--listener",
      listener,
      "--port",
      String(Number(values.port) + (stage === "before" ? 8 : 0)),
    ]);
    writeFileSync(
      join(dir, "timings.json"),
      JSON.stringify({ commit, cached, readyMs: ready - start, captureMs: Date.now() - ready }),
    );
    return;
  }
  if (stage !== "compose") throw Error("Unknown review stage");
  const captured = performance.now();
  const scripts = resolve(values.scripts ?? join(root, ".agents/skills/visual-review/scripts"));
  const { numberStates } = await import(join(scripts, "page-kit.mjs"));
  const times = {};
  const shots = stages.flatMap((side) => {
    const folder = join(out, side);
    times[side === "documents" ? "documentsMs" : side] = read(join(folder, "timings.json"));
    const entries = read(join(folder, "manifest.json")).shots;
    for (const shot of entries) {
      if (side === "documents") continue;
      const file = join(out, "raw", basename(shot.file));
      renameSync(shot.file, file);
      shot.file = file;
    }
    rmSync(folder, { recursive: true });
    return entries;
  });
  if (documents) rmSync(browserPlan);
  if (new Set(shots.map((s) => s.file)).size !== shots.length)
    throw Error("Duplicate capture filename");
  const manifest = { plan: snapshot, commit: head, generated: new Date().toISOString(), shots };
  writeFileSync(join(out, "manifest.json"), JSON.stringify(manifest, null, 2));

  const data = states(plan, manifest, numberStates);
  for (const check of data.checks) {
    console.log(
      "Inspect",
      check.screen,
      check.viewport,
      check.reason,
      check.states.map((s) => s.num + " " + s.state).join(", "),
    );
  }
  writeFileSync(join(out, "states.json"), JSON.stringify(data, null, 2));
  await run(process.execPath, [join(scripts, "visual-states.mjs"), out], root);
  times.composeMs = Math.round(performance.now() - captured);
  times.totalMs = Date.now() - start;
  writeFileSync(join(out, "timings.json"), JSON.stringify(times, null, 2));
  console.log(shots.length + " captures, " + data.rows.length + " rows in " + times.totalMs + "ms");
}
await review();
