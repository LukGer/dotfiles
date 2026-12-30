import { imageName, sidesFor } from "./shots.mjs";
import { execFile } from "node:child_process";
import { rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";

const dev = fileURLToPath(new URL("../dev", import.meta.url));

export async function captureDocuments(adapter, shots, { root, head, base, out }) {
  const pages = [];
  const entries = [];
  const files = new Set();
  for (const shot of shots) {
    const { screen, state } = shot;
    for (const side of sidesFor(shot)) {
      const commit = side === "before" ? base : head;
      const {
        html,
        pdf = false,
        widths,
        height = 900,
      } = await adapter.render({ root, commit, side, screen, state });
      for (const viewport of shot.viewports ?? ["desktop"]) {
        const name = imageName(screen, state, viewport, side);
        const file = join(out, "raw", name);
        if (files.has(file)) throw Error("Duplicate document " + name);
        files.add(file);
        const width = pdf ? 612 : widths?.[viewport];
        if (!width) throw Error("Missing document width for " + viewport);
        pages.push({ html, pdf, width, height: pdf ? 792 : height, file });
        entries.push({
          screen,
          state,
          viewport,
          side,
          file,
          scale: 2,
          ok: true,
          ...(pdf ? { pdf: file.replace(/\.png$/, ".pdf") } : {}),
        });
      }
    }
  }
  if (!pages.length) return [];
  const batch = join(out, "documents.json");
  try {
    writeFileSync(batch, JSON.stringify(pages), { mode: 0o600 });
    await promisify(execFile)(dev, ["proof", "documents", batch]);
    return entries;
  } finally {
    rmSync(batch, { force: true });
  }
}
