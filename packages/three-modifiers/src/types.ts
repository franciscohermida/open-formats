// The package's data types alone, with no import: what parameters.ts and modifier-parameters.ts describe, so
// that entry type-checks without three.js, the wasm, or DOM and Node types (a Worker's tsconfig). index.ts
// re-exports the public ones.

export type Axis = "x" | "y" | "z";
export type Vec3 = [number, number, number];
/** A box as its smallest and largest corner. */
export type Extent = [Vec3, Vec3];
/** Rows for the x, y and z axes, then the move; a point as a row vector (as 3ds Max writes matrices). */
export type Matrix = [Vec3, Vec3, Vec3, Vec3];

/** How an Array's per-copy change is spread: the same for every copy, `i` times for copy `i`, or every other copy. */
export type ArraySpread = "uniform" | "incremental" | "alternate";
/** An Array's number settings, by Max's names. */
export type ArrayNumber =
  | "countX" | "countY" | "countZ" | "offsetX" | "offsetY" | "offsetZ" | "spacingX" | "spacingY" | "spacingZ"
  | "width" | "length" | "height" | "strength" | "worldRotationX" | "worldRotationY" | "worldRotationZ"
  | "radialCount" | "arrayRadius" | "startAngle" | "endAngle" | "orientation" | "rings" | "offsetRings" | "spacingRings"
  | "rows" | "offsetRows" | "spacingRows" | "splineAxialAngle" | "splinePercentAmount"
  | "scaleX" | "scaleY" | "scaleZ" | "posx" | "posy" | "posz" | "localRotationX" | "localRotationY" | "localRotationZ"
  | "seed" | "randomizationPositionX" | "randomizationPositionY" | "randomizationPositionZ"
  | "randomizationRotationX" | "randomizationRotationY" | "randomizationRotationZ"
  | "randomizationScaleX" | "randomizationScaleY" | "randomizationScaleZ" | "remove";
/** An Array's on and off settings. */
export type ArrayFlag = "center" | "useStartEndAngle" | "useSplineAxis" | "flip";

/**
 * A modifier's mod context, as 3ds Max keeps one per modifier: the frame it works in (`frame`,
 * object space into it) and the box it spreads over (`box`, in that frame; the geometry's own,
 * measured there, when null). Max fixes both when the modifier is added: centred on the selection
 * it was added over, or the object's box. `ModifierStack.modContext(index)` gives the one for a
 * modifier added at `index`; `@open-formats/max`'s `stack()` gives the file's.
 */
export interface ModContext {
  frame: Matrix;
  box: Extent | null;
}

/**
 * A modifier and its settings, in the units 3ds Max shows them (degrees for angles). A setting
 * left out takes Max's default (`modifierParameters` lists them). `extent` is the box a deformer
 * spreads over: the one Max stored when the modifier was applied, which `@open-formats/max`'s
 * `stack()` gives; the geometry's own box when left out. A deformer's `gizmo` is where its gizmo
 * sits in object space (identity by default): Bend, Twist and Taper work in that frame, `center`
 * measured there, while `extent` stays in object space, as Max does. UVW Map's `gizmo` is the
 * other way round, object space into the gizmo's.
 *
 * Bend, Twist, Taper, FFD, Mirror and XForm take a `context` ({@link ModContext}): with one they run in
 * its frame, their gizmo, centre or matrix measured there and its box as their own, and a later
 * change of selection moves nothing. Without one they work on the whole mesh about the pivot, a
 * Bend, Twist, Taper or FFD fitted again to the selection passed up on every run.
 */
