import { spawn } from "node:child_process";
import { renameSync, mkdirSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { once } from "node:events";
import { serve } from "./server.mjs";
import { installReadiness, prepare } from "./page.mjs";
import { sampleResponse } from "./samples.mjs";
import { routes } from "./routes.mjs";

export async function captureJobs({ jobs, base, listener, port, dir, count, samples }, report) {
  const root = listener ? dirname(dirname(resolve(listener))) : process.cwd();
  const generated = new Map();
  function sample(path) {
    const spec = samples?.[path];
    if (!spec) return;
    if (!generated.has(path)) {
      try {
        const [file, name] = spec.split("#");
        generated.set(path, JSON.stringify(sampleResponse(root, file, name)));
      } catch (error) {
        console.error("Could not generate", path, error.message);
        generated.set(path, undefined);
      }
    }
    return generated.get(path);
  }
  const slots = Array.from({ length: count }, (_, slot) => {
    const scratch = join(dir, "work-" + (port + slot));
    mkdirSync(scratch);
    return { scratch, origin: "http://127.0.0.1:" + (port + slot) };
  });
  const stop = await serve({ listener, port, count, prefixes: base.prefixes }, (slot, req, res) => {
    const active = slots[slot].active;
    if (!active) return res.writeHead(503).end();
    active.respond(req, res);
  });
  function request({ shot, size, options, scale }, { origin, scratch }) {
    const url = new URL(shot.path, origin);
    if (url.origin !== origin || !shot.path.startsWith("/")) throw Error("Expected local path");
    const script =
      "async () => (" +
      prepare.toString() +
      ")(" +
      JSON.stringify({ ...options, images: base.images }) +
      ", proofStep)";
    const auto = options.settleMs === "auto" || options.steps.some((step) => step.wait === "auto");
    const init = `
    ${auto ? "(" + installReadiness.toString() + ")();" : ""}
    if (location.origin === ${JSON.stringify(origin)} && !sessionStorage.getItem("__proofSeeded")) {
      sessionStorage.setItem("__proofSeeded", "1");
      for (const [key, value] of ${JSON.stringify(Object.entries(base.localStorage ?? {}))})
        localStorage.setItem(key, value);
    }`;
    const args = [
      url.href,
      "--viewport",
      size,
      "--output",
      scratch,
      "--scale",
      String(scale),
      "--fixture-init",
      init,
      "--fixture-script",
      script,
    ];
    const request = JSON.stringify(args);
    if (Buffer.byteLength(request) > 1048576) throw Error("Fixture script exceeds 1 MiB");
    return request;
  }
  function exchange(slot, index, result) {
    const job = jobs[index];
    const { entry, shot } = job;
    const lane = slots[slot];
    if (!result) lane.start = performance.now();
    const active = lane.active;
    if (
      result &&
      !listener &&
      index === 0 &&
      !lane.retried &&
      !active.misses.size &&
      result.error?.startsWith("Capture failed")
    ) {
      lane.retried = true;
      active.close();
      result = null;
    }
    try {
      if (!result) {
        lane.active = routes([...base.stubs, ...shot.stubs], sample);
        return request(job, lane);
      }
      if (active.misses.size) throw Error("Missing fixtures");
      if (result.error) throw Error(result.error);
      renameSync(result[0].file, entry.file);
      entry.ok = true;
    } catch (error) {
      entry.error = error.message;
    }
    entry.ms = Math.round(performance.now() - lane.start);
    entry.misses = [...lane.active.misses];
    if (lane.active.generated.size) entry.generated = [...lane.active.generated];
    entry.hits = [...lane.active.hits];
    lane.active.close();
    lane.active = undefined;
    report(entry);
    return "done";
  }
  try {
    const pool = spawn(
      fileURLToPath(new URL("../dev", import.meta.url)),
      ["proof", "pool", String(count), String(jobs.length)],
      { stdio: ["pipe", "pipe", "inherit"] },
    );
    const exited = once(pool, "close");
    try {
      for await (const line of createInterface({ input: pool.stdout })) {
        pool.stdin.write(exchange(...JSON.parse(line)) + "\n");
      }
    } finally {
      pool.stdin.end();
    }
    const [code] = await exited;
    if (code !== 0) throw Error("Renderer pool exited with code " + code);
  } finally {
    for (const lane of slots) {
      lane.active?.close();
      rmSync(lane.scratch, { recursive: true, force: true });
    }
    await stop();
  }
}
