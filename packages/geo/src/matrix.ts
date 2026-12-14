// Matrix maths shared by `transform` and the copies (internal: operators.ts doesn't re-export it): a matrix's parts
// solved once, every attribute moved by its meaning, the rotation as a quaternion, winding reversed for a mirror.

import { Geometry } from "./geometry.ts";
import { Rebuild, verticesOf } from "./rebuild.ts";

export type M4 = ArrayLike<number>;

/** A 3×3 identity, a packed primitive's `transform` when it has none. */
export const IDENTITY3 = [1, 0, 0, 0, 1, 0, 0, 0, 1];

/** The meanings a matrix moves (`transform`). */
export const MOVED = new Set(["point", "vector", "normal", "quaternion", "matrix"]);

/** A matrix's parts, solved once: its 3×3 (row-major), the inverse transpose for normals, the determinant and the turn. */
export interface MatrixParts {
  a: (r: number, c: number) => number;
  l: number[];
  n: number[];
  det: number;
  turn: [number, number, number, number];
}

export function partsOf(m: M4): MatrixParts {
  const a = (r: number, c: number) => m[c * 4 + r]!;
  const l = [a(0, 0), a(0, 1), a(0, 2), a(1, 0), a(1, 1), a(1, 2), a(2, 0), a(2, 1), a(2, 2)]; // row-major 3×3
  const det = l[0]! * (l[4]! * l[8]! - l[5]! * l[7]!) - l[1]! * (l[3]! * l[8]! - l[5]! * l[6]!) + l[2]! * (l[3]! * l[7]! - l[4]! * l[6]!);
  // The inverse transpose (cofactors over the determinant), for normals.
  const n = [
    l[4]! * l[8]! - l[5]! * l[7]!, l[5]! * l[6]! - l[3]! * l[8]!, l[3]! * l[7]! - l[4]! * l[6]!,
    l[2]! * l[7]! - l[1]! * l[8]!, l[0]! * l[8]! - l[2]! * l[6]!, l[1]! * l[6]! - l[0]! * l[7]!,
    l[1]! * l[5]! - l[2]! * l[4]!, l[2]! * l[3]! - l[0]! * l[5]!, l[0]! * l[4]! - l[1]! * l[3]!,
  ].map((x) => x / (det || 1));
  return { a, l, n, det, turn: rotationOf(l, det) };
}

/**
 * Every element of `src` (`size` numbers each) moved by the matrix as its meaning says (`transform`), written into
 * `dst` from element `at`. `src` may be `dst` itself, at the same place.
 */
export function transformValues(p: MatrixParts, meaning: string, size: number, src: ArrayLike<number>, dst: Float32Array, at: number): void {
  const { a, l, n, turn } = p;
  const s = size;
  for (let e = 0; e * s < src.length; e++) {
    const i = e * s;
    const o = (at + e) * s;
    if ((meaning === "point" || meaning === "vector" || meaning === "normal") && s >= 3) {
      const [x, y, z] = [src[i]!, src[i + 1]!, src[i + 2]!];
      const k = meaning === "normal" ? n : l;
      let X = k[0]! * x + k[1]! * y + k[2]! * z;
      let Y = k[3]! * x + k[4]! * y + k[5]! * z;
      let Z = k[6]! * x + k[7]! * y + k[8]! * z;
      if (meaning === "point") (X += a(0, 3)), (Y += a(1, 3)), (Z += a(2, 3));
      if (meaning === "normal") {
        const len = Math.hypot(X, Y, Z) || 1;
        (X /= len), (Y /= len), (Z /= len);
      }
      for (let c = 3; c < s; c++) dst[o + c] = src[i + c]!;
      (dst[o] = X), (dst[o + 1] = Y), (dst[o + 2] = Z);
    } else if (meaning === "quaternion" && s === 4) {
      const [x, y, z, ww] = [src[i]!, src[i + 1]!, src[i + 2]!, src[i + 3]!];
      const [qx, qy, qz, qw] = turn;
      dst[o] = qw * x + qx * ww + qy * z - qz * y;
      dst[o + 1] = qw * y - qx * z + qy * ww + qz * x;
      dst[o + 2] = qw * z + qx * y - qy * x + qz * ww;
      dst[o + 3] = qw * ww - qx * x - qy * y - qz * z;
    } else if (meaning === "matrix" && (s === 16 || s === 9)) {
      const k = s === 16 ? 4 : 3;
      const x = Array.from({ length: s }, (_, j) => src[i + j]!);
      for (let c = 0; c < k; c++)
        for (let r = 0; r < k; r++) {
          let sum = 0;
          for (let j = 0; j < k; j++) sum += (k === 4 ? a(r, j) : l[r * 3 + j]!) * x[c * k + j]!;
          dst[o + c * k + r] = sum;
        }
    } else for (let c = 0; c < s; c++) dst[o + c] = src[i + c]!;
  }
}

