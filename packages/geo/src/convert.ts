// Between the core's `Geometry` (geometry.ts) and this package's indexed-triangle `Mesh` (mesh.ts), whose attributes are
// all per point. Operators move onto `Geometry` one at a time, each checked against its `Mesh` output, through these.

import { type Attribute, Geometry, polygonTriangles } from "./geometry.ts";
import type { Mesh } from "./mesh.ts";

/** A mesh as a geometry: its vertices become points, its triangles polygons; `normals` becomes the `normal` point attribute. */
export function geometryFromMesh(mesh: Mesh): Geometry {
  const g = new Geometry();
  g.addPoints(mesh.positions);
  const triangles = mesh.indices.length / 3;
  g.pointOf = Int32Array.from(mesh.indices);
  g.primStart = Int32Array.from({ length: triangles + 1 }, (_, t) => t * 3);
  g.primKind = new Uint8Array(triangles);
  g.primClosed = new Uint8Array(triangles).fill(1);
  if (mesh.normals && mesh.normals.length === mesh.positions.length) {
    (g.add("point", "normal").data as Float32Array).set(mesh.normals);
  }
  for (const [name, a] of Object.entries(mesh.attrs)) {
    const attribute = g.add("point", name, { storage: "f32", size: a.size, meaning: "value" });
    (attribute.data as Float32Array).set(a.data);
  }
  return g;
}

/**
 * A geometry's polygons as a mesh: each polygon fanned into triangles from its first corner. A point used by vertices
 * whose vertex attributes differ (a UV seam) is split into one mesh vertex per distinct set, as three.js needs, and
 * vertex attributes become per-vertex attributes of the mesh. Point attributes come along; `f32` ones only (the mesh's
 * attributes are floats), others are left out. Polylines, volumes and packed primitives are left out.
 */
export function meshFromGeometry(g: Geometry): Mesh {
  const vertexAttributes = [...g.attributes.vertex].filter(([, a]) => a.storage === "f32");
  const pointAttributes = [...g.attributes.point].filter(([n, a]) => a.storage === "f32" && n !== "position");
  // One mesh vertex per distinct (point, vertex attribute values).
  const key = (v: number) => {
    let k = String(g.pointOf[v]);
    for (const [, a] of vertexAttributes) for (let c = 0; c < a.size; c++) k += `,${a.data[v * a.size + c]}`;
    return k;
  };
  const meshVertex = new Map<string, number>();
  const sourceVertex: number[] = [];
  const ofVertex = new Int32Array(g.vertexCount).fill(-1);
  const indices: number[] = [];
  for (let prim = 0; prim < g.primitiveCount; prim++) {
    if (g.kindOf(prim) !== "polygon") continue;
    const start = g.primStart[prim]!;
    const end = g.primStart[prim + 1]!;
    for (let v = start; v < end; v++) {
      const k = key(v);
      let m = meshVertex.get(k);
      if (m === undefined) {
        m = sourceVertex.push(v) - 1;
        meshVertex.set(k, m);
      }
      ofVertex[v] = m;
    }
    for (const [a, b, c] of polygonTriangles(g, prim)) indices.push(ofVertex[start + a]!, ofVertex[start + b]!, ofVertex[start + c]!);
  }
  const n = sourceVertex.length;
  const P = g.get("point", "position");
  const positions = new Float32Array(n * 3);
  sourceVertex.forEach((v, m) => positions.set(P ? P.data.subarray(g.pointOf[v]! * 3, g.pointOf[v]! * 3 + 3) : [0, 0, 0], m * 3));
  const attrs: Mesh["attrs"] = {};
  const take = (name: string, a: Attribute, at: (v: number) => number) => {
    const data = new Float32Array(n * a.size);
    sourceVertex.forEach((v, m) => {
      for (let c = 0; c < a.size; c++) data[m * a.size + c] = a.data[at(v) * a.size + c]!;
    });
    attrs[name] = { size: a.size, data };
  };
  for (const [name, a] of pointAttributes) take(name, a, (v) => g.pointOf[v]!);
  for (const [name, a] of vertexAttributes) take(name, a, (v) => v);
  const mesh: Mesh = { positions, indices: Uint32Array.from(indices), attrs };
  if (attrs.normal?.size === 3) {
    mesh.normals = attrs.normal.data;
    delete attrs.normal;
  }
  return mesh;
}
