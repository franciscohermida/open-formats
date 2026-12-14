// Sparse voxel fields: this package's VDB. A field holds a value at the points of a grid of a given voxel size,
// stored only in 8 × 8 × 8 blocks something was written into; everything else reads as the background. It holds
// distances, mostly: unsigned distance to triangles (a surface to grow on, remeshed even), or signed distance to
// shapes (spheres, tapered capsules) unioned hard or smoothly (gel, goo, wax, roots). `surface.ts` turns one back
// into a mesh.
//
// Narrow band: a distance is only exact within `band` voxels of its surface and clamped there, which is all a
// surface extraction or a "how near is the wall" question needs, and what keeps a field small. The grid is aligned to
// the world's origin, so two fields of one voxel size line up cell for cell.

import { type FieldKernels, type KernelField, kernels } from "./kernels.ts";
import type { Box3, V3 } from "./vec.ts";

/** Cells along a block's side. */
export const BLOCK = 8;
const OFF = 1 << 15;
const S = 1 << 16;
const blockKey = (bi: number, bj: number, bk: number) => ((bi + OFF) * S + (bj + OFF)) * S + (bk + OFF);
const local = (lx: number, ly: number, lz: number) => lx + BLOCK * (ly + BLOCK * lz);

export class SparseField {
  /** The blocks, once in JavaScript; null while the field lives only in a kernel (`resident`). */
  #blocks: Map<number, Float32Array> | null = new Map();
  /**
   * The kernel's field it lives in, when a kernel made it and nothing in JavaScript has read it yet: kernels then take
   * it as it is, with no copy (three copies of each field ran a room-sized growth out of memory). The first read or
   * write from JavaScript copies the blocks out once and frees the kernel's.
   */
  #resident: KernelField | null = null;
  #freed = false;
  private lastKey = -1;
  private lastBlock: Float32Array | undefined;

  /** The grid's spacing, in metres. */
  readonly voxel: number;
  /** What a point never written reads as. */
  readonly background: number;

  constructor(voxel: number, background: number) {
    this.voxel = voxel;
    this.background = background;
  }

  static key = blockKey;

  /** A field that lives in a kernel until JavaScript reads it (the kernel bridge's; it owns `field` from here on). */
  static fromKernel(field: KernelField): SparseField {
    const f = new SparseField(field.voxel, field.background);
    f.#blocks = null;
    f.#resident = field;
    return f;
  }

  /** The kernel's field it lives in, or null once its blocks are in JavaScript. */
  get resident(): KernelField | null {
    return this.#resident;
  }

