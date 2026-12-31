import { expandVariants } from "./samples.mjs";
import { imageName, sidesFor } from "./shots.mjs";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { availableParallelism } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { captureJobs } from "./worker.mjs";

export async function runFixture(args) {
  const { positionals, values } = parseArgs({
    args,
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
  const dir = resolve(output ?? ".");
  const jobs = [];
  const shots = [];
  const files = new Set();
  const counts = {};
  function prepare(shot) {
    const steps = [...(plan.onLoad ?? []), ...(forSide(shot.steps) ?? [])];
    const waitFor = forSide(shot.waitFor);
    const locators = [];
    for (const step of steps) {
      const keys = Object.keys(step);
      if (
        keys.length !== 1 ||
        ![
          "goto",
          "evaluate",
          "press",
          "wait",
          "waitFor",
          "scrollTo",
          "click",
          "clickIfVisible",
          "hover",
          "focus",
          "fill",
        ].includes(keys[0])
      )
        throw Error("Unsupported step " + keys[0]);
      if (keys[0] === "goto") {
        if (step.goto !== shot.path) throw Error("Only same-page reloads are supported");
      } else if (keys[0] === "evaluate") {
        if (typeof step.evaluate !== "string") throw Error("Expected JavaScript source");
      } else if (keys[0] === "press") {
        if (step.press !== "Enter") throw Error("Unsupported key " + step.press);
      } else if (keys[0] !== "wait") locators.push(step[keys[0]]);
    }
    if (!waitFor) throw Error("Missing waitFor");
    if (shot.fullPage && !shot.clip) throw Error("Full-page capture");
    const clip = forSide(shot.clip);
    for (const spec of [waitFor, clip, ...(clip?.also ?? []), ...locators]) {
      const filter = spec?.selector?.match(/^(.+):has-text\((['"])([^'"]+)\2\)$/);
      if (filter && !spec.text) {
        spec.selector = filter[1];
        spec.text = filter[3];
      }
      const css = typeof spec === "string" ? spec : spec?.selector;
      if (css && /:(text|has-text|visible|nth-match)\b|>>/.test(css))
        throw Error("Playwright selector");
    }
    return {
      steps,
      waitFor,
      rejectIfVisible: shot.rejectIfVisible ?? base.rejectIfVisible,
      waitUntilGone:
        shot.waitUntilGone ??
        base.states?.[shot.screen + "/" + shot.state]?.waitUntilGone ??
        base.waitUntilGone,
      clip,
      settleMs: shot.settleMs ?? plan.settleMs,
    };
  }
  for (const shot of expandVariants(plan.shots)) {
    const { screen, state } = shot;
    if (!sidesFor(shot).includes(side)) continue;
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
      const file = join(dir, "raw", imageName(screen, state, viewport, side));
      if (!sizes[viewport]) throw Error("Unknown viewport " + viewport);
      if (files.has(file)) throw Error("Duplicate capture " + file);
      files.add(file);
      const entry = { screen, state, viewport, side, file, ok: false, error };
      shots.push(entry);
      if (!error)
        jobs.push({
          entry,
          shot: {
            path: shot.path,
            scenarios: { ...base.scenarios, ...plan.scenarios, ...forSide(shot.scenarios) },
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
    return;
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
  if (count)
    await captureJobs(
      {
        jobs,
        base,
        prefix: plan.samplePrefix ?? base.samplePrefix,
        samples: { ...base.samples, ...plan.samples },
        port: +port,
        dir,
        count,
        listener: values.listener,
      },
      (entry) => {
        console.log(
          entry.screen,
          entry.state,
          entry.viewport,
          entry.error ?? "ok",
          entry.ms + "ms",
          ...entry.misses,
        );
      },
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
}

if (process.argv[1] === fileURLToPath(import.meta.url)) await runFixture(process.argv.slice(2));