export type Modifier =
  /** Bends the geometry through `angle` over its extent along `axis`, toward `direction`. */
  | { type: "bend"; angle: number; direction?: number; axis?: Axis; center?: Vec3; extent?: Extent | null; gizmo?: Matrix; context?: ModContext | null; limitEffect?: boolean; upperLimit?: number; lowerLimit?: number }
  /** Turns the geometry about `axis`, `angle` at the far end; `bias` (−100 to 100) gathers the turn toward an end. */
  | { type: "twist"; angle: number; bias?: number; axis?: Axis; center?: Vec3; extent?: Extent | null; gizmo?: Matrix; context?: ModContext | null; limitEffect?: boolean; upperLimit?: number; lowerLimit?: number }
  | { type: "wave" | "ripple"; amplitude1?: number; amplitude2?: number; wavelength?: number; phase?: number; decay?: number; center?: Vec3; extent?: Extent | null; gizmo?: Matrix; context?: ModContext | null }
  | { type: "unwrap"; channel?: number; coords?: [number, number][]; faces?: number[][]; vertices?: number[][] | null }
  /** Widens (or narrows, below 0) the geometry along `axis` by `amount`, bulging by `curve`. */
  | { type: "taper"; amount: number; curve?: number; axis?: Axis; effect?: "first" | "second" | "both"; symmetric?: boolean; center?: Vec3; extent?: Extent | null; gizmo?: Matrix; context?: ModContext | null; limitEffect?: boolean; upperLimit?: number; lowerLimit?: number }
  /** Catmull–Clark subdivision, as TurboSmooth and MeshSmooth's NURMS do it (up to 6 iterations). */
  | { type: "turbosmooth" | "meshsmooth"; iterations?: number }
  /** Cuts at the plane square to `axis` at `offset` along it, keeps the positive side (negative with `flip`), mirrors it, welds within `threshold`. */
  | { type: "symmetry"; axis?: Axis; flip?: boolean; threshold?: number; offset?: number }
  /** Gives the surface thickness: `outer` along its normals, `inner` against them, borders bridged. */
  | { type: "shell"; inner?: number; outer?: number; segments?: number }
  /**
   * Lays UVs in map `channel` (1 by default) as UVW Map does; `size` is the gizmo (width, length,
   * height), fitted to the geometry when left out; `gizmo` takes object space into the gizmo's.
   */
  | { type: "uvwmap"; mapping?: "planar" | "cylindrical" | "spherical" | "box"; size?: Vec3 | null; tileU?: number; tileV?: number; channel?: number; gizmo?: Matrix | null }
  /** Reflects across the planes through `center` square to `axis` (one or two axes), moved by `offset`; with `copy` keeps the original too. */
  | { type: "mirror"; axis?: Axis | "xy" | "yz" | "zx"; center?: Vec3; offset?: number; copy?: boolean; context?: ModContext | null }
  /** Moves every vertex `amount` along its normal. */
  | { type: "push"; amount: number }
  /**
   * Free-form deformation by a `size`³ lattice over `extent`; `points` in lattice units (0 to 1),
   * x slowest, z fastest (`restingLattice(size)` is the undeformed one). `allVertices` moves points
   * outside the lattice too.
   */
  | { type: "ffd"; size: 2 | 3 | 4; points: Vec3[]; extent?: Extent | null; allVertices?: boolean; context?: ModContext | null }
  /** Moves, turns and scales every point through `matrix`. */
  | { type: "xform"; matrix: Matrix; context?: ModContext | null }
  /** Closes every open border with a polygon. */
  | { type: "capholes" }
  /** Moves each point by noise drawn from the other two coordinates and the seed; Max's own noise function, measured. */
  | { type: "noise"; seed?: number; scale?: number; fractal?: boolean; roughness?: number; iterations?: number; strength: Vec3; center?: Vec3; gizmo?: Matrix }
  /** Every point toward a sphere about the box's middle. */
  | { type: "spherify"; percent?: number; extent?: Extent | null }
  /** Along `axis` from the pivot by `1 + stretch` (or `1 / (1 − stretch)`), across it narrowing toward the middle by Max's rule. */

  | { type: "stretch"; stretch?: number; amplify?: number; axis?: Axis; limitEffect?: boolean; from?: number; to?: number; extent?: Extent | null }
  /** Each point toward the middle of its neighbours. Close to Max's, which also keeps volume. */
  | { type: "relax"; value?: number; iterations?: number; boundary?: boolean }
  /** Sets the material id, from 1 as Max shows it, on the selected polygons or all. */
  | { type: "material"; id?: number }
  /** Turns the selected polygons round. */
  | { type: "normal"; flip?: boolean }
  /** Deals smoothing groups by angle, or sets `groups` on every polygon. */
  | { type: "smooth"; auto?: boolean; threshold?: number; groups?: number }
  /** Deletes the selected polygons, or everything. */
  | { type: "deletemesh" }
  /** Welds vertices within `threshold`. */
  | { type: "vertexweld"; threshold?: number }
  /** 3ds Max's Path Deform (object space): the mesh bent along `path`, a shape in its own space laid at the pivot, starting along `axis`; `pathNode` names the node it was picked from (the engine reads only `path`). */
  | { type: "pathdeform"; path?: SplineShape | null; pathNode?: string | null; percent?: number; stretch?: number; rotation?: number; twist?: number; axis?: Axis; flip?: boolean }
  /**
   * 3ds Max's Array (2022 on): copies on a grid, round a circle or along `referenceSpline`, a shape in the stack's space.
   * Names are Max's; `arrayType` is its Type, and `scaleMethod`, `positionMethod` and `localRotationMethod` stand for its
   * per-type Grid, Radial and Spline methods. Variation is seeded by our own sequence, not Max's.
   * `referenceSplineNode` names the node the spline was picked from (the .max reader sets it); the engine reads only
   * `referenceSpline`.
   */
  | ({ type: "array"; arrayType?: "grid" | "radial" | "spline"; distributionMethod?: "fit" | "offset"; radialAxis?: Axis; splineAxis?: Axis; splineDistributionMethod?: "evenly" | "spacing" | "fill" | "knots"; splinePercentType?: "extend" | "wrap"; scaleMethod?: ArraySpread; positionMethod?: ArraySpread; localRotationMethod?: ArraySpread; referenceSpline?: SplineShape | null; referenceSplineNode?: string | null } & { [K in ArrayNumber]?: number } & { [K in ArrayFlag]?: boolean })
  /**
   * The Chamfer modifier: edges replaced by strips, their meetings by corner patches. Acts on the edges a
   * selection from below reaches (or `edges`, vertex pairs, for "Selected Edges"), else on every edge between
   * polygons not in one plane. `mitering` as Max names it; Quad stays flat, and Tri at one segment; `depth` 0 flat, 0.5 round,
   * 1 sharp. Max's negative depth, Inset and Tri's corners past one segment are not built.
   */
  | { type: "chamfer"; amount?: number; segments?: number; mitering?: "quad" | "uniform" | "patch" | "radial" | "tri"; depth?: number; open?: boolean; setMaterial?: boolean; materialId?: number; limitEffect?: boolean; useMinAngle?: boolean; minAngle?: number; useMaxAngle?: boolean; maxAngle?: number; smooth?: boolean; smoothThreshold?: number; edges?: [number, number][] | null }
  /**
   * Smart Bevel (Max 2027): chosen edges rounded to `width`, the distance from the sharp edge to the flat cut (along each
   * face, width / sin(half the angle inside); one segment, or depth 0, is the flat cut). `depth` blends the profile from
   * straight (0) to a circular arc (0.5) to the square corner (1), as Max's; below 0 concave. Edges: by `enableMinAngle` /
   * `enableMaxAngle`, or the selection passed up (a Boolean's seam with `selectSeam`); `useUnsmoothedEdges` (on unless
   * false, Max's default) leaves edges between faces sharing a smoothing group, a cut cylinder's facets. `useSafeWidthLimit` (on unless
   * false) narrows the bevel where it would fold or cross, so it holds after a Boolean. Its corners are not Max's yet.
   */
  | { type: "smartbevel"; width?: number; segments?: number; depth?: number; enableMinAngle?: boolean; minAngle?: number; enableMaxAngle?: boolean; maxAngle?: number; useMaterialOutput?: boolean; materialID?: number; useUnsmoothedEdges?: boolean; useSafeWidthLimit?: boolean; smoothingThreshold?: number }
  /** Edit Poly: `editPoly` operations replayed in order on what is below, each selection indices on the mesh as the steps before it left it (as Max's are). */
  | { type: "editpoly"; ops: PolyEditStep[]; selection?: SubSelectionSpec | null }
  /** Poly Select: passes up a sub-object selection and changes nothing else. */
  | { type: "polyselect"; selection: SubSelectionSpec | null }
  /**
   * Boolean (3ds Max 2024 and later): each operand, another object, combined in turn with what the
   * ones before it left. The operands' meshes and places come from `ModifierStack.setOperand`;
   * only a `ModifierStack` runs it. `clean` (off unless true) tidies each result as Blender's exact Boolean does
   * before a Bevel: each input polygon's pieces joined into as few polygons as its holes allow, the bridges kept
   * short, and points on straight runs dissolved. Off by default since 0.6.22: an operand made by its own cleaned
   * Boolean was misread by the next (a mouse model), not yet explained.
   * `selectSeam` passes up the seam (the edges where the operands' surfaces meet) as an edge selection, as Max's
   * Boolean does, so a Chamfer above with no `edges` of its own chamfers the seam alone; off unless true, since it
   * changes what such a Chamfer does.
   */
  | { type: "boolean"; operands: BooleanOperand[]; clean?: boolean; selectSeam?: boolean }
  /**
   * Conform: the mesh laid onto other objects, the operands named in `targets` (set with `ModifierStack.setOperand`, or
   * `applyModifiers`' `operands`). `axis` is Max's Along Axis (the object's Z, down, or up with `axisSign`); `along` (a
   * direction in the stack's space, looking `reach` either side), `normals` and `nearest` are ours. `strength` is percent;
   * `reach` and `step` 0 for none. `offset` stands a point back along the way it came, `standOff` along the surface's
   * normal. `facing` keeps only the polygons looking back against the direction; `step` cuts finer first; `rigid` moves
   * each element whole, by how far its middle's landing moved from `before` (the same objects as they stood earlier) when
   * given, else to Offset and Stand Off from the surface.
   */
  | { type: "conform"; targets: string[]; before?: string[]; method?: "axis" | "along" | "normals" | "nearest"; axisSign?: boolean; along?: Vec3; strength?: number; offset?: number; standOff?: number; reach?: number; moveMissesToClosest?: boolean; facing?: boolean; step?: number; rigid?: boolean }
  /** On a shape: raises it into a mesh, caps where closed splines nest with holes. */
  | { type: "extrude"; amount?: number; segments?: number; capStart?: boolean; capEnd?: boolean; mapCoords?: boolean; realWorldMapSize?: boolean }
  /** On a shape: turns it about the axis through `origin` along `axis` (Y by default). */
  | { type: "lathe"; degrees?: number; segments?: number; origin?: Vec3; axis?: Vec3; capStart?: boolean; capEnd?: boolean; weldCore?: boolean; mapCoords?: boolean }
  /** On a shape: raises it through up to three levels, each a height and an outline. */
  | { type: "bevel"; startOutline?: number; height1?: number; outline1?: number; useLevel2?: boolean; height2?: number; outline2?: number; useLevel3?: boolean; height3?: number; outline3?: number; capStart?: boolean; capEnd?: boolean }
  /**
   * On a shape: carries a section along each spline. `section` is one of Max's built-in sections at the
   * size a new Sweep gives it; `sectionSize` gives it other sizes, in that shape's own settings
   * (`shapeParameters`), and `customSection` any shape in place of it.
   */
  | { type: "sweep"; section?: SweepSection; sectionSize?: Record<string, number | boolean> | null; customSection?: SplineShape | null; mirrorXZ?: boolean; mirrorXY?: boolean; xOffset?: number; yOffset?: number; angle?: number; pivot?: number; banking?: boolean; smoothSection?: boolean; smoothPath?: boolean; mapCoords?: boolean; materialIds?: boolean }
  /**
   * 3ds Max's Loft, as a modifier on its path (a shape): `shapes` at levels along it (`at` in percent, as Max measures it:
   * by segment length, linearly in t within one), each in its own space with its pivot on the path; deformations as curves
   * over the path (`at` in percent). Checked against Max 2027: 15 of 19 hand-made Lofts within 0.04; unequal shapes, Grid
   * caps and a Helix path are not Max's yet.
   */
  | { type: "loft"; shapes?: LoftShape[]; shapeSteps?: number; pathSteps?: number; optimizeShapes?: boolean; optimizePath?: boolean; adaptivePath?: boolean; contour?: boolean; banking?: boolean; constantCrossSection?: boolean; linearInterpolation?: boolean; flipNormals?: boolean; quadSides?: boolean; capStart?: boolean; capEnd?: boolean; capType?: "morph" | "grid"; smoothLength?: boolean; smoothWidth?: boolean; mapCoords?: boolean; lengthRepeat?: number; widthRepeat?: number; normalize?: boolean; materialIds?: boolean; scaleX?: LoftCurve | null; scaleY?: LoftCurve | null; twist?: LoftCurve | null; teeterX?: LoftCurve | null; teeterY?: LoftCurve | null; bevel?: LoftCurve | null }
  /** On a shape: its tubes as a mesh. */
  | { type: "renderablespline"; thickness?: number; sides?: number; angle?: number }
  /** On a shape: corners cut and rounded (`depth` 0 straight, 0.5 as a fillet). Stays a shape. */
  | { type: "splinechamfer"; amount?: number; depth?: number; useRadius?: boolean; useMinAngle?: boolean; minAngle?: number }
  /** On a shape: knots every `length` along each spline, Smooth. Stays a shape. */
  | { type: "normalizespline"; length?: number }
  /** On a shape: each closed spline joined to its mirror across a plane through the origin. Stays a shape. */
  | { type: "splinemirror"; axis?: Axis; flip?: boolean; slice?: boolean; weld?: boolean; threshold?: number }
  /** On a shape: `editSpline` operations replayed in order. Stays a shape. */
  | { type: "editspline"; ops: SplineEditStep[] };

