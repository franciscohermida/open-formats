// Fields: Blender's fields in the core. A field is a small
// expression over a geometry's attributes, its element numbers, its volumes and noise, written as data (plain JSON, so a
// graph saves it), and evaluated into a typed array of whatever domain the operator using it works on, when it runs.
// A field that must outlive one operator is stored as an anonymous attribute (`storeField` with `anonymous`), which
// travels like any other and is dropped by `dropAnonymous` once nothing downstream reads it.

import { DOMAINS, type Domain, Geometry, STANDARD, promote, volumeOf } from "./geometry.ts";
import { fbm3, noise3 } from "./noise.ts";
import { hash } from "./random.ts";

type Unary = "neg" | "abs" | "sqrt" | "floor" | "ceil" | "round" | "fract" | "sin" | "cos" | "exp" | "log" | "not" | "sign" | "length" | "normalize";
type Binary = "add" | "sub" | "mul" | "div" | "min" | "max" | "pow" | "mod" | "atan2" | "lt" | "le" | "gt" | "ge" | "eq" | "ne" | "and" | "or" | "dot" | "cross" | "distance";

/** A field: a constant, an attribute's name, or an expression node. */
export type Field =
  | number
  | readonly number[]
  | string
  | { op: "const"; value: number | readonly number[] }
  /** An attribute; on another domain than the one evaluated, promoted to it by the model's rules (numbers averaged; whole numbers, groups and strings the first's). */
  | { op: "attribute"; name: string; domain?: Domain }
  /** The element's number in the domain evaluated. */
  | { op: "index" }
  /** How many elements the domain has. */
  | { op: "count" }
  | { op: Unary; a: Field }
  | { op: Binary; a: Field; b: Field }
  | { op: "mix"; a: Field; b: Field; t: Field }
  | { op: "clamp"; a: Field; min?: Field; max?: Field }
  | { op: "smoothstep"; edge0: Field; edge1: Field; a: Field }
  | { op: "mapRange"; a: Field; from: [Field, Field]; to: [Field, Field]; clamp?: boolean }
  | { op: "select"; if: Field; then: Field; else: Field }
  | { op: "component"; a: Field; index: number }
  | { op: "vector"; x: Field; y: Field; z: Field }
  /** Seeded gradient noise at a point (default `position`), `octaves` fractal; about −1 to 1. */
  | { op: "noise"; at?: Field; scale?: number; seed?: number; octaves?: number }
  /** A repeatable random number per element (by `id` when it has one, else its number), from `min` to `max`. */
  | { op: "random"; seed?: number; min?: number; max?: number }
  /** A volume's value at a point (default `position`). */
  | { op: "volume"; name?: string; at?: Field };

/** A field's values over a domain: `size` numbers an element. */
export interface FieldValues {
  size: number;
  data: Float64Array;
}

const UNARY: Record<Unary, ((x: number) => number) | null> = {
  neg: (x) => -x,
  abs: Math.abs,
  sqrt: Math.sqrt,
  floor: Math.floor,
  ceil: Math.ceil,
  round: Math.round,
  fract: (x) => x - Math.floor(x),
  sin: Math.sin,
  cos: Math.cos,
  exp: Math.exp,
  log: Math.log,
  not: (x) => (x ? 0 : 1),
  sign: Math.sign,
  length: null,
  normalize: null,
};
const BINARY: Record<Binary, ((x: number, y: number) => number) | null> = {
  add: (x, y) => x + y,
  sub: (x, y) => x - y,
  mul: (x, y) => x * y,
  div: (x, y) => x / y,
  min: Math.min,
  max: Math.max,
  pow: Math.pow,
  mod: (x, y) => x - y * Math.floor(x / y),
  atan2: Math.atan2,
  lt: (x, y) => (x < y ? 1 : 0),
  le: (x, y) => (x <= y ? 1 : 0),
  gt: (x, y) => (x > y ? 1 : 0),
  ge: (x, y) => (x >= y ? 1 : 0),
  eq: (x, y) => (x === y ? 1 : 0),
  ne: (x, y) => (x !== y ? 1 : 0),
  and: (x, y) => (x && y ? 1 : 0),
  or: (x, y) => (x || y ? 1 : 0),
  dot: null,
  cross: null,
  distance: null,
};

/**
 * A field evaluated over every element of a domain. Values of different sizes combine as Blender's do: a single
 * number stands for every component; otherwise the sizes must match (`dot`, `length` and `distance` give one number,
 * `cross` and `vector` three).
 */
