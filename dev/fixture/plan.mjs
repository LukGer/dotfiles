import { slug } from "./shots.mjs";
import { expandVariants } from "./samples.mjs";

function variants(main, recipe, stub) {
  const { url } = stub;
  const cases = {
    loading: { delayMs: 20000, json: null },
    "request-fails": { status: 400, json: { statusCode: 400, message: "Request failed" } },
  };
  if (Array.isArray(stub.json) && stub.json.length) cases.empty = { json: [] };
  return Object.entries(cases).map(([state, response]) => ({
    ...main,
    kind: "state",
    sides: ["after"],
    state,
    waitFor: recipe.targets?.[state] ?? main.waitFor,
    ...(state === "loading" ? { waitUntilGone: false, settleMs: 0 } : {}),
    stubs: [...(main.stubs ?? []), { method: "GET", url, required: true, ...response }],
  }));
}

export function screenShots(screen, recipe, request, buttons) {
  const { visit } = recipe;
  const shots = [];
  const main = { viewports: ["desktop", "mobile"], ...visit, screen, state: "default" };
  shots.push(main);
  let target = main;
  for (const [name, waitFor] of Object.entries(recipe.buttons ?? {})) {
    if (buttons && !buttons.has(name)) continue;
    const steps = Array.isArray(visit.steps) ? visit.steps : (visit.steps?.after ?? []);
    const selected = {
      ...main,
      state: "select-" + slug(name),
      kind: "state",
      sides: ["after"],
      steps: [...steps, { click: { role: "button", name, exact: true } }],
      waitFor,
    };
    shots.push(selected);
    if (request?.url.split(/[?&*]/).some((part) => part.endsWith("=" + name))) target = selected;
  }
  if (request) shots.push(...variants(target, recipe, request));
  return shots;
}

export function expandPlan(plan, pack) {
  const shots = [...(plan.shots ?? [])];
  for (const [screen, selection] of Object.entries(plan.screens ?? {})) {
    const spec = Array.isArray(selection) ? { states: selection } : selection;
    const recipe = { ...pack.screens?.[screen], ...spec };
    const { visit, states } = recipe;
    if (!visit?.path || !visit.waitFor) throw Error("Missing visit or waitFor for " + screen);
    if (!Array.isArray(states) || !states.length) throw Error("Choose states for " + screen);
    const probe = recipe.probe ?? plan.probe;
    const stubs = [
      ...(pack.stubs ?? []),
      ...(pack.screens?.[screen]?.stubs ?? []),
      ...(plan.stubs ?? []),
      ...(visit.stubs ?? []),
    ];
    const request =
      probe && stubs.findLast((s) => s.url === probe && (!s.method || s.method === "GET"));
    const buttons = new Set(
      Object.keys(recipe.buttons ?? {}).filter((name) => states.includes("select-" + slug(name))),
    );
    const choices = screenShots(screen, recipe, request, buttons);
    for (const state of states) {
      if (typeof state === "object" && state?.state) {
        shots.push({ ...choices[0], kind: "state", sides: ["after"], ...state, screen });
        continue;
      }
      const shot = choices.find((s) => s.state === state);
      if (!shot)
        throw Error(
          "Unknown state " + screen + "/" + state + ". Check the GET probe and button names.",
        );
      shots.push(shot);
    }
  }
  return expandVariants(shots);
}
