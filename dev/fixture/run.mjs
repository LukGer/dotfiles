import { once } from "node:events";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { availableParallelism } from "node:os";
import { join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { Worker } from "node:worker_threads";

const { positionals, values } = parseArgs({
  allowPositionals: true,
  options: {
    audit: { type: "boolean" },
    ...Object.fromEntries(
      ["fixtures", "output", "only", "side", "port", "listener", "jobs"].map((key) => [
        key,
        { type: "string" },
      ]),
    ),
  },
});
const { fixtures, output, only, side = "after", port = "18755" } = values;
if (
  positionals.length !== 1 ||
  (!values.audit && (!fixtures || !output)) ||
  !["before", "after"].includes(side)
) {
  throw Error(
    "Run dev proof fixture PLAN --fixtures FILE --output NEW_DIRECTORY from the Vite app",
  );
}
const read = (file) => JSON.parse(readFileSync(file, "utf8"));
const plan = read(positionals[0]);
const base = fixtures ? read(fixtures) : {};
const sizes = { desktop: [1440, 900], mobile: [390, 844], ...plan.viewports };
const forSide = (v) =>
  v && typeof v === "object" && ("before" in v || "after" in v) ? v[side] : v;
const slug = (s) =>
  s
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
const dir = resolve(output ?? ".");
const jobs = [];
const shots = [];
const files = new Set();
const counts = {};
function prepare(shot) {
  const steps = [...(plan.onLoad ?? []), ...(forSide(shot.steps) ?? [])];
  const waitFor = forSide(shot.waitFor);
  for (const step of steps) {
    const keys = Object.keys(step);
    if (keys.length !== 1 || !["wait", "waitFor", "scrollTo", "click", "fill"].includes(keys[0]))
      throw Error("Unsupported step " + keys[0]);
  }
  if (!waitFor) throw Error("Missing waitFor");
  if (shot.fullPage && !shot.clip) throw Error("Full-page capture");
  const clip = forSide(shot.clip);
  for (const spec of [waitFor, clip, ...(clip?.also ?? []), ...steps.flatMap(Object.values)]) {
    const css = typeof spec === "string" ? spec : spec?.selector;
    if (css && /:(text|has-text|visible|nth-match)\b|>>/.test(css))
      throw Error("Playwright selector");
  }
  return {
    steps,
    waitFor,
    waitUntilGone:
      base.states?.[shot.screen + "/" + shot.state]?.waitUntilGone ?? base.waitUntilGone,
    clip,
    settleMs: shot.settleMs ?? plan.settleMs,
  };
}
for (const shot of plan.shots) {
  const { screen, state } = shot;
  const sides = shot.sides ?? (shot.kind === "state" ? ["after"] : ["before", "after"]);
  if (shot.verdict === "not-applicable" || !sides.includes(side)) continue;
  if (only && only !== screen && only !== screen + "/" + state) continue;
  let options, error;
  try {
    options = prepare(shot);
  } catch (e) {
    error = e.message;
  }
  const reason = error ?? "candidate";
  counts[reason] = (counts[reason] ?? 0) + 1;
  for (const viewport of shot.viewports ?? ["desktop"]) {
    const file = join(dir, "raw", [screen, state, viewport, side].map(slug).join("__") + ".png");
    if (!sizes[viewport]) throw Error("Unknown viewport " + viewport);
    if (files.has(file)) throw Error("Duplicate capture " + file);
    files.add(file);
    const entry = { screen, state, viewport, side, file, ok: false, error };
    const index = shots.push(entry) - 1;
    if (!error)
      jobs.push({
        index,
        entry,
        shot: {
          path: shot.path,
          stubs: [
            ...(base.screens?.[screen]?.stubs ?? []),
            ...(plan.stubs ?? []),
            ...(shot.stubs ?? []),
          ],
        },
        size: sizes[viewport].join("x"),
        options,
        scale: shot.scale ?? plan.scale ?? 2,
      });
  }
}
if (values.audit) {
  console.log(JSON.stringify(counts));
  process.exit(0);
}
if (!shots.length) throw Error("No matching shots");
const defaultJobs = values.listener
  ? Math.min(5, Math.ceil(availableParallelism() / 2), Math.max(1, Math.ceil(jobs.length / 5)))
  : 1;
const concurrency = Number(values.jobs ?? defaultJobs);
if (
  !Number.isInteger(concurrency) ||
  concurrency < 1 ||
  concurrency > 8 ||
  (!values.listener && concurrency > 1)
)
  throw Error("Use 1–8 jobs with a listener, or one with Vite");
if (!Number.isInteger(+port) || +port < 1 || +port + concurrency - 1 > 65535)
  throw Error("Invalid port range");
mkdirSync(dir);
mkdirSync(join(dir, "raw"));
base.stubs ??= [];
const start = performance.now();
const generated = new Date().toISOString();
const count = Math.min(concurrency, jobs.length);
for (const shot of shots) {
  if (shot.error) console.error(shot.screen, shot.state, shot.viewport, shot.error);
}
await Promise.all(
  Array.from({ length: count }, async (_, i) => {
    const worker = new Worker(new URL("./worker.mjs", import.meta.url), {
      workerData: {
        jobs: jobs.filter((_, index) => index % count === i),
        base,
        port: +port + i,
        dir,
        listener: values.listener,
      },
    });
    worker.on("message", ({ index, entry }) => {
      shots[index] = entry;
      console.log(
        entry.screen,
        entry.state,
        entry.viewport,
        entry.error ?? "ok",
        entry.ms + "ms",
        ...entry.misses,
      );
    });
    const [code] = await once(worker, "exit");
    if (code) throw Error("Fixture worker exited with code " + code);
  }),
);
const ms = Math.round(performance.now() - start);
writeFileSync(
  join(dir, "manifest.json"),
  JSON.stringify(
    { plan: resolve(positionals[0]), generated, engine: "webkit", workers: count, ms, shots },
    null,
    2,
  ),
);
const captured = shots.filter((s) => s.ok).length;
console.log(captured + "/" + shots.length + " captured in " + ms + "ms");
if (captured < shots.length) process.exitCode = 1;
