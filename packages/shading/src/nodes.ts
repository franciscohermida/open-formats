// What every function takes: a node, or a plain number (or numbers) made a constant. One place turns them into nodes,
// so a function never guesses a type.

import { float, int, uint, vec2, vec3 } from "three/tsl";
import type { Node } from "three/webgpu";

type Scalar = Node<"float"> | Node<"int"> | Node<"uint">;
export type FloatIn = number | Scalar;
export type IntIn = number | Scalar;
export type Vec2In = readonly [number, number] | Node<"vec2">;
export type Vec3In = readonly [number, number, number] | Node<"vec3">;

const isNode = <T>(x: T): x is Extract<T, Node> => typeof x === "object" && x !== null && (x as { isNode?: boolean }).isNode === true;

export const asFloat = (x: FloatIn): Node<"float"> => (isNode(x) ? float(x) : float(x));
export const asInt = (x: IntIn): Node<"int"> => (isNode(x) ? int(x) : int(Math.round(x)));
/**
 * A u32 (a seed): a whole number, taken modulo 2³² as the reference's `>>> 0` takes it. A fraction is refused: the GPU
 * would round it and the reference truncate it, and they would draw different patterns.
 */
export const asUint = (x: IntIn): Node<"uint"> => {
  if (isNode(x)) return uint(x);
  if (!Number.isInteger(x)) throw new Error(`a seed is a whole number, not ${x}`);
  return uint(x >>> 0);
};
export const asVec2 = (x: Vec2In): Node<"vec2"> => (isNode(x) ? vec2(x) : vec2(x[0], x[1]));
export const asVec3 = (x: Vec3In): Node<"vec3"> => (isNode(x) ? vec3(x) : vec3(x[0], x[1], x[2]));
