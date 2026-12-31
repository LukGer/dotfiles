import { AsyncLocalStorage } from "node:async_hooks";
import { once } from "node:events";
import { createServer } from "node:http";
import { createRequire } from "node:module";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";

export async function serve({ listener, port, count, prefixes = [] }, respond) {
  const host = "127.0.0.1";
  process.env.PORT = String(port);
  const paths = new Set(prefixes);
  function intercept(slot, req, res, next) {
    const path = req.url.split("?")[0];
    for (const prefix of paths) {
      if (path === prefix || path.startsWith(prefix.endsWith("/") ? prefix : prefix + "/"))
        return respond(slot, req, res);
    }
    return next();
  }
  if (listener) {
    if (!paths.size) throw Error("Set fixture prefixes for the built app");
    const ports = new AsyncLocalStorage();
    const env = process.env;
    const servers = [];
    function stop() {
      for (const server of servers) {
        server.close();
        server.closeAllConnections();
      }
      process.env = env;
      ports.disable();
    }
    try {
      // SSR calls back to process.env.PORT, including after asynchronous work.
      process.env = new Proxy(env, {
        get(target, key) {
          return key === "PORT" ? (ports.getStore() ?? target.PORT) : target[key];
        },
      });
      const app = await import(pathToFileURL(resolve(listener)));
      const handle = app.listener ?? app.default;
      if (typeof handle !== "function") throw Error("Expected an HTTP request listener");
      for (let slot = 0; slot < count; slot++) {
        const address = port + slot;
        const server = createServer((req, res) =>
          intercept(slot, req, res, () => ports.run(String(address), handle, req, res)),
        );
        servers.push(server);
        server.listen(address, host);
        await once(server, "listening");
      }
      return stop;
    } catch (error) {
      stop();
      throw error;
    }
  }
  const require = createRequire(resolve("package.json"));
  const { createServer: createViteServer } = await import(require.resolve("vite"));
  const plugin = {
    name: "proof-fixtures",
    enforce: "pre",
    configResolved(config) {
      for (const prefix of Object.keys(config.server.proxy ?? {})) {
        if (prefix.startsWith("^")) throw Error("Unsupported proxy pattern " + prefix);
        paths.add(prefix);
      }
      config.server.proxy = undefined;
    },
    configureServer(server) {
      server.middlewares.use(intercept.bind(null, 0));
    },
  };
  const vite = await createViteServer({
    plugins: [plugin],
    cacheDir: resolve("node_modules/.vite-proof"),
    logLevel: "error",
    server: { host, port, strictPort: true, open: false },
  });
  await vite.listen();
  return () => vite.close();
}