/** Sweep's built-in sections. */
export type SweepSection = "angle" | "bar" | "channel" | "cylinder" | "halfRound" | "pipe" | "quarterRound" | "tee" | "tube" | "wideFlange" | "egg" | "ellipse";

/** A Loft's shape: its level along the path (percent of its length), the shape, and the node it was picked from (the engine reads only `shape`). */
export interface LoftShape {
  at: number;
  shape: SplineShape | null;
  node?: string | null;
}

/** A Loft deformation's curve: points in order along the path (`at` in percent), Bezier handles as [along, value] offsets. */
export type LoftCurve = { at: number; value: number; in?: [number, number]; out?: [number, number] }[];

/** A knot as a shape holds it: every kind keeps both handles as absolute points. `line` makes the segment after it straight. */
export interface SplineKnot {
  kind: "smooth" | "corner" | "bezier" | "bezierCorner";
  line?: boolean;
  point: Vec3;
  /** Worked out from the kind when left out. */
  in?: Vec3;
  out?: Vec3;
}

export interface SplineShape {
  splines: { closed: boolean; knots: SplineKnot[] }[];
  /** Points inside each curved segment. 6 by default. */
  steps?: number;
  /** No points inside a straight segment. On by default. */
  optimize?: boolean;
  /** When it renders as tubes. */
  render?: { thickness: number; sides: number; angle: number } | null;
}

