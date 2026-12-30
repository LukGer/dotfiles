import { mkdirSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join, resolve } from "node:path";

// Build TanStack Start's browser and fetch entries without packaging a deployable server.
const output = process.argv[2];
if (!output || process.argv.length !== 3) throw Error("dev proof fixture build NEW_DIRECTORY");
const dir = resolve(output);
const require = createRequire(resolve("package.json"));
const vite = require.resolve("vite");
const { createBuilder } = await import(vite);
const fromVite = createRequire(vite);
const sirv = fromVite.resolve("sirv");
const adapter = fromVite.resolve("@hono/node-server");
mkdirSync(dir);
const builder = await createBuilder({
  build: { minify: false, reportCompressedSize: false, sourcemap: false },
  environments: {
    client: { build: { outDir: join(dir, "client") } },
    ssr: { build: { outDir: join(dir, "server"), write: false } },
  },
  logLevel: "error",
});
const { client, ssr } = builder.environments;
if (!client || !ssr) throw Error("Expected Vite client and SSR environments");
await builder.build(client);
const result = await builder.build(ssr);
const entry = result.output.find((chunk) => chunk.isEntry);
if (!entry) throw Error("Missing server entry");
for (const part of result.output) {
  const name = join(dir, "server", part.fileName);
  mkdirSync(dirname(name), { recursive: true });
  writeFileSync(name, part.type === "asset" ? part.source : part.code);
}
const base = client.config.base.replace(/\/$/, "");
writeFileSync(join(dir, "package.json"), JSON.stringify({ type: "module", private: true }));
writeFileSync(
  join(dir, "listener.mjs"),
  `
import app from ${JSON.stringify("./server/" + entry.fileName)};
import sirv from ${JSON.stringify(sirv)};
import { getRequestListener } from ${JSON.stringify(adapter)};
const serve = sirv(${JSON.stringify(join(dir, "client"))},{maxAge:31536000,immutable:true});
const handle = getRequestListener(app.fetch);
const base = ${JSON.stringify(base)};
export function listener(req,res) {
  const path = req.url;
  if (!path.startsWith(base+"/")) return handle(req,res);
  req.url = path.slice(base.length);
  serve(req,res,()=>{req.url=path;return handle(req,res)});
}
`,
);
console.log(join(dir, "listener.mjs"));