export function evaluateField(g: Geometry, domain: Domain, field: Field): FieldValues {
  const n = g.count(domain);
  const constant = (v: number | readonly number[]): FieldValues => {
    const vs = typeof v === "number" ? [v] : v;
    const data = new Float64Array(n * vs.length);
    for (let e = 0; e < n; e++) data.set(vs, e * vs.length);
    return { size: vs.length, data };
  };
  const ev = (f: Field): FieldValues => evaluateField(g, domain, f);
  const map = (a: FieldValues, size: number, fn: (e: number, out: Float64Array, o: number) => void): FieldValues => {
    const data = new Float64Array(n * size);
    for (let e = 0; e < n; e++) fn(e, data, e * size);
    void a;
    return { size, data };
  };
  /** Component c of element e, a single number standing for every component. */
  const at = (v: FieldValues, e: number, c: number) => v.data[e * v.size + (v.size === 1 ? 0 : c)]!;
  const sizeOf = (...vs: FieldValues[]) => {
    const sizes = new Set(vs.map((v) => v.size).filter((s) => s !== 1));
    if (sizes.size > 1) throw new Error(`field: values of sizes ${[...sizes].join(" and ")} combined`);
    return sizes.size ? [...sizes][0]! : 1;
  };
  if (typeof field === "number" || Array.isArray(field)) return constant(field as number | number[]);
  if (typeof field === "string") return ev({ op: "attribute", name: field });
  const f = field as Exclude<Field, number | readonly number[] | string>;
  switch (f.op) {
    case "const":
      return constant(f.value);
    case "attribute": {
      const from = f.domain ?? (g.get(domain, f.name) ? domain : (["point", "vertex", "primitive", "detail"] as const).find((d) => g.get(d, f.name)));
      if (!from || !g.get(from, f.name)) throw new Error(`field: no attribute "${f.name}"`);
      let a = g.get(from, f.name)!;
      if (a.strings) throw new Error(`field: "${f.name}" holds strings`);
      if (from !== domain) {
        const tmp = g.derive();
        // As `promote` does unasked: numbers averaged, integers and groups the first.
        a = promote(tmp, f.name, from, domain, { as: "__field" });
      }
      return { size: a.size, data: Float64Array.from(a.data) };
    }
    case "index":
      return map(constant(0), 1, (e, o, i) => void (o[i] = e));
    case "count":
      return constant(n);
    case "mix": {
      const a = ev(f.a), b = ev(f.b), t = ev(f.t);
      const s = sizeOf(a, b, t);
      return map(a, s, (e, o, i) => {
        for (let c = 0; c < s; c++) o[i + c] = at(a, e, c) + (at(b, e, c) - at(a, e, c)) * at(t, e, c);
      });
    }
    case "clamp": {
      const a = ev(f.a), lo = ev(f.min ?? -Infinity), hi = ev(f.max ?? Infinity);
      const s = sizeOf(a, lo, hi);
      return map(a, s, (e, o, i) => {
        for (let c = 0; c < s; c++) o[i + c] = Math.min(at(hi, e, c), Math.max(at(lo, e, c), at(a, e, c)));
      });
    }
    case "smoothstep": {
      const a = ev(f.a), e0 = ev(f.edge0), e1 = ev(f.edge1);
      const s = sizeOf(a, e0, e1);
      return map(a, s, (e, o, i) => {
        for (let c = 0; c < s; c++) {
          const t = Math.max(0, Math.min(1, (at(a, e, c) - at(e0, e, c)) / (at(e1, e, c) - at(e0, e, c))));
          o[i + c] = t * t * (3 - 2 * t);
        }
      });
    }
    case "mapRange": {
      const a = ev(f.a), f0 = ev(f.from[0]), f1 = ev(f.from[1]), t0 = ev(f.to[0]), t1 = ev(f.to[1]);
      const s = sizeOf(a, f0, f1, t0, t1);
      return map(a, s, (e, o, i) => {
        for (let c = 0; c < s; c++) {
          let t = (at(a, e, c) - at(f0, e, c)) / (at(f1, e, c) - at(f0, e, c));
          if (f.clamp) t = Math.max(0, Math.min(1, t));
          o[i + c] = at(t0, e, c) + (at(t1, e, c) - at(t0, e, c)) * t;
        }
      });
    }
    case "select": {
      const k = ev(f.if), a = ev(f.then), b = ev(f.else);
      const s = sizeOf(a, b);
      return map(a, s, (e, o, i) => {
        const pick = at(k, e, 0) ? a : b;
        for (let c = 0; c < s; c++) o[i + c] = at(pick, e, c);
      });
    }
    case "component": {
      const a = ev(f.a);
      if (f.index < 0 || f.index >= a.size) throw new Error(`field: no component ${f.index} in a value of ${a.size}`);
      return map(a, 1, (e, o, i) => void (o[i] = a.data[e * a.size + f.index]!));
    }
    case "vector": {
      const x = ev(f.x), y = ev(f.y), z = ev(f.z);
      if (x.size !== 1 || y.size !== 1 || z.size !== 1) throw new Error("field: a vector's parts are single numbers");
      return map(x, 3, (e, o, i) => {
        o[i] = x.data[e]!;
        o[i + 1] = y.data[e]!;
        o[i + 2] = z.data[e]!;
      });
    }
    case "noise": {
      const p = ev(f.at ?? "position");
      if (p.size !== 3) throw new Error("field: noise is read at a point (three numbers)");
      const nz = noise3(Math.round(f.seed ?? 1));
      const k = f.scale ?? 1, oct = f.octaves ?? 1;
      return map(p, 1, (e, o, i) => {
        const [x, y, z] = [p.data[e * 3]! * k, p.data[e * 3 + 1]! * k, p.data[e * 3 + 2]! * k];
        o[i] = oct > 1 ? fbm3(nz, x, y, z, oct) : nz(x, y, z);
      });
    }
    case "random": {
      const id = g.get(domain, "id");
      const seed = Math.round(f.seed ?? 1), lo = f.min ?? 0, hi = f.max ?? 1;
      return map(constant(0), 1, (e, o, i) => void (o[i] = lo + (hi - lo) * hash(id ? id.data[e]! : e, seed, 17)));
    }
    case "volume": {
      const name = f.name ?? "field";
      const field = volumeOf(g, name);
      if (!field) throw new Error(`field: no volume "${name}"`);
      const p = ev(f.at ?? "position");
      if (p.size !== 3) throw new Error("field: a volume is read at a point (three numbers)");
      return map(p, 1, (e, o, i) => void (o[i] = field!.sample(p.data[e * 3]!, p.data[e * 3 + 1]!, p.data[e * 3 + 2]!)));
    }
    case "length":
    case "normalize": {
      const a = ev(f.a);
      const s = f.op === "length" ? 1 : a.size;
      return map(a, s, (e, o, i) => {
        let l = 0;
        for (let c = 0; c < a.size; c++) l += a.data[e * a.size + c]! ** 2;
        l = Math.sqrt(l);
        if (f.op === "length") o[i] = l;
        else for (let c = 0; c < a.size; c++) o[i + c] = l ? a.data[e * a.size + c]! / l : 0;
      });
    }
    case "dot":
    case "distance":
    case "cross": {
      const a = ev(f.a), b = ev(f.b);
      const s = sizeOf(a, b);
      if (f.op === "cross" && s !== 3) throw new Error("field: cross takes three numbers");
      return map(a, f.op === "cross" ? 3 : 1, (e, o, i) => {
        if (f.op === "cross") {
          const [ax, ay, az] = [at(a, e, 0), at(a, e, 1), at(a, e, 2)], [bx, by, bz] = [at(b, e, 0), at(b, e, 1), at(b, e, 2)];
          o[i] = ay * bz - az * by;
          o[i + 1] = az * bx - ax * bz;
          o[i + 2] = ax * by - ay * bx;
          return;
        }
        let sum = 0;
        for (let c = 0; c < s; c++) sum += f.op === "dot" ? at(a, e, c) * at(b, e, c) : (at(a, e, c) - at(b, e, c)) ** 2;
        o[i] = f.op === "dot" ? sum : Math.sqrt(sum);
      });
    }
    default: {
      const op = (f as { op: string }).op;
      if (Object.hasOwn(UNARY, op)) {
        const fn = UNARY[op as Unary]!;
        const a = ev((f as { a: Field }).a);
        return map(a, a.size, (e, o, i) => {
          for (let c = 0; c < a.size; c++) o[i + c] = fn(a.data[e * a.size + c]!);
        });
      }
      if (Object.hasOwn(BINARY, op)) {
        const fn = BINARY[op as Binary]!;
        const a = ev((f as { a: Field }).a), b = ev((f as { b: Field }).b);
        const s = sizeOf(a, b);
        return map(a, s, (e, o, i) => {
          for (let c = 0; c < s; c++) o[i + c] = fn(at(a, e, c), at(b, e, c));
        });
      }
      throw new Error(`field: unknown op "${op}"`);
    }
  }
}

