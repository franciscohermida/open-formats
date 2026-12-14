// How every operator makes its output: `Rebuild` takes, for each new element, the input
// elements it comes from and their weights, and fills every attribute by the model's rules, so no operator writes its
// own and the rules hold for all of them. The interpolation contract holds each to it.

import { type Attribute, type Domain, Geometry, PRIMITIVE_KINDS, type PrimitiveKind, blend, blendSkin } from "./geometry.ts";

export const FILLED: readonly Domain[] = ["point", "vertex", "primitive"];

/** Where each element of one domain of the output comes from: its sources in the input and their weights. */
class Sources {
  start: number[] = [0];
  from: number[] = [];
  weight: number[] = [];
  get count() {
    return this.start.length - 1;
  }
  add(sources: ArrayLike<number>, weights?: ArrayLike<number>): number {
    for (let k = 0; k < sources.length; k++) {
      this.from.push(sources[k]!);
      this.weight.push(weights ? weights[k]! : 1);
    }
    this.start.push(this.from.length);
    return this.count - 1;
  }
}

/**
 * An operator's output under construction. Points first (`point`, `pointFrom`), then each primitive's vertices
 * (`vertex`, `vertexFrom`) closed by `primitive`; `finish` makes the geometry. An element with no sources is zero in
 * every attribute (the operator writes what it means afterwards).
 */
export class Rebuild {
  readonly input: Geometry;
  #points = new Sources();
  #vertices = new Sources();
  #prims = new Sources();
  #pointOf: number[] = [];
  #primStart: number[] = [0];
  #kind: number[] = [];
  #closed: number[] = [];
  #changed: boolean[] = [];

  constructor(input: Geometry) {
    this.input = input;
  }
  /** A copy of input point `from`; returns the new point's number. */
  point(from: number): number {
    return this.#points.add([from]);
  }
  /** A point blended from input points (no sources: a new point, zero everywhere). */
  pointFrom(sources: ArrayLike<number>, weights: ArrayLike<number>): number {
    return this.#points.add(sources, weights);
  }
  /** The next vertex of the primitive being made: on output point `point`, a copy of input vertex `from`. */
  vertex(point: number, from: number): void {
    this.#pointOf.push(point);
    this.#vertices.add([from]);
  }
  /** As `vertex`, its values blended from input vertices. */
  vertexFrom(point: number, sources: ArrayLike<number>, weights: ArrayLike<number>): void {
    this.#pointOf.push(point);
    this.#vertices.add(sources, weights);
  }
  /**
   * Closes the vertices added since the last primitive into a primitive taking input primitive `from`'s attributes
   * (`from` −1: none). `changed` marks one whose corners are not the input's, so its own triangulation is dropped.
   */
  primitive(from: number, options: { kind?: PrimitiveKind; closed?: boolean; changed?: boolean } = {}): number {
    const kind = options.kind ?? (from >= 0 ? this.input.kindOf(from) : "polygon");
    this.#kind.push(PRIMITIVE_KINDS.indexOf(kind));
    this.#closed.push((options.closed ?? (from >= 0 ? this.input.primClosed[from] === 1 : kind === "polygon")) ? 1 : 0);
    this.#changed.push(options.changed ?? false);
    this.#primStart.push(this.#pointOf.length);
    return this.#prims.add(from >= 0 ? [from] : []);
  }
  get pointCount() {
    return this.#points.count;
  }

  /**
   * The output. Detail attributes are shared with the input; `edgeNumbering` is dropped when the topology changed
   * (the default), as the model says it must be.
   */
  finish(options: { topologyChanged?: boolean } = {}): Geometry {
    const g = this.input;
    const out = new Geometry();
    out.pointCount = this.#points.count;
    out.pointOf = Int32Array.from(this.#pointOf);
    out.primStart = Int32Array.from(this.#primStart);
    out.primKind = Uint8Array.from(this.#kind);
    out.primClosed = Uint8Array.from(this.#closed);
    out.packed = g.packed;
    out.volumes = g.volumes;
    const plans: Record<string, Sources> = { point: this.#points, vertex: this.#vertices, primitive: this.#prims };
    for (const domain of FILLED) {
      const plan = plans[domain]!;
      const from = Int32Array.from(plan.from);
      const weight = Float32Array.from(plan.weight);
      const attrs = g.attributes[domain];
      const skin = attrs.get("skinIndex") && attrs.get("skinWeight") && attrs.get("skinIndex")!.size === attrs.get("skinWeight")!.size;
      const made: Record<string, Attribute> = {};
      for (const [name, a] of attrs) {
        made[name] = out.add(domain, name, { storage: a.storage, size: a.size, meaning: a.meaning, origin: a.origin, group: a.group, anonymous: a.anonymous });
        if (a.strings) made[name]!.strings = a.strings.slice();
        if (name === "triangulation") made[name]!.data.fill(-1);
      }
      for (let e = 0; e < plan.count; e++) {
        const s = plan.start[e]!;
        const n = plan.start[e + 1]! - s;
        if (n === 0) continue;
        const sources = from.subarray(s, s + n);
        const weights = weight.subarray(s, s + n);
        for (const [name, a] of attrs) {
          if (skin && (name === "skinIndex" || name === "skinWeight")) continue;
          const o = made[name]!;
          if (n === 1) for (let c = 0; c < a.size; c++) o.data[e * a.size + c] = a.data[sources[0]! * a.size + c]!;
          else blend(a, sources, weights, e, o);
        }
        if (skin) {
          const [i, w] = [attrs.get("skinIndex")!, attrs.get("skinWeight")!];
          if (n === 1) {
            for (let c = 0; c < i.size; c++) {
              made.skinIndex!.data[e * i.size + c] = i.data[sources[0]! * i.size + c]!;
              made.skinWeight!.data[e * w.size + c] = w.data[sources[0]! * w.size + c]!;
            }
          } else blendSkin(i, w, sources, weights, e, made.skinIndex, made.skinWeight);
        }
      }
    }
    // A primitive whose corners changed loses its own triangulation.
    const t = out.get("vertex", "triangulation");
    if (t) {
      this.#changed.forEach((changed, prim) => {
        if (changed) t.data.fill(-1, out.primStart[prim]! * 2, out.primStart[prim + 1]! * 2);
      });
    }
    for (const [name, a] of g.attributes.detail) {
      if (name === "edgeNumbering" && options.topologyChanged !== false) continue;
      out.attributes.detail.set(name, a);
    }
    return out;
  }
}

/** Each primitive's vertices as a list. */
export const verticesOf = (g: Geometry, prim: number) => {
  const out: number[] = [];
  for (let v = g.primStart[prim]!; v < g.primStart[prim + 1]!; v++) out.push(v);
  return out;
};
