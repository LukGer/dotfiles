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

export function sampleResponse(root, file, name) {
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
  let budget = 500;
  function generate(type, key, depth) {
    if (depth > 12 || --budget < 0) throw Error("Response too complex at " + key);
    if (type.isUnion()) {
      const choices = type.types.filter((t) => !(t.flags & (F.Null | F.Undefined)));
      if (choices.length === 1 || (choices.length && choices.every((t) => t.isLiteral())))
        return generate(choices[0], key, depth + 1);
    }
    if (type.isLiteral()) return type.value;
    if (type.flags & F.Boolean) return true;
    if (type.flags & F.BooleanLiteral) return type.intrinsicName === "true";
    if (type.flags & F.Number) return 1;
    if (type.flags & F.String) {
      if (/email/i.test(key)) return "sam@example.test";
      if (/name$/i.test(key)) return "Sam Rivera";
      if (/^(id|_id)$|Id$/.test(key)) return "507f1f77bcf86cd799439011";
      if (key === "timezone") return "UTC";
      if (key === "rruleConfig") return "FREQ=MONTHLY";
      if (/At$|^(dtStart|start|end)$/.test(key))
        return key === "end" ? "2026-01-31T23:59:59Z" : "2026-01-01T00:00:00Z";
      return "Example " + key;
    }
    if (checker.isArrayType(type))
      return [generate(checker.getTypeArguments(type)[0], key, depth + 1)];
    if (type.flags & F.Object) {
      const fields = type.getProperties();
      if (fields.length && !type.getCallSignatures().length)
        return Object.fromEntries(
          fields
            .filter((x) => !(x.flags & ts.SymbolFlags.Optional))
            .map((x) => [
              x.name,
              generate(checker.getTypeOfSymbolAtLocation(x, module), x.name, depth + 1),
            ]),
        );
    }
    throw Error("Unsupported response type at " + key + " in " + name);
  }
  return generate(checker.getDeclaredTypeOfSymbol(symbol), name, 0);
}
