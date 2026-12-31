import { sidesFor, slug } from "./shots.mjs";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";
import { basename } from "node:path";

const order = [
  "not-handled",
  "needs-work",
  "changed",
  "new",
  "shown",
  "unchanged",
  "not-applicable",
];
export function states(plan, manifest, numberStates) {
  const screens = new Map();
  const matches = new Map();
  const unchanged = new Set();
  for (const shot of plan.shots) {
    if (!screens.has(shot.screen)) screens.set(shot.screen, []);
    const rows = screens.get(shot.screen);
    const kind = shot.kind ?? "main";
    for (const viewport of shot.verdict === "not-applicable"
      ? [null]
      : (shot.viewports ?? ["desktop"])) {
      const images = { before: null, after: null };
      const files = [];
      let widest = 0;
      for (const side of sidesFor(shot)) {
        const entry = manifest.shots.find(
          (e) =>
            e.screen === shot.screen &&
            e.state === shot.state &&
            e.viewport === viewport &&
            e.side === side,
        );
        if (!entry?.ok)
          throw Error("Missing " + side + " image for " + shot.screen + "/" + shot.state);
        const png = readFileSync(entry.file);
        widest = Math.max(
          widest,
          png.readUInt32BE(16) / (entry.scale ?? shot.scale ?? plan.scale ?? 2),
        );
        if (side === "after") {
          const hash = createHash("sha256").update(png).digest("hex");
          const key = JSON.stringify([shot.screen, viewport, hash]);
          if (!matches.has(key)) matches.set(key, []);
          matches.get(key).push("raw/" + basename(entry.file));
        }
        files.push(png);
        images[side] = { src: "raw/" + basename(entry.file) };
      }
      const identical = files.length === 2 && files[0].equals(files[1]);
      if (shot.expectChange && identical) unchanged.add(images.after.src);
      const verdict =
        shot.verdict ??
        (identical ? "unchanged" : kind === "state" ? "shown" : images.before ? "changed" : "new");
      rows.push({
        id: [shot.screen, shot.state, viewport ?? "none"].map(slug).join("--"),
        kind,
        screenId: shot.screen,
        screen: rows[0]?.screen ?? shot.screenTitle ?? shot.screen,
        state: shot.stateTitle ?? shot.state,
        viewport,
        verdict,
        label: verdict[0].toUpperCase() + verdict.slice(1).replaceAll("-", " "),
        note: shot.note ?? null,
        reason: shot.reason ?? null,
        rule: shot.rule ?? null,
        toSee: shot.toSee ?? null,
        capturedBy: shot.capturedBy ?? null,
        file: shot.file ?? null,
        line: shot.line ?? null,
        comment: shot.comment ?? (verdict === "not-handled" ? (shot.note ?? "") : ""),
        ...images,
        layout: widest > 640 ? "stack" : "side",
      });
    }
  }
  const groups = [...screens.values()];
  const rows = numberStates(
    groups.flatMap((group) =>
      group.sort((a, b) =>
        a.kind === b.kind
          ? order.indexOf(a.verdict) - order.indexOf(b.verdict)
          : a.kind === "main"
            ? -1
            : 1,
      ),
    ),
  );
  const byImage = new Map(rows.filter((r) => r.after).map((r) => [r.after.src, r]));
  const checks = [];
  function check(reason, images) {
    const { screenId, viewport } = byImage.get(images[0]);
    checks.push({
      reason,
      screen: screenId,
      viewport,
      states: images.map((src) => {
        const { num, state } = byImage.get(src);
        return { num, state, src };
      }),
    });
  }
  for (const images of matches.values()) if (images.length > 1) check("identical-states", images);
  for (const src of unchanged) check("expected-change", [src]);
  const changed = groups.filter((group) =>
    group.some((r) => r.kind === "main" && r.verdict !== "unchanged"),
  ).length;
  const summary = [changed + " screen" + (changed === 1 ? "" : "s") + " changed"];
  for (const verdict of ["not-handled", "needs-work"]) {
    const count = rows.filter((row) => row.verdict === verdict).length;
    if (count)
      summary.push(
        count +
          " " +
          (count === 1 ? "state" : "states") +
          " " +
          (verdict === "not-handled" ? "not handled" : count === 1 ? "needs work" : "need work"),
      );
  }
  summary.push("captured at " + manifest.commit.slice(0, 12));
  const headline = summary.join(", ");
  return {
    meta: { ...plan.meta, commit: manifest.commit, capturedAt: manifest.generated },
    headline,
    boards: [],
    checks,
    rows,
  };
}
