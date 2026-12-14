// A geometry's own per-vertex attributes carried through the modifier stack: colour, any custom attribute, and skin
// weights. The engine carries map channels through every modifier (a new vertex takes its value from the ones it is
// made from), so each attribute rides as channels: two numbers a channel, from channel 1000 up. Skin is carried as
// one weight per bone, which blends correctly wherever vertices are made, and comes back as the four strongest bones
// with their weights adding up to 1. A vertex that comes back bound to no bone (a Boolean operand's faces, which never
// had skin) takes the skin of the input vertex nearest it. An integer attribute is rounded back, so an id that names a
// category (a region) can come out as a third id between two neighbours'; a normalised one keeps its raw scale.
import { BufferAttribute, type BufferGeometry } from "three";

/** The attributes the engine carries itself, or that are worked out again. */
const OWN = new Set(["position", "normal", "uv", "uv1", "uv2", "uv3", "skinIndex", "skinWeight"]);

/** The first channel number carried attributes use. */
export const FIRST_CARRIED = 1000;

interface Field {
  values: Float32Array;
}

export interface Carried {
  /** Channel numbers, one per two fields. */
  numbers: Uint32Array;
  /** Two numbers a vertex per channel, channel after channel. */
  values: Float32Array;
  /** Puts the attributes back on `out` from the channels the engine gave back (two numbers a vertex each). */
  restore(out: BufferGeometry, channel: (number: number) => Float32Array | undefined): void;
}

type Typed = Float32Array | Uint8Array | Uint16Array | Uint32Array | Int8Array | Int16Array | Int32Array;

export function carry(geometry: BufferGeometry): Carried | null {
  const count = geometry.getAttribute("position").count;
  const fields: Field[] = [];
  const custom: { name: string; size: number; normalized: boolean; kind: new (n: number) => Typed; first: number }[] = [];
  for (const [name, attribute] of Object.entries(geometry.attributes)) {
    if (OWN.has(name) || attribute.count !== count) continue;
    custom.push({ name, size: attribute.itemSize, normalized: attribute.normalized, kind: (attribute.array as Typed).constructor as new (n: number) => Typed, first: fields.length });
    for (let j = 0; j < attribute.itemSize; j++) {
      const values = new Float32Array(count);
      for (let i = 0; i < count; i++) values[i] = attribute.getComponent(i, j);
      fields.push({ values });
    }
  }
  const skinIndex = geometry.getAttribute("skinIndex");
  const skinWeight = geometry.getAttribute("skinWeight");
  const bones: number[] = [];
  let firstBone = fields.length;
  // The input's skinned vertices, for one that comes back with none.
  const skinned: { at: [number, number, number]; bones: [number, number][] }[] = [];
  if (skinIndex && skinWeight && skinIndex.count === count && skinWeight.count === count) {
    const weights = new Map<number, Float32Array>();
    for (let i = 0; i < count; i++) {
      for (let j = 0; j < skinIndex.itemSize; j++) {
        const w = skinWeight.getComponent(i, j);
        if (w <= 0) continue;
        const bone = skinIndex.getComponent(i, j);
        let field = weights.get(bone);
        if (!field) weights.set(bone, (field = new Float32Array(count)));
        field[i]! += w;
      }
    }
    const p = geometry.getAttribute("position");
    for (let i = 0; i < count; i++) {
      const own: [number, number][] = [];
      for (let j = 0; j < skinIndex.itemSize; j++) if (skinWeight.getComponent(i, j) > 0) own.push([skinIndex.getComponent(i, j), skinWeight.getComponent(i, j)]);
      if (own.length > 0) skinned.push({ at: [p.getX(i), p.getY(i), p.getZ(i)], bones: own });
    }
    firstBone = fields.length;
    for (const [bone, values] of [...weights].sort((a, b) => a[0] - b[0])) {
      bones.push(bone);
      fields.push({ values });
    }
  }
  if (fields.length === 0) return null;
  const channels = Math.ceil(fields.length / 2);
  const numbers = Uint32Array.from({ length: channels }, (_, k) => FIRST_CARRIED + k);
  const values = new Float32Array(channels * count * 2);
  fields.forEach((field, f) => {
    const base = Math.floor(f / 2) * count * 2 + (f % 2);
    for (let i = 0; i < count; i++) values[base + i * 2] = field.values[i]!;
  });
  return {
    numbers,
    values,
    restore(out, channel) {
      const n = out.getAttribute("position").count;
      const field = (f: number): Float32Array => {
        const uv = channel(FIRST_CARRIED + Math.floor(f / 2));
        const values = new Float32Array(n);
        if (uv) for (let i = 0; i < n; i++) values[i] = uv[i * 2 + (f % 2)]!;
        return values;
      };
      for (const c of custom) {
        const columns = Array.from({ length: c.size }, (_, j) => field(c.first + j));
        const attribute = new BufferAttribute(new c.kind(n * c.size), c.size, c.normalized);
        // setComponent scales a normalised value back to the array's range; a plain integer is rounded here.
        const whole = !c.normalized && !(attribute.array instanceof Float32Array);
        for (let i = 0; i < n; i++) for (let j = 0; j < c.size; j++) attribute.setComponent(i, j, whole ? Math.round(columns[j]![i]!) : columns[j]![i]!);
        out.setAttribute(c.name, attribute);
      }
      if (bones.length > 0) {
        const columns = bones.map((_, b) => field(firstBone + b));
        const indices = new Uint16Array(n * 4);
        const weights = new Float32Array(n * 4);
        const p = out.getAttribute("position");
        for (let i = 0; i < n; i++) {
          let strongest: (readonly [number, number])[] = bones.map((bone, b) => [bone, columns[b]![i]!] as const).filter(([, w]) => w > 0).sort((a, b) => b[1] - a[1]).slice(0, 4);
          if (strongest.length === 0 && skinned.length > 0) {
            const [x, y, z] = [p.getX(i), p.getY(i), p.getZ(i)];
            let best = skinned[0]!;
            let near = Infinity;
            for (const s of skinned) {
              const d = (s.at[0] - x) ** 2 + (s.at[1] - y) ** 2 + (s.at[2] - z) ** 2;
              if (d < near) [near, best] = [d, s];
            }
            strongest = [...best.bones].sort((a, b) => b[1] - a[1]).slice(0, 4);
          }
          const total = strongest.reduce((t, [, w]) => t + w, 0) || 1;
          strongest.forEach(([bone, w], j) => {
            indices[i * 4 + j] = bone;
            weights[i * 4 + j] = w / total;
          });
        }
        out.setAttribute("skinIndex", new BufferAttribute(indices, 4));
        out.setAttribute("skinWeight", new BufferAttribute(weights, 4));
      }
    },
  };
}
