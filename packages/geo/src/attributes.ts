// Attribute and group housekeeping: promote, rename, set a meaning, delete by pattern, group by pattern, range, comparison
// or field.

import { type Domain, Geometry, type Meaning, type Reduce, promote, select } from "./geometry.ts";
import { type Field, evaluateField } from "./fields.ts";

// --- Attribute and group housekeeping (Houdini's Attribute Promote, Rename, Delete, Group Create and Group by Range;
// Blender's Capture Attribute, Store and Remove Named Attribute, comparisons stored as a selection) --------------------

/** Names in a domain that a pattern of space-separated names with `*` wildcards picks (`^` before a name takes it away). */
function namesMatching(g: Geometry, domain: Domain, pattern: string): string[] {
  const names = [...g.attributes[domain].keys()];
  const picked = new Set<string>();
  for (const term of pattern.trim().split(/\s+/).filter(Boolean)) {
    const not = term.startsWith("^");
    const body = not ? term.slice(1) : term;
    const re = new RegExp(`^${body.replace(/[.+?^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*")}$`);
    for (const n of names) if (re.test(n)) not ? picked.delete(n) : picked.add(n);
  }
  return names.filter((n) => picked.has(n));
}

/**
 * Attribute `name` moved or copied to another domain by the model's promotion rules:
 * gathered onto points or primitives from what touches them, copied down to vertices, broadcast from the detail,
 * reduced to the detail; every gathering by `reduce` (`promote` says what each does unasked: numbers averaged,
 * integers the first, except to the detail). `keep` leaves the source where it was (default false, as Houdini's
 * Attribute Promote).
 */
export function promoteAttribute(
  g: Geometry,
  options: { name: string; from: Domain; to: Domain; reduce?: Reduce; as?: string; keep?: boolean },
): Geometry {
  const out = g.derive();
  promote(out, options.name, options.from, options.to, { reduce: options.reduce, as: options.as });
  if (!options.keep && !(options.from === options.to && (options.as ?? options.name) === options.name)) out.remove(options.from, options.name);
  return out;
}

/** An attribute renamed, its data shared. A name already taken is replaced. */
export function renameAttribute(g: Geometry, domain: Domain, from: string, to: string): Geometry {
  const a = g.get(domain, from);
  if (!a) throw new Error(`renameAttribute: no ${domain} attribute "${from}"`);
  if (from === to) return g;
  const out = g.derive();
  out.remove(domain, from);
  out.attributes[domain].set(to, a);
  return out;
}

/**
 * The attributes a pattern names (as `deleteAttributes` reads one) given a meaning: what a transform or a change of
 * axes does to them (`transform`: a `point` by the whole matrix, a `vector` by its 3×3 part, a `normal` by the inverse
 * transpose, a `quaternion` by its rotation, a `matrix` multiplied, a `value`, `color` or `texcoord` left alone).
 * Houdini's type info, as Attribute Cast and `setattribtypeinfo` set it.
 * An attribute made by an expression of three numbers is a `value` unless it says otherwise, so an offset or a
 * direction written that way needs this before anything moves it (or a transform leaves it in the old axes, and what it
 * offsets is pulled sideways). The data stays shared; a meaning that needs a size the
 * attribute hasn't got (a `point`, `vector` or `normal` of other than three numbers, a `quaternion` of other than
 * four, a `matrix` of other than nine or sixteen) is refused, as is a meaning other than `value` on what isn't
 * numbers, when the pattern names it outright; one a wildcard picks (`*`) is passed over instead, as groups and ids
 * are. `position` only ever means `point` (as anything else `transform` would leave the points where they were):
 * named outright it is refused, by a wildcard passed over.
 */
