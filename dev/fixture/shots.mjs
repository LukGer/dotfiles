export const slug = (value) =>
  value
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");

export function sidesFor(shot) {
  if (shot.verdict === "not-applicable") return [];
  return shot.sides ?? (shot.kind === "state" ? ["after"] : ["before", "after"]);
}

export function imageName(screen, state, viewport, side) {
  return [screen, state, viewport, side].map(slug).join("__") + ".png";
}