  /** Its blocks by key, copied out of the kernel the first time they are asked for. */
  get blocks(): Map<number, Float32Array> {
    if (this.#freed) throw new Error("this field was freed (SparseField.free) and can't be read");
    return this.#blocks ?? this.#materialise();
  }

  /** How many blocks it holds, wherever they are, with nothing copied out of a kernel. */
  get blockCount(): number {
    if (this.#freed) return 0;
    if (this.#blocks) return this.#blocks.size;
    const k = this.#resident!;
    return typeof k.blockCount === "number" ? k.blockCount : k.keys().length / 3;
  }

  /**
   * About how much memory it holds, in bytes, wherever it is (JavaScript's heap, or a kernel's WebAssembly memory):
   * `8³` values of four bytes a block. For a cache's budget; nothing is copied out of a kernel to count it. It is 0
   * once the field is freed, so a cache takes off what it added when it began holding the field, not what this says
   * when it lets go (someone else may have freed it in between).
   */
  get byteLength(): number {
    return this.blockCount * BLOCK ** 3 * 4;
  }

  /**
   * Lets its memory go now: a field kept in a kernel is freed there, blocks in JavaScript are dropped. A kernel's field
   * is also freed when JavaScript collects it (wasm-bindgen registers one), but collection follows JavaScript's own
   * heap, not WebAssembly's, so a tab that cooks again and again can fill WebAssembly's memory first (an editor,
   * 2026-11-16: "Array buffer allocation failed" after a dozen rebuilds). A cache that drops a geometry calls this on its
   * `volumes` when nothing else holds them: geometries derived from one share its fields, so free only what no
   * geometry still in use holds. Reading it afterwards throws; freeing twice does nothing.
   */
  free(): void {
    if (this.#freed) return;
    this.#freed = true;
    this.#resident?.free();
    this.#resident = null;
    this.#blocks = new Map();
    this.forget();
  }

  /** Whether `free` was called. */
  get freed(): boolean {
    return this.#freed;
  }

  /** Puts `field` in place of what it holds (the kernel bridge's, after a kernel changed a copy of it). */
  replaceWithKernel(field: KernelField): void {
    if (this.#freed) throw new Error("this field was freed (SparseField.free) and can't be written");
    if (this.#resident && this.#resident !== field) this.#resident.free();
    this.#resident = field;
    this.#blocks = null;
    this.forget();
  }

  #materialise(): Map<number, Float32Array> {
    const k = this.#resident!;
    const n = BLOCK ** 3;
    // The keys are small (three numbers a block); the values are what may not fit.
    const keys = k.keys();
    let values: Float32Array;
    try {
      values = k.values();
    } catch (error) {
      if (error instanceof RangeError) {
        const mb = Math.round(((keys.length / 3) * n * 4) / 1e6);
        throw new Error(`a field of ${keys.length / 3} blocks (about ${mb} MB) could not be copied out of WebAssembly (${error.message}): read it in a kernel, or make it coarser`);
      }
      throw error;
    }
    // One buffer, each block a view into it: not a copy a block.
    const map = new Map<number, Float32Array>();
    for (let b = 0; b * 3 < keys.length; b++) map.set(blockKey(keys[b * 3]!, keys[b * 3 + 1]!, keys[b * 3 + 2]!), values.subarray(b * n, (b + 1) * n));
    this.#blocks = map;
    this.#resident = null;
    k.free();
    return map;
  }

  /** The block at block coordinates, made (filled with the background) when asked to. */
  block(bi: number, bj: number, bk: number, create = false): Float32Array | undefined {
    const key = blockKey(bi, bj, bk);
    if (key === this.lastKey) return this.lastBlock;
    let b = this.blocks.get(key);
    if (!b && create) {
      b = new Float32Array(BLOCK ** 3).fill(this.background);
      this.blocks.set(key, b);
    }
    if (b) {
      this.lastKey = key;
      this.lastBlock = b;
    }
    return b;
  }

  get(i: number, j: number, k: number): number {
    const b = this.block(i >> 3, j >> 3, k >> 3);
    return b ? b[local(i & 7, j & 7, k & 7)]! : this.background;
  }

  set(i: number, j: number, k: number, v: number) {
    this.block(i >> 3, j >> 3, k >> 3, true)![local(i & 7, j & 7, k & 7)] = v;
  }

  /** Keep the smaller of what is there and `v` (a hard union of distances). */
  min(i: number, j: number, k: number, v: number) {
    const b = this.block(i >> 3, j >> 3, k >> 3, true)!;
    const l = local(i & 7, j & 7, k & 7);
    if (v < b[l]!) b[l] = v;
  }

  /** Add `v` to what is there. */
  add(i: number, j: number, k: number, v: number) {
    this.block(i >> 3, j >> 3, k >> 3, true)![local(i & 7, j & 7, k & 7)]! += v;
  }

  /** The value at a point in space, interpolated between the grid's points. */
  sample(x: number, y: number, z: number): number {
    const fx = x / this.voxel, fy = y / this.voxel, fz = z / this.voxel;
    const i = Math.floor(fx), j = Math.floor(fy), k = Math.floor(fz);
    const tx = fx - i, ty = fy - j, tz = fz - k;
    const c = (a: number, b: number, t: number) => a + (b - a) * t;
    return c(
      c(c(this.get(i, j, k), this.get(i + 1, j, k), tx), c(this.get(i, j + 1, k), this.get(i + 1, j + 1, k), tx), ty),
      c(c(this.get(i, j, k + 1), this.get(i + 1, j, k + 1), tx), c(this.get(i, j + 1, k + 1), this.get(i + 1, j + 1, k + 1), tx), ty),
      tz,
    );
  }

  /** The direction the value grows fastest, unit length (outward, for a distance). */
  gradient(x: number, y: number, z: number): V3 {
    const h = this.voxel * 0.5;
    const g: V3 = [
      this.sample(x + h, y, z) - this.sample(x - h, y, z),
      this.sample(x, y + h, z) - this.sample(x, y - h, z),
      this.sample(x, y, z + h) - this.sample(x, y, z - h),
    ];
    const l = Math.hypot(g[0], g[1], g[2]) || 1;
    return [g[0] / l, g[1] / l, g[2] / l];
  }

  /** Every block, with its block coordinates. */
  *eachBlock(): Generator<[number, number, number, Float32Array]> {
    for (const [key, b] of this.blocks) {
      const bk = (key % S) - OFF;
      const rest = Math.floor(key / S);
      const bj = (rest % S) - OFF;
      const bi = Math.floor(rest / S) - OFF;
      yield [bi, bj, bk, b];
    }
  }

  /** Map every stored value. */
  map(fn: (v: number) => number) {
    for (const b of this.blocks.values()) for (let i = 0; i < b.length; i++) b[i] = fn(b[i]!);
  }

  /** Drops the remembered last block (after the blocks were replaced from outside). */
  forget() {
    this.lastKey = -1;
    this.lastBlock = undefined;
  }

  get cells() {
    return this.blocks.size * BLOCK ** 3;
  }
}

/** The grid points (inclusive) whose positions fall in a box. */
function cellRange(voxel: number, min: V3, max: V3, clip?: Box3) {
  const lo = clip ? [Math.max(min[0], clip.min[0]), Math.max(min[1], clip.min[1]), Math.max(min[2], clip.min[2])] : min;
  const hi = clip ? [Math.min(max[0], clip.max[0]), Math.min(max[1], clip.max[1]), Math.min(max[2], clip.max[2])] : max;
  return {
    i0: Math.ceil(lo[0]! / voxel), i1: Math.floor(hi[0]! / voxel),
    j0: Math.ceil(lo[1]! / voxel), j1: Math.floor(hi[1]! / voxel),
    k0: Math.ceil(lo[2]! / voxel), k1: Math.floor(hi[2]! / voxel),
  };
}

// --- Shapes ------------------------------------------------------------------------------------------------------------

/** A solid as a signed distance (negative inside), with the box it fills, and values it carries (an age, a kind). */
export interface Shape {
  min: V3;
  max: V3;
  sd(x: number, y: number, z: number): number;
  /**
   * Values it lends the field's channels (shapesFields): one a channel in order, or by name when the channels are
   * named (a name it doesn't give is 0).
   */
  values?: number[] | Record<string, number>;
  /**
   * The shape as data, for kernels outside TypeScript (kernels.ts): its kind (0 sphere, 1 capsule, 2 ellipsoid, 3 disc,
   * 4 flat capsule), then its constructor's numbers. Set by this package's constructors; a hand-written shape has none.
   */
  spec?: number[];
}

/**
 * A shape with its `spec` (for the kernels) set so a copy made by spreading leaves it behind: `{ ...sphere(c, r), sd }`
 * has its own `sd`, which the kernels could not know, and must stay in TypeScript.
 */
function specced<T extends Shape>(spec: number[], s: T): T {
  return Object.defineProperty(s, "spec", { value: spec, enumerable: false, writable: true, configurable: true });
}

/** A shape carrying values for the field's channels, in order or by name. */
export const carrying = <T extends Shape>(s: T, values: number[] | Record<string, number>): T => Object.assign(s, { values });

export function sphere(c: V3, r: number): Shape {
  return specced([0, ...c, r], {
    min: [c[0] - r, c[1] - r, c[2] - r],
    max: [c[0] + r, c[1] + r, c[2] + r],
    sd: (x, y, z) => Math.hypot(x - c[0], y - c[1], z - c[2]) - r,
  });
}

/** An ellipsoid with radii along x, y, z (approximate distance, good near its surface). */
export function ellipsoid(c: V3, r: V3): Shape {
  const m = Math.max(r[0], r[1], r[2]);
  return specced([2, ...c, ...r], {
    min: [c[0] - m, c[1] - m, c[2] - m],
    max: [c[0] + m, c[1] + m, c[2] + m],
    sd: (x, y, z) => {
      const a = (x - c[0]) / r[0], b = (y - c[1]) / r[1], d = (z - c[2]) / r[2];
      const k0 = Math.hypot(a, b, d);
      const k1 = Math.hypot(a / r[0], b / r[1], d / r[2]);
      return k1 > 1e-9 ? (k0 * (k0 - 1)) / k1 : -Math.min(r[0], r[1], r[2]);
    },
  });
}

/**
 * A disc lying across `normal` (unit): `radius` wide, `thickness` through, its rim rounded. A smear, a film, a puddle
 * of gel or a patch of lichen laid on a surface, and a coin or a washer.
 */
export function disc(c: V3, normal: V3, radius: number, thickness: number): Shape {
  const h = thickness / 2;
  const e = radius + h;
  return specced([3, ...c, ...normal, radius, thickness], {
    min: [c[0] - e, c[1] - e, c[2] - e],
    max: [c[0] + e, c[1] + e, c[2] + e],
    sd: (x, y, z) => {
      const px = x - c[0], py = y - c[1], pz = z - c[2];
      const along = px * normal[0] + py * normal[1] + pz * normal[2];
      const across = Math.sqrt(Math.max(0, px * px + py * py + pz * pz - along * along));
      // Distance to a flat disc of radius − h, less h: flat faces, and a rim rounded at radius h.
      return Math.hypot(Math.max(0, across - (radius - h)), along) - h;
    },
  });
}

/**
 * A point moved along a distance field's gradient until it stands `at` from the surface (a few Newton steps): how a
 * curve, a blob or a decal is laid at an exact height over what a field was made of, whatever path brought it near.
 * Good within the field's band.
 */
export function settle(f: SparseField, p: V3, at: number, steps = 3): V3 {
  let x = p[0], y = p[1], z = p[2];
  for (let s = 0; s < steps; s++) {
    const d = f.sample(x, y, z) - at;
    if (Math.abs(d) < f.voxel * 0.02) break;
    const g = f.gradient(x, y, z);
    x -= g[0] * d;
    y -= g[1] * d;
    z -= g[2] * d;
  }
  return [x, y, z];
}

/** Where a ray met a field's surface. */
export interface RayHit {
  /** How far along the ray, in the field's units. */
  distance: number;
  point: V3;
  /** The field's gradient there, made unit: the surface's outward normal. */
  normal: V3;
}

/**
 * The first place along a ray (from `from`, along the unit `dir`, no further than `maxDistance`) where the field
 * falls to `iso`, by sphere tracing (Hart, 1996): each step goes as far as the field says nothing is nearer. A
 * narrow-band field reads its band width beyond the band, which is never more than the true distance, so the steps
 * stay safe there too. Line of sight and placement in a worker, from the field a cook already holds, without the
 * meshes it was made from. A ray that starts inside (at or under `iso`) hits at once. `null` when nothing is met.
 */
export function rayMarch(f: SparseField, from: V3, dir: V3, maxDistance: number, options: { iso?: number; maxSteps?: number } = {}): RayHit | null {
  const iso = options.iso ?? 0;
  const minStep = f.voxel * 0.25;
  const at = (t: number): V3 => [from[0] + dir[0] * t, from[1] + dir[1] * t, from[2] + dir[2] * t];
  let t = 0;
  let prev = f.sample(from[0], from[1], from[2]) - iso;
  if (prev <= 0) return hitAt(f, 0, from);
  for (let s = 0; s < (options.maxSteps ?? 4096) && t < maxDistance; s++) {
    const next = Math.min(t + Math.max(prev, minStep), maxDistance);
    const p = at(next);
    const d = f.sample(p[0], p[1], p[2]) - iso;
    if (d <= 0) {
      // Crossed: the last stretch is short, so the crossing is where the field, taken as linear along it, meets iso.
      const u = t + (next - t) * (prev / (prev - d));
      return hitAt(f, u, at(u));
    }
    t = next;
    prev = d;
  }
  return null;
}

function hitAt(f: SparseField, distance: number, point: V3): RayHit {
  const g = f.gradient(point[0], point[1], point[2]);
  const l = Math.hypot(g[0], g[1], g[2]) || 1;
  return { distance, point, normal: [g[0] / l, g[1] / l, g[2] / l] };
}

/**
 * A capsule pressed flat against a surface whose normal is `n`: as thick as `1 / flat` of its width across `n`. A
 * tendril, a root or a vein that spreads over what it grows on instead of standing off it like a pipe.
 */
export function flatCapsule(a: V3, b: V3, ra: number, rb: number, n: V3, flat: number): Shape {
  const c = capsule(a, b, ra, rb);
  const k = Math.max(1, flat);
  return specced([4, ...a, ...b, ra, rb, ...n, flat], {
    min: c.min,
    max: c.max,
    sd: (x, y, z) => {
      // Stretch space along n about the segment's middle: the capsule shrinks that way by k. Divided by k, the distance
      // stays a bound (never more than the true one), which is what a narrow band needs.
      const mx = (a[0] + b[0]) / 2, my = (a[1] + b[1]) / 2, mz = (a[2] + b[2]) / 2;
      const along = (x - mx) * n[0] + (y - my) * n[1] + (z - mz) * n[2];
      const e = along * (k - 1);
      return c.sd(x + n[0] * e, y + n[1] * e, z + n[2] * e) / Math.sqrt(k);
    },
  });
}

/** A capsule from `a` to `b` whose radius runs from `ra` to `rb` (a tapered limb, a root, a tendril's segment). */
export function capsule(a: V3, b: V3, ra: number, rb: number): Shape {
  const r = Math.max(ra, rb);
  const bx = b[0] - a[0], by = b[1] - a[1], bz = b[2] - a[2];
  const ll = bx * bx + by * by + bz * bz || 1e-12;
  return specced([1, ...a, ...b, ra, rb], {
    min: [Math.min(a[0], b[0]) - r, Math.min(a[1], b[1]) - r, Math.min(a[2], b[2]) - r],
    max: [Math.max(a[0], b[0]) + r, Math.max(a[1], b[1]) + r, Math.max(a[2], b[2]) + r],
    sd: (x, y, z) => {
      const px = x - a[0], py = y - a[1], pz = z - a[2];
      const t = Math.max(0, Math.min(1, (px * bx + py * by + pz * bz) / ll));
      return Math.hypot(px - bx * t, py - by * t, pz - bz * t) - (ra + (rb - ra) * t);
    },
  });
}

export interface ShapeFieldOptions {
  voxel: number;
  /** How many voxels either side of the surface hold exact distances. */
  band?: number;
  /**
   * How far shapes melt into each other, in metres: 0 a hard union, else a smooth one (an exponential smooth
   * minimum, which doesn't depend on the order shapes are added in, so a field can be built in any order or in
   * pieces).
   */
  smooth?: number;
  clip?: Box3;
  /**
   * The channels: how many values each shape carries into fields of their own (`Shape.values`), or their names, so
   * shapes give values by name and `named` hands the fields to `surfaceNets`' `sample` as attributes of those names.
   */
  channels?: number | readonly string[];
}

/** Signed distance to the union of shapes, in a narrow band (outside it, ±band voxels). */
export function shapesField(shapes: Iterable<Shape>, o: ShapeFieldOptions): SparseField {
  return shapesFields(shapes, o).sdf;
}

/**
 * Signed distance to the union of shapes, and fields of the values they carry, blended as the surfaces are: in a
 * smooth union by the same weights (a value's share where two shapes melt together is each one's pull on the surface
 * there), in a hard one the nearest shape's. Read back on a surface's vertices by `surfaceNets` (`sample`): the way
 * an age, a kind or a colour reaches the skin without searching for which shape each vertex came from (VDB's
 * attribute volumes, Houdini's attribute transfer).
 */
export function shapesFields(
  shapes: Iterable<Shape>,
  o: ShapeFieldOptions,
): { sdf: SparseField; channels: SparseField[]; named: Record<string, SparseField> } {
  const k0 = kernels();
  if (k0) {
    const list = [...shapes];
    if (list.every((s) => s.spec)) return shapesFieldsByKernel(k0, list, o);
    shapes = list;
  }
  const band = (o.band ?? 3) * o.voxel;
  const k = o.smooth ?? 0;
  const v = o.voxel;
  const names = typeof o.channels === "number" || o.channels === undefined ? null : o.channels;
  const nc = names ? names.length : ((o.channels as number | undefined) ?? 0);
  const ch = Array.from({ length: nc }, () => new SparseField(v, 0));
  const named: Record<string, SparseField> = {};
  names?.forEach((n, c) => (named[n] = ch[c]!));
  // A shape's values in channel order, whether it gives them in order or by name.
  const valuesOf = (s: Shape): ArrayLike<number> | undefined => {
    const vals = s.values;
    if (!vals || Array.isArray(vals)) return vals as number[] | undefined;
    return names ? names.map((n) => (vals as Record<string, number>)[n] ?? 0) : undefined;
  };
  if (k <= 0) {
    const f = new SparseField(v, band);
    for (const s of shapes) {
      const vals = valuesOf(s);
      const r = cellRange(v, [s.min[0] - band, s.min[1] - band, s.min[2] - band], [s.max[0] + band, s.max[1] + band, s.max[2] + band], o.clip);
      for (let kk = r.k0; kk <= r.k1; kk++)
        for (let j = r.j0; j <= r.j1; j++)
          for (let i = r.i0; i <= r.i1; i++) {
            const d = s.sd(i * v, j * v, kk * v);
            if (d >= band) continue;
            const was = f.get(i, j, kk);
            const dd = Math.max(-band, d);
            if (dd < was) {
              f.set(i, j, kk, dd);
              for (let c = 0; c < nc; c++) ch[c]!.set(i, j, kk, vals?.[c] ?? 0);
            }
          }
    }
    return { sdf: f, channels: ch, named };
  }
  // Smooth: sum w = exp(−d / k) per point, then d = −k ln(sum); a channel is the sum of w·value over the sum of w.
  // Each shape counts out to where its share is small (2k past the band: e^−2 of a shape at the band's edge).
  const reach = band + 2 * k;
  const acc = new SparseField(v, 0);
  for (const s of shapes) {
    const r = cellRange(v, [s.min[0] - reach, s.min[1] - reach, s.min[2] - reach], [s.max[0] + reach, s.max[1] + reach, s.max[2] + reach], o.clip);
    const vals = valuesOf(s);
    for (let kk = r.k0; kk <= r.k1; kk++)
      for (let j = r.j0; j <= r.j1; j++)
        for (let i = r.i0; i <= r.i1; i++) {
          const d = s.sd(i * v, j * v, kk * v);
          if (d >= reach) continue;
          const w = Math.exp(-Math.max(-band, d) / k);
          acc.add(i, j, kk, w);
          for (let c = 0; c < nc; c++) ch[c]!.add(i, j, kk, w * (vals?.[c] ?? 0));
        }
  }
  for (const [key, a] of acc.blocks) {
    for (let c = 0; c < nc; c++) {
      const cb = ch[c]!.blocks.get(key)!;
      for (let i = 0; i < a.length; i++) cb[i] = a[i]! > 0 ? cb[i]! / a[i]! : 0;
    }
  }
  acc.map((a) => (a > 0 ? Math.max(-band, Math.min(band, -k * Math.log(a))) : band));
  // The background now means "far outside".
  const f = new SparseField(v, band);
  for (const [key, b] of acc.blocks) f.blocks.set(key, b);
  return { sdf: f, channels: ch, named };
}

// --- Inside and outside ----------------------------------------------------------------------------------------------

/**
 * Signs an unsigned distance: everything the open air can't reach is inside. The air is flooded from the box's faces
 * where nothing is near, and from `air` (points known to be in the open, such as a generator's own guide), through
 * every point at least `iso` from a surface; whatever it doesn't reach is enclosed, and its distance is negated (filled
 * at −band where it was never written). Its surface at `iso` is then one skin on the outside of the solids, where the
 * unsigned one also lined their insides. A thing open to the box's edge is closed by the box (a floor cut at the
 * edge of what was read).
 */
export function signByFlood(f: SparseField, iso: number, box: Box3, air: V3[] = []): { outside: number; inside: number } {
  const k = kernels();
  if (k) {
    // Signed in place in the kernel: a field living there stays there; one in JavaScript goes there and stays.
    const { field, temporary } = kernelFieldOf(k, f);
    let signed: Uint32Array;
    try {
      signed = field.signByFlood(iso, Float64Array.from([...box.min, ...box.max]), Float64Array.from(air.flat()));
    } catch (error) {
      // A copy made for the call goes with it (see surfaceNetsByKernel).
      if (temporary) field.free();
      throw error;
    }
    const [outside, inside] = signed;
    if (temporary) f.replaceWithKernel(field);
    return { outside: outside!, inside: inside! };
  }
  const v = f.voxel;
  const i0 = Math.ceil(box.min[0] / v), i1 = Math.floor(box.max[0] / v);
  const j0 = Math.ceil(box.min[1] / v), j1 = Math.floor(box.max[1] / v);
  const k0 = Math.ceil(box.min[2] / v), k1 = Math.floor(box.max[2] / v);
  const nx = i1 - i0 + 1, ny = j1 - j0 + 1, nz = k1 - k0 + 1;
  if (nx <= 0 || ny <= 0 || nz <= 0) return { outside: 0, inside: 0 };
  const N = nx * ny * nz;
  const val = new Float32Array(N);
  /** 0 unknown open, 1 near a surface, 2 reached by the air. */
  const state = new Uint8Array(N);
  let c = 0;
  for (let k = k0; k <= k1; k++)
    for (let j = j0; j <= j1; j++)
      for (let i = i0; i <= i1; i++, c++) {
        const d = f.get(i, j, k);
        val[c] = d;
        if (d < iso) state[c] = 1;
      }
  const queue = new Int32Array(N);
  let head = 0, tail = 0;
  const seed = (c: number) => {
    if (state[c] === 0) {
      state[c] = 2;
      queue[tail++] = c;
    }
  };
  const idx = (i: number, j: number, k: number) => i - i0 + nx * (j - j0 + ny * (k - k0));
  // The box's faces where nothing is near (the background), and the points given as air.
  for (let k = k0; k <= k1; k++)
    for (let j = j0; j <= j1; j++)
      for (let i = i0; i <= i1; i++) {
        if (i !== i0 && i !== i1 && j !== j0 && j !== j1 && k !== k0 && k !== k1) continue;
        const c = idx(i, j, k);
        // As the cells hold it: a 32-bit band can round below the 64-bit one (0.06 at 2 cm), and then nothing floods.
        if (val[c]! >= Math.fround(f.background)) seed(c);
      }
  // An air point may fall in something (a projector on its tripod where the room's middle is): the nearest open point
  // within 60 cm of it is taken instead.
  const look = Math.ceil(0.6 / v);
  for (const p of air) {
    const pi = Math.round(p[0] / v), pj = Math.round(p[1] / v), pk = Math.round(p[2] / v);
    let best = -1, bd = Infinity;
    for (let dk = -look; dk <= look; dk++)
      for (let dj = -look; dj <= look; dj++)
        for (let di = -look; di <= look; di++) {
          const i = pi + di, j = pj + dj, k = pk + dk;
          if (i < i0 || i > i1 || j < j0 || j > j1 || k < k0 || k > k1) continue;
          const d = di * di + dj * dj + dk * dk;
          if (d < bd && state[idx(i, j, k)] === 0) {
            bd = d;
            best = idx(i, j, k);
          }
        }
    if (best >= 0) seed(best);
  }
  const sx = 1, sy = nx, sz = nx * ny;
  while (head < tail) {
    const c = queue[head++]!;
    const i = c % nx, j = Math.floor(c / nx) % ny, k = Math.floor(c / sz);
    if (i > 0) seed(c - sx);
    if (i < nx - 1) seed(c + sx);
    if (j > 0) seed(c - sy);
    if (j < ny - 1) seed(c + sy);
    if (k > 0) seed(c - sz);
    if (k < nz - 1) seed(c + sz);
  }
  let inside = 0;
  c = 0;
  for (let k = k0; k <= k1; k++)
    for (let j = j0; j <= j1; j++)
      for (let i = i0; i <= i1; i++, c++)
        if (state[c] === 0) {
          f.set(i, j, k, -Math.min(val[c]!, f.background));
          inside++;
        }
  return { outside: tail, inside };
}

// --- Triangles -------------------------------------------------------------------------------------------------------

/** Squared distance from p to the triangle abc (Ericson, Real-Time Collision Detection 5.1.5), flat arrays. */
export function pointTriangleDist2(
  px: number, py: number, pz: number,
  ax: number, ay: number, az: number,
  bx: number, by: number, bz: number,
  cx: number, cy: number, cz: number,
): number {
  const abx = bx - ax, aby = by - ay, abz = bz - az;
  const acx = cx - ax, acy = cy - ay, acz = cz - az;
  const apx = px - ax, apy = py - ay, apz = pz - az;
  const d1 = abx * apx + aby * apy + abz * apz;
  const d2 = acx * apx + acy * apy + acz * apz;
  const q = (x: number, y: number, z: number) => (px - x) ** 2 + (py - y) ** 2 + (pz - z) ** 2;
  if (d1 <= 0 && d2 <= 0) return q(ax, ay, az);
  const bpx = px - bx, bpy = py - by, bpz = pz - bz;
  const d3 = abx * bpx + aby * bpy + abz * bpz;
  const d4 = acx * bpx + acy * bpy + acz * bpz;
  if (d3 >= 0 && d4 <= d3) return q(bx, by, bz);
  const vc = d1 * d4 - d3 * d2;
  if (vc <= 0 && d1 >= 0 && d3 <= 0) {
    const t = d1 / (d1 - d3);
    return q(ax + abx * t, ay + aby * t, az + abz * t);
  }
  const cpx = px - cx, cpy = py - cy, cpz = pz - cz;
  const d5 = abx * cpx + aby * cpy + abz * cpz;
  const d6 = acx * cpx + acy * cpy + acz * cpz;
  if (d6 >= 0 && d5 <= d6) return q(cx, cy, cz);
  const vb = d5 * d2 - d1 * d6;
  if (vb <= 0 && d2 >= 0 && d6 <= 0) {
    const t = d2 / (d2 - d6);
    return q(ax + acx * t, ay + acy * t, az + acz * t);
  }
  const va = d3 * d6 - d5 * d4;
  if (va <= 0 && d4 - d3 >= 0 && d5 - d6 >= 0) {
    const t = (d4 - d3) / (d4 - d3 + (d5 - d6));
    return q(bx + (cx - bx) * t, by + (cy - by) * t, bz + (cz - bz) * t);
  }
  const den = 1 / (va + vb + vc);
  const v = vb * den, w = vc * den;
  return q(ax + abx * v + acx * w, ay + aby * v + acy * w, az + abz * v + acz * w);
}

export interface TriangleFieldOptions {
  voxel: number;
  band?: number;
  /** Only this box is filled: a floor ten metres wide costs only the part inside it. */
  clip?: Box3;
}

/**
 * Unsigned distance to triangles (nine numbers each, world space), in a narrow band. Its surface at a small positive
 * distance is the triangles' skin, closed round thin parts and joined across gaps narrower than twice that distance:
 * the "remesh to grid" step that turns a pile of separate, overlapping meshes into one even surface to grow on.
 */
export function trianglesField(tris: ArrayLike<number>, o: TriangleFieldOptions): SparseField {
  const k = kernels();
  if (k) {
    return fieldFromKernel(k.sdfTrianglesField(Float64Array.from(tris), o.voxel, o.band ?? 3, o.clip ? Float64Array.from([...o.clip.min, ...o.clip.max]) : new Float64Array()));
  }
  const v = o.voxel;
  const band = (o.band ?? 3) * v;
  const f = new SparseField(v, band);
  const n = Math.floor(tris.length / 9);
  for (let t = 0; t < n; t++) {
    const o9 = t * 9;
    const ax = tris[o9]!, ay = tris[o9 + 1]!, az = tris[o9 + 2]!;
    const bx = tris[o9 + 3]!, by = tris[o9 + 4]!, bz = tris[o9 + 5]!;
    const cx = tris[o9 + 6]!, cy = tris[o9 + 7]!, cz = tris[o9 + 8]!;
    // Skip degenerate triangles.
    const ux = bx - ax, uy = by - ay, uz = bz - az, wx = cx - ax, wy = cy - ay, wz = cz - az;
    const nx = uy * wz - uz * wy, ny = uz * wx - ux * wz, nz = ux * wy - uy * wx;
    const area2 = Math.hypot(nx, ny, nz);
    if (area2 < 1e-12) continue;
    const r = cellRange(
      v,
      [Math.min(ax, bx, cx) - band, Math.min(ay, by, cy) - band, Math.min(az, bz, cz) - band],
      [Math.max(ax, bx, cx) + band, Math.max(ay, by, cy) + band, Math.max(az, bz, cz) + band],
      o.clip,
    );
    // The plane's distance first: most points of a big triangle's box are far off its plane.
    const inx = nx / area2, iny = ny / area2, inz = nz / area2;
    for (let k = r.k0; k <= r.k1; k++)
      for (let j = r.j0; j <= r.j1; j++)
        for (let i = r.i0; i <= r.i1; i++) {
          const px = i * v, py = j * v, pz = k * v;
          if (Math.abs((px - ax) * inx + (py - ay) * iny + (pz - az) * inz) >= band) continue;
          const d = Math.sqrt(pointTriangleDist2(px, py, pz, ax, ay, az, bx, by, bz, cx, cy, cz));
          if (d < band) f.min(i, j, k, d);
        }
  }
  return f;
}

/** A field a kernel made, as this package holds one: kept in the kernel until JavaScript reads it (`SparseField.fromKernel`). */
export const fieldFromKernel = (k: KernelField): SparseField => SparseField.fromKernel(k);

/**
 * A field as a kernel takes it: the kernel's own when it lives there (no copy), else a copy of its blocks, which the
 * caller frees after (`temporary`).
 */
export function kernelFieldOf(k: FieldKernels, f: SparseField): { field: KernelField; temporary: boolean } {
  if (f.resident) return { field: f.resident, temporary: false };
  const b = fieldBlocks(f);
  return { field: new k.SdfField(f.voxel, f.background, b.keys, b.values), temporary: true };
}

/** A field's blocks as the kernels take them: coordinates three a block, values `8³` a block. */
export function fieldBlocks(f: SparseField): { keys: Int32Array; values: Float32Array } {
  const n = BLOCK ** 3;
  const keys = new Int32Array(f.blocks.size * 3);
  const values = new Float32Array(f.blocks.size * n);
  let at = 0;
  for (const [bi, bj, bk, b] of f.eachBlock()) {
    keys.set([bi, bj, bk], at * 3);
    values.set(b, at * n);
    at++;
  }
  return { keys, values };
}

function shapesFieldsByKernel(k: NonNullable<ReturnType<typeof kernels>>, shapes: Shape[], o: ShapeFieldOptions) {
  const names = typeof o.channels === "number" || o.channels === undefined ? null : o.channels;
  const nc = names ? names.length : ((o.channels as number | undefined) ?? 0);
  const STRIDE = 15;
  const records = new Float64Array(shapes.length * STRIDE);
  const values = new Float64Array(shapes.length * nc);
  shapes.forEach((s, i) => {
    records.set(s.spec!, i * STRIDE);
    const vals = s.values;
    for (let c = 0; c < nc; c++) values[i * nc + c] = Array.isArray(vals) ? (vals[c] ?? 0) : names && vals ? ((vals as Record<string, number>)[names[c]!] ?? 0) : 0;
  });
  const clip = o.clip ? Float64Array.from([...o.clip.min, ...o.clip.max]) : new Float64Array();
  const out = k.sdfShapesFields(records, values, nc, o.voxel, o.band ?? 3, o.smooth ?? 0, clip);
  const fields: SparseField[] = [];
  try {
    for (let i = 0; i < out.length; i++) fields.push(fieldFromKernel(out.take(i)!));
    const [sdf, ...channels] = fields;
    const named: Record<string, SparseField> = {};
    names?.forEach((n, c) => (named[n] = channels[c]!));
    return { sdf: sdf!, channels, named };
  } catch (error) {
    // Those taken before a failure are freed with it.
    for (const f of fields) f.free();
    throw error;
  } finally {
    out.free();
  }
}