/**
 * A 3ds Max shape and its settings, in Max's units, Z up (`shapeParameters` lists them): built as Max
 * builds it, the same knots in the same order.
 */
export type ShapeSettings = { type: "rectangle" | "circle" | "ellipse" | "arc" | "donut" | "ngon" | "star" | "helix" | "egg" | "wrectangle" | "channel" | "angle" | "tee" | "wideflange"; steps?: number; optimize?: boolean; [setting: string]: unknown };

/**
 * A 3ds Max primitive and its settings, in Max's units, Z up. A setting left out takes the value
 * MAXScript's constructor gives a new object (`primitiveParameters` lists them). Built as Max
 * builds it: the same vertices in the same order, UVs (when `mapCoords` is on; a Plane always has
 * them), material ids and smoothing groups. Slices and the Teapot are not built yet.
 */
export type Primitive =
  /** Centred on the pivot in X and Y and standing on it: width along X, length along Y. */
  | { type: "box"; length?: number; width?: number; height?: number; lengthSegs?: number; widthSegs?: number; heightSegs?: number; mapCoords?: boolean }
  /** Centred on the pivot, or its lowest point there with `baseToPivot`; `hemisphere` (0 to 1) cuts that much from the bottom and caps it, `chop` 0 Chop, 1 Squash. */
  | { type: "sphere"; radius?: number; segs?: number; smooth?: boolean; hemisphere?: number; chop?: 0 | 1; baseToPivot?: boolean; mapCoords?: boolean }
  /** Standing on the pivot, its axis Z. */
  | { type: "cylinder"; radius?: number; height?: number; heightSegs?: number; capSegs?: number; sides?: number; smooth?: boolean; mapCoords?: boolean }
  /** Centred on the pivot, facing +Z. */
  | { type: "plane"; length?: number; width?: number; lengthSegs?: number; widthSegs?: number }
  /** Standing on the pivot, `radius1` below and `radius2` above. */
  | { type: "cone"; radius1?: number; radius2?: number; height?: number; heightSegs?: number; capSegs?: number; sides?: number; smooth?: boolean; mapCoords?: boolean }
  /** Standing on the pivot; the larger radius runs outside. */
  | { type: "tube"; radius1?: number; radius2?: number; height?: number; heightSegs?: number; capSegs?: number; sides?: number; smooth?: boolean; mapCoords?: boolean }
  /** Centred on the pivot, in the XY plane. `rotation` and `twist` in degrees; `smooth` 0 none, 1 segments, 2 all, 3 sides, as Max numbers them. */
  | { type: "torus"; radius1?: number; radius2?: number; rotation?: number; twist?: number; segs?: number; sides?: number; smooth?: number; mapCoords?: boolean }
  /** Standing on the pivot: width along X, depth along Y. */
  | { type: "pyramid"; width?: number; depth?: number; height?: number; widthSegs?: number; depthSegs?: number; heightSegs?: number; mapCoords?: boolean }
  /** Centred on the pivot. `base` 0 tetrahedron, 1 octahedron, 2 icosahedron. */
  | { type: "geosphere"; radius?: number; segs?: number; base?: number; smooth?: boolean; mapCoords?: boolean };


