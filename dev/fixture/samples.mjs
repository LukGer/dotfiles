import { proof } from "./blood.mjs";
import { createRequire } from "node:module";
import { resolve, sep } from "node:path";
import { sidesFor } from "./shots.mjs";

function change(value, path, mode) {
  const [key, ...rest] = path;
  const keys = key === "*" && Array.isArray(value) ? Object.keys(value) : [key];
  if (!keys.length) throw Error("No values for " + path.join("."));
  for (const k of keys) {
    if (!value || typeof value !== "object" || !Object.hasOwn(value, k))
      throw Error("Unknown sample field " + k);
    const field = value[k];
    if (rest.length) change(field, rest, mode);
    else if (mode === "long" && typeof field === "string" && field.trim())
      value[k] = Array(Math.ceil(80 / field.length) + 1)
        .fill(field)
        .join(" ");
    else if (mode === "unbroken" && typeof field === "string")
      value[k] = "NorthCampusInternationalVisitorCenter".repeat(3);
    else if (mode === "empty" && Array.isArray(field)) value[k] = [];
    else if (mode === "large" && typeof field === "number") value[k] = 1234567.89;
    else if (mode === "zero" && typeof field === "number") value[k] = 0;
    else throw Error("Invalid sample change " + mode + " for " + k);
  }
}

export function expandVariants(shots) {
  return shots.flatMap(({ variants = [], ...shot }) => [
    shot,
    ...variants.map(({ changes, state, stateTitle, waitFor, clip }) => {
      if (!state || !changes || !Object.keys(changes).length || !sidesFor(shot).length)
        throw Error("Expected a named variant with changes on a captured shot");
      const stubs = structuredClone(shot.stubs);
      for (const [path, mode] of Object.entries(changes)) {
        if (!/^\d+\.json\./.test(path)) throw Error("Expected a shot stub JSON path: " + path);
        change(stubs, path.split("."), mode);
      }
      const variant = {
        ...shot,
        stubs,
        state,
        stateTitle: stateTitle ?? state,
        kind: "state",
        sides: sidesFor(shot),
        waitFor: waitFor ?? shot.waitFor,
        clip: clip ?? shot.clip,
        capturedBy:
          "Synthetic variant of " + shot.state + " (" + Object.keys(changes).join(", ") + ")",
      };
      for (const key of ["verdict", "comment", "note", "reason", "rule"]) delete variant[key];
      return variant;
    }),
  ]);
}

export function sampleResponse(root, file, name, scenario) {
  return compileSample(root, file, name)(scenario);
}

export function compileSample(root, file, name) {
  const source = resolve(root, file);
  if (!source.startsWith(root + sep) || !source.endsWith(".ts"))
    throw Error("Expected a frontend TypeScript file");
  const ts = createRequire(resolve(root, "package.json"))("typescript");
  const program = ts.createProgram([source], {
    strict: true,
    noEmit: true,
    types: [],
    lib: ["lib.es5.d.ts"],
    allowImportingTsExtensions: true,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    module: ts.ModuleKind.ESNext,
  });
  const checker = program.getTypeChecker();
  const module = program.getSourceFile(source);
  const exports = module && checker.getSymbolAtLocation(module);
  const symbol = exports && checker.getExportsOfModule(exports).find((x) => x.name === name);
  if (!symbol) throw Error("Missing response type " + file + "#" + name);
  const F = ts.TypeFlags;
  const types = [];
  const refs = new Map();
  function ref(type) {
    if (refs.has(type)) return refs.get(type);
    if (types.length >= 2500) throw Error("Response too complex at " + name);
    const id = types.length;
    refs.set(type, id);
    types.push(null);
    types[id] = describe(type);
    return id;
  }
  function describe(type) {
    if (type.flags & F.Boolean) return { kind: "boolean" };
    if (type.isUnion()) {
      const choices = type.types.filter((t) => !(t.flags & (F.Null | F.Undefined)));
      const nullable = type.types.some((t) => t.flags & F.Null);
      if (choices.length === 1) return { ...describe(choices[0]), nullable };
      if (choices.length && choices.every((t) => t.isLiteral()))
        return { kind: "choice", choices: choices.map((t) => t.value), nullable };
      if (choices.length === 2 && choices.every((t) => t.flags & F.BooleanLiteral))
        return { kind: "boolean", nullable };
    }
    if (type.isLiteral()) return { kind: "choice", choices: [type.value] };
    if (type.flags & F.BooleanLiteral)
      return { kind: "choice", choices: [type.intrinsicName === "true"] };
    if (type.flags & F.Number) return { kind: "number" };
    if (type.flags & F.String) return { kind: "string" };
    if (checker.isArrayType(type))
      return { kind: "array", element: ref(checker.getTypeArguments(type)[0]) };
    if (type.flags & F.Object && !type.getCallSignatures().length) {
      const props = type.getProperties();
      if (props.length || type.getStringIndexType())
        return {
          kind: "object",
          fields: props.map((p) => ({
            name: p.name,
            optional: Boolean(p.flags & ts.SymbolFlags.Optional),
            ref: ref(checker.getTypeOfSymbolAtLocation(p, module)),
          })),
        };
    }
    return { kind: "unsupported" };
  }
  ref(checker.getDeclaredTypeOfSymbol(symbol));
  return (scenario = {}, params = {}) => proof("sample", { name, types, params, scenario });
}