/** The rotation in a 3×3 (row-major) as a quaternion x y z w: its columns made unit, one flipped when it mirrors. */
export function rotationOf(l: number[], det: number): [number, number, number, number] {
  const col = (c: number) => {
    const v = [l[c]!, l[3 + c]!, l[6 + c]!];
    const len = Math.hypot(...v) || 1;
    return v.map((x) => x / len);
  };
  const [c0, c1, c2] = [col(0), col(1), det < 0 ? col(2).map((x) => -x) : col(2)];
  const [m00, m10, m20, m01, m11, m21, m02, m12, m22] = [c0[0]!, c0[1]!, c0[2]!, c1[0]!, c1[1]!, c1[2]!, c2[0]!, c2[1]!, c2[2]!];
  const tr = m00 + m11 + m22;
  let q: [number, number, number, number];
  if (tr > 0) {
    const s = Math.sqrt(tr + 1) * 2;
    q = [(m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s, s / 4];
  } else if (m00 > m11 && m00 > m22) {
    const s = Math.sqrt(1 + m00 - m11 - m22) * 2;
    q = [s / 4, (m01 + m10) / s, (m02 + m20) / s, (m21 - m12) / s];
  } else if (m11 > m22) {
    const s = Math.sqrt(1 + m11 - m00 - m22) * 2;
    q = [(m01 + m10) / s, s / 4, (m12 + m21) / s, (m02 - m20) / s];
  } else {
    const s = Math.sqrt(1 + m22 - m00 - m11) * 2;
    q = [(m02 + m20) / s, (m12 + m21) / s, s / 4, (m10 - m01) / s];
  }
  return q;
}

/** Every polygon's winding reversed, its first corner kept first; its own triangulation renumbered to match. */
export function reversed(g: Geometry): Geometry {
  const r = new Rebuild(g);
  for (let p = 0; p < g.pointCount; p++) r.point(p);
  for (let prim = 0; prim < g.primitiveCount; prim++) {
    const vs = verticesOf(g, prim);
    const order = g.kindOf(prim) === "polygon" ? [vs[0]!, ...vs.slice(1).reverse()] : vs;
    for (const v of order) r.vertex(g.pointOf[v]!, v);
    r.primitive(prim);
  }
  const out = r.finish({ topologyChanged: true });
  const t = out.get("vertex", "triangulation");
  const before = g.get("vertex", "triangulation");
  if (t && before) {
    for (let prim = 0; prim < g.primitiveCount; prim++) {
      if (g.kindOf(prim) !== "polygon") continue;
      const start = g.primStart[prim]!;
      const corners = g.primStart[prim + 1]! - start;
      // Corner c is at (corners − c) % corners now; the k-th diagonal stays on the k-th vertex.
      for (let k = 0; k < corners; k++)
        for (let j = 0; j < 2; j++) {
          const c = before.data[(start + k) * 2 + j]!;
          t.data[(start + k) * 2 + j] = c < 0 ? -1 : (corners - c) % corners;
        }
    }
  }
  return out;
}