/**
 * A name for an anonymous attribute. With `key` (what it holds, such as a field's JSON and domain), one made from it:
 * the same field gets the same name in every branch and every cook, and two different fields never share one, so
 * `merge` joins a field with itself and nothing else. Without, the lowest `__<hint>N` that `g` doesn't hold (unique in
 * that geometry only).
 */
export function anonymousName(g: Geometry, hint = "field", key?: string): string {
  if (key !== undefined) {
    // Two 32-bit FNV-1a hashes, 64 bits in all.
    let h1 = 0x811c9dc5, h2 = 0x01000193 ^ key.length;
    for (let i = 0; i < key.length; i++) {
      const c = key.charCodeAt(i);
      h1 = Math.imul(h1 ^ c, 0x01000193);
      h2 = Math.imul(h2 ^ c, 0x5bd1e995);
    }
    return `__${hint}_${(h1 >>> 0).toString(16).padStart(8, "0")}${(h2 >>> 0).toString(16).padStart(8, "0")}`;
  }
  for (let k = 1; ; k++) {
    const name = `__${hint}${k}`;
    if (!DOMAINS.some((d) => g.get(d, name))) return name;
  }
}

export interface StoreFieldOptions {
  domain: Domain;
  /** The attribute's name. Default a fresh anonymous one (read it back from the result's `stored`). */
  name?: string;
  field: Field;
  /** Kept as `i32` (rounded) rather than `f32`; a standard whole-number name (`id`, `material`) is kept so anyway. */
  integer?: boolean;
  /** Stored as an anonymous attribute: hidden, and dropped by `dropAnonymous` once nothing reads it. */
  anonymous?: boolean;
  /** Its meaning, for a value of three numbers (a `vector`, a `normal`, a `color`). Default `value`, or by its name. */
  meaning?: "vector" | "normal" | "color" | "point" | "value";
}

