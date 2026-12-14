// Faster kernels, installed from outside: geo is plain TypeScript and loads no WebAssembly of its own, so a caller that
// has the engine (@open-formats/three-modifiers' wasm, `crates/geometry/src/sdf.rs`) hands it over once with
// `useKernels`, and `trianglesField`, `signByFlood`, `shapesFields` and `surfaceNets` run there from then on, giving
// the same fields and surfaces (to a float's last bit where `exp`, `ln` and square roots round differently). `useKernels(null)` goes back to TypeScript.
// Shapes made by this package's constructors carry their `spec`; a shape written by hand has none, and a call with one
// stays in TypeScript.

/** What the engine's WebAssembly offers (three-modifiers' `fieldKernels()`), as geo uses it. */
export interface FieldKernels {
  SdfField: new (voxel: number, background: number, keys: Int32Array, values: Float32Array) => KernelField;
  SdfFields: new () => KernelFields;
  sdfShapesFields(records: Float64Array, values: Float64Array, channels: number, voxel: number, band: number, smooth: number, clip: Float64Array): KernelFields;
  sdfSurfaceNets(field: KernelField, iso: number, normals: boolean, samples: KernelFields): KernelSurface;
  sdfTrianglesField(tris: Float64Array, voxel: number, band: number, clip: Float64Array): KernelField;
  /** Mesh simplification (`simplifyGeometry`); without it that operator is unavailable. */
  simplifyArrays?: KernelSimplify;
}
export interface KernelField {
  readonly voxel: number;
  readonly background: number;
  /** How many blocks, without a copy (three-modifiers 0.6.8 on; else counted from `keys`). */
  readonly blockCount?: number;
  keys(): Int32Array;
  values(): Float32Array;
  signByFlood(iso: number, bounds: Float64Array, air: Float64Array): Uint32Array;
  free(): void;
}
export interface KernelFields {
  readonly length: number;
  push(voxel: number, background: number, keys: Int32Array, values: Float32Array): void;
  /** Adds a copy of a field already in the kernel, made there, not through JavaScript (three-modifiers 0.6.7 on). */
  pushField?(field: KernelField): void;
  take(i: number): KernelField | undefined;
  free(): void;
}
export interface KernelSurface {
  readonly positions: Float32Array;
  readonly indices: Uint32Array;
  readonly normals: Float32Array;
  sample(i: number): Float32Array;
  free(): void;
}

let installed: FieldKernels | null = null;

/** Runs `trianglesField`, `signByFlood`, `shapesFields` and `surfaceNets` on these kernels from now on (null: TypeScript again). */
export function useKernels(k: FieldKernels | null): void {
  installed = k;
}

/** The kernels in use, if any. */
export function kernels(): FieldKernels | null {
  return installed;
}

/** The engine's mesh simplification on plain arrays (three-modifiers' `simplifyArrays`), as `simplifyGeometry` uses it. */
export interface KernelSimplify {
  (
    mesh: { positions: Float32Array; indices: Uint32Array; normals?: Float32Array; attrs?: Record<string, { size: number; data: ArrayLike<number> }>; groups?: Uint32Array },
    options: { ratio?: number; triangles?: number; error?: number; lockBorder?: boolean; weights?: Record<string, number> },
  ): {
    positions: Float32Array;
    indices: Uint32Array;
    normals?: Float32Array;
    attrs?: Record<string, { size: number; data: ArrayLike<number> }>;
    groups?: Uint32Array;
    error: number;
    /** Each vertex left, which input vertex it is. */
    vertexOf: Uint32Array;
    /** Each triangle left, which input triangle it was. */
    triangleOf: Uint32Array;
  };
}
