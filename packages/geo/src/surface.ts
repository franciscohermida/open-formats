// A field's surface as a mesh: naive Surface Nets (Gibson 1998), one vertex per grid cell the surface crosses, at the
// mean of where it crosses the cell's edges, and a quad across every crossed grid edge. Smoother than Marching Cubes'
// facets and with no stair steps, evenly spaced (a vertex a voxel apart), and all quads, split into triangles along
// their shorter diagonal. Normals come from the field's gradient, so they are as smooth as the field.

import { BLOCK, SparseField, fieldBlocks, kernelFieldOf } from "./field.ts";
import { type KernelFields, type KernelSurface, kernels } from "./kernels.ts";
import type { Mesh } from "./mesh.ts";

/** The 12 edges of a cell, as pairs of its 8 corners (corner c at x = c & 1, y = c >> 1 & 1, z = c >> 2 & 1). */
const EDGES: [number, number][] = [
  [0, 1], [2, 3], [4, 5], [6, 7],
  [0, 2], [1, 3], [4, 6], [5, 7],
  [0, 4], [1, 5], [2, 6], [3, 7],
];

export interface SurfaceOptions {
  /** The value the surface stands at (0 for a signed distance; a small offset for an unsigned one). */
  iso?: number;
  /** Normals from the field's gradient (the default) or none. */
  normals?: boolean;
  /** Fields read at every vertex into an attribute of the same name (field.ts `shapesFields`' channels). */
  sample?: Record<string, SparseField>;
}

