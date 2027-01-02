import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

export function proof(command, data) {
  const result = spawnSync(fileURLToPath(new URL("../../bin/dev", import.meta.url)), ["proof", command], {
    input: JSON.stringify(data),
    encoding: "utf8",
    maxBuffer: 16 * 1024 * 1024,
  });
  if (result.error) throw result.error;
  if (result.status !== 0) throw Error(result.stderr.trim() || "Failed proof " + command);
  return JSON.parse(result.stdout);
}
