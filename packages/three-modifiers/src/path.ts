// Copies of a piece spaced along a path: chain links, rivets, a belt's holes, cable ties. A frame is carried along the
// path by parallel transport (it turns only as much as the path does, never spinning about it), and each copy is set
// in the frame at its distance: its +X along the path, its +Z the frame's up, then turned `twist` degrees about the
// path per copy (90 for a chain's alternating links). Ours: Max does this with Spacing Tool or PathDeform.
import { BufferAttribute, BufferGeometry, Matrix3, Matrix4, Vector3 } from "three";

export interface AlongPathOptions {
  /** Distance between copies; with `count` too, `count` copies this far apart from `start`. */
  spacing?: number;
  /** How many copies; without `spacing`, spread evenly over the whole path, its ends included. */
  count?: number;
  /** Where the first copy sits, as a distance along the path (0 by default). */
  start?: number;
  /** The up the frame starts from (+Z by default; another when the path starts along Z). */
  up?: readonly [number, number, number];
  /** Degrees each copy is turned about the path more than the one before (0 by default). */
  twist?: number;
}

type Point = readonly [number, number, number];

/** A frame for each copy: where it sits and how it is turned, as matrices to set a piece's copies by. */
export function framesAlongPath(points: readonly Point[], options: AlongPathOptions = {}): Matrix4[] {
  const path = points.map((p) => new Vector3(p[0], p[1], p[2]));
  if (path.length < 2) return [];
  const lengths = [0];
  for (let i = 1; i < path.length; i++) lengths.push(lengths[i - 1]! + path[i]!.distanceTo(path[i - 1]!));
  const total = lengths[lengths.length - 1]!;
  if (total <= 0) return [];
  const start = options.start ?? 0;
  let at: number[];
  if (options.spacing !== undefined && options.spacing > 0) {
    const count = options.count ?? Math.floor((total - start) / options.spacing + 1e-6) + 1;
    at = Array.from({ length: Math.max(0, count) }, (_, i) => start + i * options.spacing!);
  } else {
    const count = Math.max(1, options.count ?? 2);
    at = Array.from({ length: count }, (_, i) => (count === 1 ? start : start + ((total - start) * i) / (count - 1)));
  }
  at = at.filter((s) => s >= -1e-6 && s <= total + 1e-6);
  // Each segment's direction, and an up carried from one to the next by the rotation between them.
  const tangents = path.slice(1).map((p, i) => p.clone().sub(path[i]!).normalize());
  const ups: Vector3[] = [];
  const first = new Vector3(...(options.up ?? [0, 0, 1]));
  let up = first.sub(tangents[0]!.clone().multiplyScalar(first.dot(tangents[0]!)));
  if (up.lengthSq() < 1e-12) up = new Vector3(1, 0, 0).sub(tangents[0]!.clone().multiplyScalar(tangents[0]!.x));
  up.normalize();
  ups.push(up.clone());
  for (let i = 1; i < tangents.length; i++) {
    const axis = new Vector3().crossVectors(tangents[i - 1]!, tangents[i]!);
    const sine = axis.length();
    if (sine > 1e-9) {
      const angle = Math.atan2(sine, tangents[i - 1]!.dot(tangents[i]!));
      up = up.clone().applyAxisAngle(axis.normalize(), angle);
    }
    ups.push(up.clone().normalize());
  }
  const twist = ((options.twist ?? 0) * Math.PI) / 180;
  return at.map((s, n) => {
    let k = lengths.findIndex((l) => l >= s) - 1;
    k = Math.min(Math.max(k, 0), tangents.length - 1);
    const local = (s - lengths[k]!) / Math.max(lengths[k + 1]! - lengths[k]!, 1e-12);
    const position = path[k]!.clone().lerp(path[k + 1]!, Math.min(Math.max(local, 0), 1));
    const x = tangents[k]!.clone();
    const z = ups[k]!.clone().applyAxisAngle(x, twist * n);
    const y = new Vector3().crossVectors(z, x);
    return new Matrix4().makeBasis(x, y, z).setPosition(position);
  });
}

/**
 * The piece copied along the path into one geometry: every attribute it has copied too (skin weights, colours, UVs),
 * positions and normals moved by each copy's frame. Groups repeat per copy. Indexed when the piece is.
 */
export function arrayAlongPath(piece: BufferGeometry, points: readonly Point[], options: AlongPathOptions = {}): BufferGeometry {
  const frames = framesAlongPath(points, options);
  const out = new BufferGeometry();
  const count = piece.getAttribute("position").count;
  for (const [name, attribute] of Object.entries(piece.attributes)) {
    const size = attribute.itemSize;
    const ArrayType = (attribute.array as Float32Array).constructor as new (n: number) => Float32Array;
    const values = new ArrayType(count * size * frames.length);
    const vector = new Vector3();
    frames.forEach((frame, f) => {
      const turn = new Matrix3().getNormalMatrix(frame);
      for (let i = 0; i < count; i++) {
        const at = (f * count + i) * size;
        if (name === "position" || name === "normal" || name === "tangent") {
          vector.set(attribute.getX(i), attribute.getY(i), attribute.getZ(i));
          if (name === "position") vector.applyMatrix4(frame);
          else vector.applyMatrix3(turn).normalize();
          values[at] = vector.x;
          values[at + 1] = vector.y;
          values[at + 2] = vector.z;
          if (size === 4) values[at + 3] = attribute.getW(i);
        } else {
          for (let j = 0; j < size; j++) values[at + j] = attribute.getComponent(i, j);
        }
      }
    });
    out.setAttribute(name, new BufferAttribute(values, size, attribute.normalized));
  }
  if (piece.index) {
    const index = piece.index.array;
    const indices = new Uint32Array(index.length * frames.length);
    frames.forEach((_, f) => {
      for (let i = 0; i < index.length; i++) indices[f * index.length + i] = index[i]! + f * count;
    });
    out.setIndex(new BufferAttribute(indices, 1));
  }
  const per = piece.index ? piece.index.count : count;
  frames.forEach((_, f) => {
    for (const g of piece.groups) out.addGroup(g.start + f * per, g.count, g.materialIndex);
  });
  out.computeBoundingBox();
  out.computeBoundingSphere();
  return out;
}