/**
 * A field evaluated and stored as an attribute (Blender's Store Named Attribute, Houdini's Attribute Wrangle for one
 * expression). `stored` on the result says the name it went under.
 */
export function storeField(g: Geometry, options: StoreFieldOptions): Geometry & { stored: string } {
  let v = evaluateField(g, options.domain, options.field);
  const name = options.name ?? anonymousName(g, "field", `${options.domain}:${JSON.stringify(options.field)}`);
  // A standard name keeps its size: a single number fills every component (`position` from 3 is (3, 3, 3)); any other
  // size is refused rather than stored as a `position` of one number.
  const standard = STANDARD[name] ?? (/^uv([2-9]|[1-9]d)$/.test(name) ? STANDARD.uv : undefined);
  if (standard && v.size !== standard.size) {
    if (v.size !== 1) throw new Error(`storeField: "${name}" holds ${standard.size} numbers, the field gives ${v.size}`);
    const n = v.data.length;
    const wide = new Float64Array(n * standard.size);
    for (let e = 0; e < n; e++) wide.fill(v.data[e]!, e * standard.size, (e + 1) * standard.size);
    v = { size: standard.size, data: wide };
  }
  const out = g.derive() as Geometry & { stored: string };
  const a = out.add(options.domain, name, {
    // A standard name keeps its storage (an `id` or a `material` is a whole number, and blends as one).
    storage: options.integer || STANDARD[name]?.storage === "i32" ? "i32" : "f32",
    size: v.size,
    ...(options.meaning ? { meaning: options.meaning } : {}),
    ...(options.anonymous || !options.name ? { anonymous: true } : {}),
  });
  if (options.integer || STANDARD[name]?.storage === "i32") for (let i = 0; i < v.data.length; i++) a.data[i] = Math.round(v.data[i]!);
  else a.data.set(v.data);
  out.stored = name;
  return out;
}

/** The anonymous attributes no longer read (every one not in `keep`) dropped: the graph's end of a field's life. */
export function dropAnonymous(g: Geometry, keep: Iterable<string> = []): Geometry {
  const kept = new Set(keep);
  const out = g.derive();
  for (const d of ["point", "vertex", "primitive", "detail"] as const)
    for (const [name, a] of g.attributes[d]) if (a.anonymous && !kept.has(name)) out.remove(d, name);
  return out;
}