export function setMeaning(g: Geometry, pattern: string, meaning: Meaning, domain: Domain = "point"): Geometry {
  const sizes: Partial<Record<Meaning, readonly number[]>> = { point: [3], vector: [3], normal: [3], quaternion: [4], matrix: [9, 16] };
  const out = g.derive();
  // Names written out in the pattern, as opposed to picked by a wildcard.
  const named = new Set(pattern.trim().split(/\s+/).filter((t) => t && !t.startsWith("^") && !t.includes("*")));
  for (const name of namesMatching(g, domain, pattern)) {
    const a = g.get(domain, name)!;
    const allowed = sizes[meaning];
    const problem =
      domain === "point" && name === "position" && meaning !== "point"
        ? `"position" is always a point`
        : allowed && !allowed.includes(a.size)
          ? `"${name}" has ${a.size} numbers; a ${meaning} has ${allowed.join(" or ")}`
          : meaning !== "value" && a.storage !== "f32"
            ? `"${name}" isn't numbers (${a.storage}); only a value can be`
            : null;
    if (problem) {
      if (named.has(name)) throw new Error(`setMeaning: ${problem}`);
      continue;
    }
    out.attributes[domain].set(name, { ...a, meaning });
  }
  return out;
}

/**
 * The attributes a pattern names removed (space-separated names, `*` wildcards, `^name` to spare one): `"rest* ^restP"`.
 * `position` is never removed. With no domain, every domain but the topology's own.
 */
export function deleteAttributes(g: Geometry, pattern: string, domain?: Domain): Geometry {
  const out = g.derive();
  for (const d of domain ? [domain] : (["point", "vertex", "primitive", "detail"] as const))
    for (const name of namesMatching(g, d, pattern)) if (!(d === "point" && name === "position")) out.remove(d, name);
  return out;
}

export type Comparison = "<" | "<=" | "==" | "!=" | ">=" | ">";

export interface GroupOptions {
  /** The group's name. */
  name: string;
  domain: Domain;
  /** Elements by pattern (`select`'s: names, numbers, ranges with a step, `*`, `^` to take away). */
  pattern?: string;
  /** Elements whose attribute (its `component`th number, default 0) compares with `value`, as Blender's Compare node. */
  attribute?: string;
  component?: number;
  compare?: Comparison;
  value?: number;
  /** Elements where a field (fields.ts) is not zero, evaluated over the domain: a group by any expression. */
  field?: Field;
  /** How the picked elements join a group of that name already there. Default "replace". */
  combine?: "replace" | "union" | "intersect" | "subtract";
}

/**
 * A group (a `u8` attribute of 0 and 1) of the elements a pattern picks, whose attribute compares with a value, or
 * where a field is not zero; all that are given must hold. Houdini's Group Create and Group by Range; Blender's comparison stored as a named selection.
 */
export function groupBy(g: Geometry, options: GroupOptions): Geometry {
  const n = g.count(options.domain);
  const mask = options.pattern !== undefined ? select(g, options.domain, options.pattern) : new Uint8Array(n).fill(1);
  if (options.attribute !== undefined) {
    const a = g.get(options.domain, options.attribute);
    if (!a) throw new Error(`groupBy: no ${options.domain} attribute "${options.attribute}"`);
    const c = Math.min(a.size - 1, Math.max(0, options.component ?? 0));
    const v = options.value ?? 0;
    const test = { "<": (x: number) => x < v, "<=": (x: number) => x <= v, "==": (x: number) => x === v, "!=": (x: number) => x !== v, ">=": (x: number) => x >= v, ">": (x: number) => x > v }[options.compare ?? ">"];
    for (let e = 0; e < n; e++) if (!test(a.data[e * a.size + c]!)) mask[e] = 0;
  }
  if (options.field !== undefined) {
    const v = evaluateField(g, options.domain, options.field);
    for (let e = 0; e < n; e++) if (!v.data[e * v.size]) mask[e] = 0;
  }
  const out = g.derive();
  const had = g.get(options.domain, options.name);
  const combine = had?.group ? (options.combine ?? "replace") : "replace";
  const o = had?.group ? out.write(options.domain, options.name) : out.add(options.domain, options.name, { group: true });
  for (let e = 0; e < n; e++) {
    const was = o.data[e]!;
    o.data[e] = combine === "replace" ? mask[e]! : combine === "union" ? was | mask[e]! : combine === "intersect" ? was & mask[e]! : was & (1 - mask[e]!);
  }
  return out;
}