/** A level of Editable Spline. */
export type SplineLevel = "vertex" | "segment" | "spline";

/** One Editable Spline operation on a stack: what `editSpline` takes. */
export interface SplineEditStep {
  op: string;
  level?: SplineLevel;
  selection?: unknown[];
  [setting: string]: unknown;
}

/**
 * One operand of a Boolean modifier, by the id `setOperand` gives its mesh. As Max 2027's: `insert` leaves the base less
 * the operand and the operand whole beside it; `split` the base less the operand and their overlap; `merge` those and
 * the operand less the base. Each piece closed, sharing no points (since 0.9.0).
 */
export interface BooleanOperand {
  id: string;
  op: "union" | "subtract" | "intersect" | "attach" | "merge" | "insert" | "split";
}

/**
 * A sub-object selection as an Editable Poly, an Edit Poly or a Poly Select holds it: one list per
 * kind, and the level it was left at choosing which passes up the stack (border takes whole
 * borders from `edge`, element whole elements from `polygon`). `level: null` is object level:
 * nothing passes, and the modifiers above act on everything. Edges count in `polyEdges`' numbering
 * on the mesh as it reaches the source.
 */
export interface SubSelectionSpec {
  level: PolyLevel | null;
  vertex?: number[];
  edge?: number[];
  polygon?: number[];
  /** Soft Selection: weights fall from 1 to 0 over `falloff` by Max's AffectRegion curve; with `edgeDistance`, along at most that many edges. */
  soft?: { falloff: number; pinch: number; bubble: number; edgeDistance?: number | null } | null;
}

/** One Edit Poly operation on a stack: what `editPoly` takes, with its settings beside `op` or under `settings`. */
export interface PolyEditStep {
  op: string;
  level: PolyLevel;
  selection: number[];
  settings?: Record<string, unknown>;
  [setting: string]: unknown;
}

/** A sub-object level of Editable Poly. Border selects edges and Element polygons. */
export type PolyLevel = "vertex" | "edge" | "border" | "polygon" | "element";
