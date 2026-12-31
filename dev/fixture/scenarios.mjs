import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { parseArgs } from "node:util";
import { screenShots } from "./plan.mjs";

function git(...args) {
  return execFileSync("git", args, { encoding: "utf8", maxBuffer: 32 * 1024 * 1024 }).trimEnd();
}

function graph(head) {
  const files = new Set(git("ls-tree", "-r", "--name-only", head, "--", "src").split("\n"));
  const imports = new Map();
  const consumers = new Map();
  let lines;
  try {
    lines = git(
      "grep",
      "-E",
      "(from |import\\()[\"'](~/|[.])",
      head,
      "--",
      "src/*.ts",
      "src/*.tsx",
    );
  } catch (error) {
    if (error.status !== 1) throw error;
    lines = "";
  }
  for (const line of lines.split("\n")) {
    const end = line.indexOf(":", head.length + 1);
    const file = line.slice(head.length + 1, end);
    if (
      !production(file) ||
      file.endsWith(".gen.ts") ||
      line.slice(end + 1).startsWith("import type ")
    )
      continue;
    for (const [, spec] of line
      .slice(end + 1)
      .matchAll(/(?:from |import\()["']([~.][^"']+)["']/g)) {
      const path = spec.startsWith("~/") ? "src/" + spec.slice(2) : join(dirname(file), spec);
      const dependency = [
        path,
        path + ".tsx",
        path + ".ts",
        path + "/index.tsx",
        path + "/index.ts",
      ].find((p) => files.has(p));
      if (!dependency) continue;
      if (!imports.has(file)) imports.set(file, []);
      imports.get(file).push(dependency);
      if (!consumers.has(dependency)) consumers.set(dependency, []);
      consumers.get(dependency).push(file);
    }
  }
  return { imports, consumers, files };
}

function production(file) {
  return /\.tsx?$/.test(file) && !/\.(test|spec|stories|fixtures)\./.test(file);
}

function reachable(start, edges, stop = () => false) {
  const seen = new Set(start);
  for (const file of seen) {
    if (stop(file)) continue;
    for (const next of edges.get(file) ?? []) seen.add(next);
  }
  return seen;
}

function routePath(code) {
  const route = code.match(/createFileRoute\(\s*['"]([^'"]+)/)?.[1];
  if (!route) return;
  return (
    "/" +
    route
      .split("/")
      .filter((s) => s && !s.startsWith("_") && !s.startsWith("("))
      .map((s) => s.replace(/_$/, ""))
      .join("/")
  );
}

function discover(base, head) {
  const prefix = git("rev-parse", "--show-prefix");
  const read = (file) => git("show", head + ":" + prefix + file);
  const changed = git("diff", "--relative", "--name-only", base, head, "--", "src")
    .split("\n")
    .filter(production);
  const diff = git("diff", "--relative", "-U0", base, head, "--", "src");
  const tests = [...diff.matchAll(/^\+\s*(?:it|test)\(\s*['"`](.+?)['"`],/gm)].map((m) => m[1]);
  const buttons = new Set(
    [
      ...diff.matchAll(
        /^\+\s*(?:await )?userEvent\.click\((?:await )?screen\.(?:get|find)ByRole\(["']button["'],\s*\{\s*name:\s*["']([^"']+)["']/gm,
      ),
    ].map((m) => m[1]),
  );
  const filters = [...diff.matchAll(/^\+.*?\b(\w+):\s*['"](\w+)['"]/gm)].map(
    ([, k, v]) => k + "=" + v,
  );
  const { imports, consumers, files } = graph(head);
  const affected = reachable(
    changed,
    consumers,
    (file) =>
      file.includes("/widgets/") || (file.startsWith("src/routes/") && !file.includes("/-")),
  );
  const routes = [];
  for (const file of affected) {
    if (!files.has(file) || !file.endsWith(".tsx")) continue;
    if (file.includes("/widgets/")) routes.push({ file });
    else if (file.startsWith("src/routes/")) {
      const path = routePath(read(file));
      if (path) routes.push({ file, path });
    }
  }
  const clients = new Set();
  for (const file of changed) {
    for (const dependency of imports.get(file) ?? []) {
      if (dependency.startsWith("src/gen/hooks/")) {
        for (const client of imports.get(dependency) ?? [])
          if (client.startsWith("src/gen/clients/")) clients.add(client);
      } else if (dependency.startsWith("src/gen/clients/")) clients.add(dependency);
    }
  }
  const requests = new Map();
  for (const client of clients) {
    const path = read(client).match(/method:\s*["']GET["'],\s*url:\s*`([^`]+)`/)?.[1];
    if (path) requests.set(client, path);
  }
  function endpoints(source) {
    const dependencies = reachable([source], imports);
    return [...requests].filter(([client]) => dependencies.has(client)).map(([, path]) => path);
  }
  for (const route of routes) route.requests = endpoints(route.file);
  return { affected, routes, tests, buttons, filters, endpoints };
}

function chooseRequest(pack, recipe, paths, filters) {
  const stubs = [...(pack.stubs ?? []), ...(recipe.stubs ?? []), ...(recipe.visit.stubs ?? [])];
  const matches = stubs.filter(
    (s) => (!s.method || s.method === "GET") && paths.some((path) => s.url.includes(path)),
  );
  if (recipe.probe) return matches.findLast((s) => s.url === recipe.probe);
  const specific = matches.filter((s) => filters.some((f) => s.url.includes(f)));
  const choices = specific.length ? specific : matches;
  if (choices.length === 1) return choices[0];
}

function plan(base, head, url, pack) {
  const { affected, routes, tests, buttons, filters, endpoints } = discover(base, head);
  const shots = [];
  const unresolved = new Set(routes.map((r) => r.file));
  const ambiguous = [];
  for (const [screen, recipe] of Object.entries(pack.screens ?? {})) {
    const { source, visit } = recipe;
    if (!affected.has(source) || !visit?.path || !visit.waitFor) continue;
    unresolved.delete(source);
    const paths = endpoints(source);
    const request = chooseRequest(pack, recipe, paths, filters);
    shots.push(...screenShots(screen, recipe, request, buttons));
    if (!request && (paths.length || recipe.probe)) ambiguous.push({ screen, paths });
  }
  return {
    meta: { mode: "reviewer", pr: { url, headSha: head }, mergeBase: base },
    discovery: { routes, tests, buttons: [...buttons], unresolved: [...unresolved], ambiguous },
    settleMs: "auto",
    shots,
  };
}

const { positionals, values } = parseArgs({
  allowPositionals: true,
  options: { pr: { type: "string" }, fixtures: { type: "string" } },
});
if (positionals.length !== 2 || !values.pr)
  throw Error("Run dev proof scenarios BASE HEAD --pr URL [--fixtures FILE] from the frontend");
const [base, head] = positionals.map((ref) =>
  git("rev-parse", "--verify", "--end-of-options", ref + "^{commit}"),
);
const pack = values.fixtures ? JSON.parse(readFileSync(values.fixtures, "utf8")) : {};
console.log(JSON.stringify(plan(base, head, values.pr, pack), null, 2));