export function surfaceNets(f: SparseField, o: SurfaceOptions = {}): Mesh {
  const k = kernels();
  if (k) return surfaceNetsByKernel(k, f, o);
  const iso = o.iso ?? 0;
  const v = f.voxel;
  // Cells are scanned in every written block and the blocks below each (a cell's far corners may be written while
  // its own are not).
  const scan = new Map<number, [number, number, number]>();
  for (const [bi, bj, bk] of f.eachBlock())
    for (let dz = -1; dz <= 0; dz++)
      for (let dy = -1; dy <= 0; dy++)
        for (let dx = -1; dx <= 0; dx++) scan.set(SparseField.key(bi + dx, bj + dy, bk + dz), [bi + dx, bj + dy, bk + dz]);

  const vertexOf = new Map<number, Int32Array>();
  const vid = (i: number, j: number, k: number) => vertexOf.get(SparseField.key(i >> 3, j >> 3, k >> 3))?.[(i & 7) + BLOCK * ((j & 7) + BLOCK * (k & 7))] ?? -1;
  const pos: number[] = [];
  const nrmList: number[] = [];
  /** Per vertex: its cell and which of its corners are inside. */
  const cellsI: number[] = [], cellsJ: number[] = [], cellsK: number[] = [], masks: number[] = [];
  const c = new Float64Array(8);

  for (const [bi, bj, bk] of scan.values()) {
    const own = f.blocks.has(SparseField.key(bi, bj, bk));
    let ids: Int32Array | undefined;
    for (let lz = 0; lz < BLOCK; lz++)
      for (let ly = 0; ly < BLOCK; ly++)
        for (let lx = 0; lx < BLOCK; lx++) {
          // A cell wholly inside an unwritten block is all background.
          if (!own && lx < BLOCK - 1 && ly < BLOCK - 1 && lz < BLOCK - 1) continue;
          const i = bi * BLOCK + lx, j = bj * BLOCK + ly, k = bk * BLOCK + lz;
          let mask = 0;
          for (let q = 0; q < 8; q++) {
            c[q] = f.get(i + (q & 1), j + ((q >> 1) & 1), k + ((q >> 2) & 1));
            if (c[q]! < iso) mask |= 1 << q;
          }
          if (mask === 0 || mask === 255) continue;
          let x = 0, y = 0, z = 0, m = 0;
          for (const [a, b] of EDGES) {
            const va = c[a]!, vb = c[b]!;
            if (va < iso === vb < iso) continue;
            const t = (iso - va) / (vb - va);
            x += (a & 1) + ((b & 1) - (a & 1)) * t;
            y += ((a >> 1) & 1) + (((b >> 1) & 1) - ((a >> 1) & 1)) * t;
            z += ((a >> 2) & 1) + (((b >> 2) & 1) - ((a >> 2) & 1)) * t;
            m++;
          }
          if (!ids) {
            ids = new Int32Array(BLOCK ** 3).fill(-1);
            vertexOf.set(SparseField.key(bi, bj, bk), ids);
          }
          ids[lx + BLOCK * (ly + BLOCK * lz)] = pos.length / 3;
          const fx = x / m, fy = y / m, fz = z / m;
          pos.push((i + fx) * v, (j + fy) * v, (k + fz) * v);
          // The normal: the trilinear field's gradient at the vertex, from the corners already read.
          const gx = (1 - fy) * (1 - fz) * (c[1]! - c[0]!) + fy * (1 - fz) * (c[3]! - c[2]!) + (1 - fy) * fz * (c[5]! - c[4]!) + fy * fz * (c[7]! - c[6]!);
          const gy = (1 - fx) * (1 - fz) * (c[2]! - c[0]!) + fx * (1 - fz) * (c[3]! - c[1]!) + (1 - fx) * fz * (c[6]! - c[4]!) + fx * fz * (c[7]! - c[5]!);
          const gz = (1 - fx) * (1 - fy) * (c[4]! - c[0]!) + fx * (1 - fy) * (c[5]! - c[1]!) + (1 - fx) * fy * (c[6]! - c[2]!) + fx * fy * (c[7]! - c[3]!);
          const gl = Math.hypot(gx, gy, gz) || 1;
          nrmList.push(gx / gl, gy / gl, gz / gl);
          cellsI.push(i);
          cellsJ.push(j);
          cellsK.push(k);
          masks.push(mask);
        }
  }

  const positions = Float32Array.from(pos);
  const tris: number[] = [];
  const quad = (a: number, b: number, cc: number, d: number, flip: boolean) => {
    if (a < 0 || b < 0 || cc < 0 || d < 0) return;
    if (flip) [b, d] = [d, b];
    // The shorter diagonal.
    const d2 = (p: number, q: number) =>
      (positions[p * 3]! - positions[q * 3]!) ** 2 + (positions[p * 3 + 1]! - positions[q * 3 + 1]!) ** 2 + (positions[p * 3 + 2]! - positions[q * 3 + 2]!) ** 2;
    if (d2(a, cc) <= d2(b, d)) tris.push(a, b, cc, a, cc, d);
    else tris.push(a, b, d, b, cc, d);
  };
  for (let n = 0; n < masks.length; n++) {
    const i = cellsI[n]!, j = cellsJ[n]!, k = cellsK[n]!, mask = masks[n]!;
    const in0 = (mask & 1) !== 0;
    // The edge from corner 0 along x is shared by the cells at (i, j−dy, k−dz).
    // Wound so the faces look toward rising values (out of a solid).
    if (in0 !== ((mask & 2) !== 0)) quad(n, vid(i, j - 1, k), vid(i, j - 1, k - 1), vid(i, j, k - 1), !in0);
    if (in0 !== ((mask & 4) !== 0)) quad(n, vid(i, j, k - 1), vid(i - 1, j, k - 1), vid(i - 1, j, k), !in0);
    if (in0 !== ((mask & 16) !== 0)) quad(n, vid(i - 1, j, k), vid(i - 1, j - 1, k), vid(i, j - 1, k), !in0);
  }

  const mesh: Mesh = { positions, indices: Uint32Array.from(tris), attrs: {} };
  if (o.normals !== false) mesh.normals = Float32Array.from(nrmList);
  for (const [name, field] of Object.entries(o.sample ?? {})) {
    const data = new Float32Array(positions.length / 3);
    for (let i = 0; i < data.length; i++) data[i] = field.sample(positions[i * 3]!, positions[i * 3 + 1]!, positions[i * 3 + 2]!);
    mesh.attrs[name] = { size: 1, data };
  }
  return mesh;
}

function surfaceNetsByKernel(k: NonNullable<ReturnType<typeof kernels>>, f: SparseField, o: SurfaceOptions): Mesh {
  // A field living in the kernel goes as it is; one in JavaScript is copied in for the call.
  // Everything made here is freed however the call ends: a call that runs out of WebAssembly memory part way would
  // otherwise leave its copies there, where only JavaScript's collector would find them (2026-11-16).
  const { field, temporary } = kernelFieldOf(k, f);
  let samples: KernelFields | undefined;
  let out: KernelSurface | undefined;
  try {
    const made = new k.SdfFields();
    samples = made;
    const names = Object.keys(o.sample ?? {});
    for (const name of names) {
      const s = o.sample![name]!;
      if (s.resident && made.pushField) made.pushField(s.resident);
      else {
        const b = fieldBlocks(s);
        made.push(s.voxel, s.background, b.keys, b.values);
      }
    }
    const surface = k.sdfSurfaceNets(field, o.iso ?? 0, o.normals !== false, made);
    out = surface;
    const mesh: Mesh = { positions: surface.positions, indices: surface.indices, attrs: {} };
    if (o.normals !== false) mesh.normals = surface.normals;
    names.forEach((name, i) => (mesh.attrs[name] = { size: 1, data: surface.sample(i) }));
    return mesh;
  } finally {
    out?.free();
    samples?.free();
    if (temporary) field.free();
  }
}
