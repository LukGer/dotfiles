import { spawn } from "node:child_process";
import { renameSync, mkdirSync, rmSync } from "node:fs";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath } from "node:url";
import { parentPort, workerData } from "node:worker_threads";
import { serve } from "./server.mjs";
import { prepare } from "./page.mjs";
import { routes } from "./routes.mjs";

const { jobs, base, listener, port, dir } = workerData;
const scratch = join(dir, "work-" + port);
mkdirSync(scratch);
const origin = "http://127.0.0.1:" + port;
let active;
const stop = await serve({ listener, port, prefixes: base.prefixes }, (req, res) => {
  if (!active) return res.writeHead(503).end();
  active.respond(req, res);
});
const worker = spawn(fileURLToPath(new URL("../dev", import.meta.url)), ["proof", "serve"], {
  stdio: ["pipe", "pipe", "inherit"],
});
const replies = createInterface({ input: worker.stdout })[Symbol.asyncIterator]();
async function capture({ shot, size, options, scale }, entry) {
  const url = new URL(shot.path, origin);
  if (url.origin !== origin || !shot.path.startsWith("/")) throw Error("Expected local path");
  const script =
    "async () => (" +
    prepare.toString() +
    ")(" +
    JSON.stringify({ ...options, images: base.images }) +
    ")";
  const init =
    "if(location.origin === " +
    JSON.stringify(origin) +
    ") for(const [k,v] of " +
    JSON.stringify(Object.entries(base.localStorage ?? {})) +
    ") localStorage.setItem(k,v)";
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
  worker.stdin.write(request + "\n");
  const reply = await replies.next();
  if (reply.done) throw Error("Worker stopped");
  const result = JSON.parse(reply.value);
  if (active.misses.size) throw Error("Missing fixtures");
  if (result.error) throw Error(result.error);
  renameSync(result[0].file, entry.file);
}
try {
  for (const [i, job] of jobs.entries()) {
    const start = performance.now();
    const { entry, shot } = job;
    const stubs = [...base.stubs, ...(shot.stubs ?? [])];
    active = routes(stubs);
    try {
      try {
        await capture(job, entry);
      } catch (error) {
        if (listener || i || active.misses.size || !error.message.startsWith("Capture failed"))
          throw error;
        active.close();
        active = routes(stubs);
        await capture(job, entry);
      }
      entry.ok = true;
    } catch (error) {
      entry.error = error.message;
    }
    entry.ms = Math.round(performance.now() - start);
    entry.misses = [...active.misses];
    entry.hits = [...active.hits];
    active.close();
    active = undefined;
    parentPort.postMessage({ index: job.index, entry });
  }
} finally {
  worker.stdin.end();
  await stop();
  rmSync(scratch, { recursive: true, force: true });
}
