// Operators on the core's `Geometry`, one module a family, each built through `Rebuild` so every
// attribute follows the model's interpolation rules, each checked against its `Mesh` twin in mesh.ts and by the
// interpolation contract. This file gathers them; matrix.ts and rebuild.ts's helpers stay
// internal.

export { Rebuild } from "./rebuild.ts";
export * from "./edit.ts";
export * from "./connectivity.ts";
export * from "./points.ts";
export * from "./copies.ts";
export * from "./attributes.ts";
export * from "./generators.ts";
