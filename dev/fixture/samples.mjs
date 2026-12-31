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

function sampleString(key, index, mode) {
  const first = ["Sam", "Jordan", "Alex", "Taylor", "Riley", "Jo"][index % 6];
  const last = ["Rivera", "Lee", "Patel", "Andersen", "Nguyen", "Ortiz", "Cohen", "Kim", "Singh"][
    index % 9
  ];
  const suffix = index ? String(index + 1) : "";
  if (/email/i.test(key)) return first.toLowerCase() + suffix + "@example.test";
  if (/name$|^title$/i.test(key)) {
    const given = mode === "long" ? first + " Alexandra Dominique" : first;
    const family = mode === "long" ? "Montgomery-Wellington de la Cruz " + last : last;
    return key === "firstName" ? given : key === "lastName" ? family : given + " " + family;
  }
  if (/^(id|_id)$|Id$/.test(key)) return "507f1f77bcf86cd7994390" + (17 + index).toString(16);
  if (key === "key") return "sample-" + (index + 1);
  if (key === "timezone") return "UTC";
  if (key === "rruleConfig") return "FREQ=MONTHLY";
  if (/At$|^(dtStart|start|end)$/.test(key))
    return /end|close/i.test(key) ? "2026-01-31T23:59:59Z" : "2026-01-01T00:00:00Z";
  return "Example " + key;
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
  return (
    {
      mode = "default",
      items,
      count = items?.length ?? (mode === "empty" ? 0 : mode === "dense" ? 12 : 1),
      fields = {},
    } = {},
    params = {},
  ) => {
    if (
      !Number.isInteger(count) ||
      count < 0 ||
      count > 50 ||
      (items && (!Array.isArray(items) || items.length !== count))
    )
      throw Error("Invalid sample count");
    if (!["default", "dense", "empty", "long", "loading"].includes(mode))
      throw Error("Unknown sample mode " + mode);
    let budget = 2500;
    function generate(type, key, depth, index = 0, override, collection = true) {
      if (depth > 12 || --budget < 0) throw Error("Response too complex at " + key);
      if (type.isUnion()) {
        const choices = type.types.filter((t) => !(t.flags & (F.Null | F.Undefined)));
        if (override === null && type.types.some((t) => t.flags & F.Null)) return null;
        if (choices.length === 1)
          return generate(choices[0], key, depth + 1, index, override, collection);
        if (choices.length && choices.every((t) => t.isLiteral())) {
          if (override !== undefined && !choices.some((t) => t.value === override))
            throw Error("Invalid choice for " + key);
          return override ?? choices[index % choices.length].value;
        }
      }
      if (override !== undefined && !(type.flags & F.Object)) {
        if (type.flags & F.BooleanLiteral && override === (type.intrinsicName === "true"))
          return override;
        if (
          type.isLiteral()
            ? override === type.value
            : (typeof override === "string" && type.flags & F.String) ||
              (typeof override === "number" && type.flags & F.Number) ||
              (typeof override === "boolean" && type.flags & F.Boolean)
        )
          return override;
        throw Error("Invalid sample value at " + key);
      }
      if (type.isLiteral()) return type.value;
      if (type.flags & F.Boolean) return true;
      if (type.flags & F.BooleanLiteral) return type.intrinsicName === "true";
      if (type.flags & F.Number) return /count$/i.test(key) && collection ? count : 1;
      if (type.flags & F.String)
        return (collection || !["id", "_id"].includes(key)) && Object.hasOwn(params, key)
          ? params[key]
          : sampleString(key, index, mode);
      if (checker.isArrayType(type)) {
        const rows = override === undefined ? (collection ? items : undefined) : override;
        if (rows !== undefined && (!Array.isArray(rows) || rows.length > 50))
          throw Error("Expected array at " + key);
        return Array.from({ length: rows?.length ?? (collection ? count : 1) }, (_, i) =>
          generate(
            checker.getTypeArguments(type)[0],
            key,
            depth + 1,
            collection ? i : index,
            rows?.[i],
            false,
          ),
        );
      }
      if (type.flags & F.Object) {
        const props = type.getProperties();
        if (
          override !== undefined &&
          (!override || typeof override !== "object" || Array.isArray(override))
        )
          throw Error("Expected object at " + key);
        if (!props.length && type.getStringIndexType() && !Object.keys(override ?? {}).length)
          return {};
        if (props.length && !type.getCallSignatures().length) {
          const values = override ?? {};
          for (const k of Object.keys(values))
            if (!props.some((p) => p.name === k)) throw Error("Unknown sample field " + k);
          return Object.fromEntries(
            props
              .filter(
                (p) =>
                  !(p.flags & ts.SymbolFlags.Optional) ||
                  Object.hasOwn(values, p.name) ||
                  /^(firstName|lastName|email|participantName|participantEmail)$/.test(p.name),
              )
              .map((p) => [
                p.name,
                generate(
                  checker.getTypeOfSymbolAtLocation(p, module),
                  p.name,
                  depth + 1,
                  index,
                  Object.hasOwn(values, p.name) ? values[p.name] : undefined,
                  collection,
                ),
              ]),
          );
        }
      }
      throw Error("Unsupported response type at " + key + " in " + name);
    }
    const type = checker.getDeclaredTypeOfSymbol(symbol);
    return generate(type, name, 0, 0, Object.keys(fields).length ? fields : undefined);
  };
}
