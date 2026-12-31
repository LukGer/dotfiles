import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, relative, dirname, resolve } from "node:path";
import { compileSample } from "./samples.mjs";

function clients(root) {
  const dir = join(root, "src/gen/clients");
  if (!existsSync(dir)) return [];
  const entries = [];
  for (const file of readdirSync(dir, { recursive: true })) {
    if (!file.endsWith(".ts")) continue;
    const source = readFileSync(join(dir, file), "utf8");
    const routes = [...source.matchAll(/method:\s*['"](GET|POST)['"],\s*url:\s*`([^`]+)`/g)];
    if (routes.length !== 1) continue;
    const [, method, url] = routes[0];
    const name = source.match(/\brequest<([\w$]+Response)\s*,/)?.[1];
    if (!name) continue;
    const path = [
      ...source.matchAll(/import type\s*\{([^}]+)\}\s*from\s*["']([^"']+\.ts)["']/g),
    ].find(([, names]) => names.split(",").some((n) => n.trim() === name))?.[2];
    if (!path) continue;
    const template = url.replace(/\$\{(\w+)\}/g, ":$1");
    const parts = template.split("/");
    const spec = relative(root, resolve(dir, dirname(file), path)) + "#" + name;
    entries.push({
      method,
      template,
      parts,
      spec,
      params: parts.filter((p) => p.startsWith(":")).length,
    });
  }
  return entries.sort((a, b) => a.params - b.params);
}

export function synthetic(root, { prefix, samples = {} } = {}) {
  let index;
  const generators = new Map();
  const responses = new Map();
  return (method, path, scenarios = {}) => {
    let spec = method === "GET" && samples[path];
    let scenario = scenarios[method + " " + path];
    const params = {};
    if (!spec && prefix && path.startsWith(prefix + "/")) {
      index ??= clients(root);
      const parts = path.slice(prefix.length).split("/");
      const [match, next] = index.filter(
        (r) =>
          r.method === method &&
          parts.length === r.parts.length &&
          r.parts.every((part, i) => part === parts[i] || (part.startsWith(":") && parts[i])),
      );
      if (!match || match.params === next?.params) return;
      scenario ??= scenarios[method + " " + match.template];
      if (method !== "GET" && !scenario) return;
      match.parts.forEach((part, i) => {
        if (part.startsWith(":")) params[part.slice(1)] = parts[i];
      });
      spec = match.spec;
    }
    if (!spec) return;
    const key = JSON.stringify([spec, params, scenario]);
    if (!responses.has(key)) {
      const [file, name] = spec.split("#");
      if (!generators.has(spec)) generators.set(spec, compileSample(root, file, name));
      const generate = generators.get(spec);
      const mode = scenario?.mode;
      const rule =
        mode === "error" || mode === "forbidden"
          ? { status: mode === "error" ? 500 : 403, json: { message: "Request failed" } }
          : { json: generate(scenario, params), delayMs: mode === "loading" ? 20000 : 0 };
      responses.set(key, rule);
    }
    return responses.get(key);
  };
}
