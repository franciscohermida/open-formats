# @open-formats/geo

Geometry operators for procedural generators, after the model Houdini's SOPs and Blender's geometry nodes share:
geometry that carries named attributes, and operators that each do one thing to it and keep every attribute on the
way. Plain TypeScript on typed arrays, no dependencies, no three.js, no DOM: it runs in a page, a worker, Node, a
Worker on the server the same. A thin adapter turns its meshes into three.js geometry.

Built for a generator of organic growth in a game (spreading over surfaces, branching, a film), and kept general on
purpose: that generator is one made of these operators, not the reason they exist.

## What is in it

| Module | Operators | Houdini / Blender, roughly |
| --- | --- | --- |
| `field.ts` | `SparseField`: a narrow-band voxel grid stored in 8³ blocks, sampled trilinearly, with its gradient. `trianglesField` (unsigned distance to triangles), `signByFlood` (inside and outside by flooding the air), `shapesFields` (signed distance to spheres, ellipsoids, tapered and flattened capsules and discs, unioned hard or smoothly, with **channels**: values each shape carries, blended by the same weights), `settle` (a point moved to a given distance from the surface) | VDB from Polygons, VDB Combine, VDB from Particles; attribute volumes; Ray / Peak to a surface |
| `surface.ts` | `surfaceNets`: a field's surface as a mesh (one vertex a cell, no stair steps, normals from the field, channels read onto the vertices as attributes) | Convert VDB; Volume to Mesh |
| `mesh.ts` | Meshes with named attributes; `splitSeam` (a UV seam split where a coordinate going round wraps); `graphOf` (the vertex graph), `widen` (its second ring: paths that head any way), `components`, `dropSmallPieces`, `filterTriangles`, `clipBy` (cut along an attribute's contour), `computeNormals`, `smooth` (Taubin), `mergeMeshes` | Connectivity, Delete Small Parts, Clip by attribute, Smooth, Merge |
| `graph.ts` | `shortestPaths` (Dijkstra from many sources, with a cost per vertex: geodesic distance, nearest source), `trace`, `growNetwork` (a branching network grown from roots to targets, each branch joining what has grown where cheapest: trunks and late forks), `flowOf` (tips beyond each point: thickness by the pipe model), `chainsOf` (the network as runs between forks) | Find Shortest Path; Geodesic distance; Space colonization, but by least cost |
| `scatter.ts` | `PointGrid` (neighbours of a point), `poissonPick` (points no closer than a spacing, likelier ones first) | Scatter (relaxed), Points from Volume |
| `curve.ts` | `chaikin`, `relax`, `resample`, `curveLength`, `tube` (a swept circle with parallel-transport frames, radius per point) | Resample, Smooth, Sweep / PolyWire |
| `noise.ts`, `random.ts` | Seeded gradient noise, fractal and ridged sums, `curl2` (a 2D flow from it that neither gathers nor spreads); repeatable hashes and streams | Attribute Noise |
| `geometry.ts`, `convert.ts`, `three.ts`, `engine.ts` | The procedural core's `Geometry`: points, vertices, primitives (polygon, polyline, volume, packed) and detail with named attributes, copy-on-write (`derive`, `write`); Blender's components as views (`componentPrimitives`, `componentPoints`); the edge table in its fixed order (`edgesOf`); what is worked out from a topology kept beside it (`keptOf`); groups and patterns (`group`, `select`); the interpolation and promotion rules (`blend`, `blendSkin`, `promote`); `problems`; and `geometryFromMesh` / `meshFromGeometry` to and from the `Mesh` below, which splits points at vertex-attribute seams; `geometryFromThree` / `threeFromGeometry` to and from three.js's `BufferGeometry` (shaped like one, three not imported); `geometryFromEngine` / `engineFromGeometry` to and from the engine's mesh bytes (`PolyMesh.toBytes()`, `fromBytes()`), material ids, smoothing, Max's triangulation and edge numbering included | Houdini's geometry detail; Blender's geometry set and components |
| `operators.ts` (gathering `rebuild.ts`, `edit.ts`, `connectivity.ts`, `points.ts`, `copies.ts`, `attributes.ts`, `generators.ts`; `matrix.ts` internal) | The first operators on `Geometry`, all built through `Rebuild` (each new element names its sources and weights, and every attribute is filled by the model's interpolation rules): `keepPrimitives` (Blast), `clip` (`clipBy` on n-gons and polylines, crossings shared, seams kept), `merge` (attributes unioned, string tables joined), `transform` (attributes follow their meaning; a mirror reverses the winding), `pointNeighbours` and `neighbourRings` (kept per topology), `pieces`, `dropSmallParts`, `withNormals` (by area on points; on vertices by smoothing groups, as the engine shades, or by angle), `smoothPoints` (Taubin), `scatterPoints` (by area, Poisson-thinned, the surface's point and vertex attributes blended onto each point), `attributeNoise`, `attributeRandomize`, `displace`, `copyToPoints` (every copy written into one geometry, attributes following their meaning, or with `pack` one packed primitive per point; turned as Houdini turns copies: `rotation` first, else `normal` with `up`, else the normal alone; a scale of one number or three), the generators `phyllotaxis` and `growVines`, `realize` and `instancesOf` (packed primitives made into copies, or listed for an instanced draw), and the housekeeping `promoteAttribute`, `renameAttribute`, `setMeaning` (Houdini's type info: what a transform does to an attribute), `deleteAttributes` (by pattern) and `groupBy` (by pattern, range or comparison, combined with a group already there) and `pointsToSurface` (spheres melted into one skin, the points' attributes carried onto it) | Houdini's Blast, Clip, Merge, Transform; Blender's Delete Geometry, Join Geometry, Transform Geometry |
| `growth.ts` | Growth over surfaces as operators on `Geometry`: `surfaceFromTriangles` (one closed skin over any meshes, with `normal` and `crease`), `geodesicDistance` (multi-source, over the second ring: `distance`, `nearest`), `pickPoints` (Poisson-disk picks as a group), `growNetworkOn` (a branching network as polylines over the surface's points, with `parent`, `along`, `flow`, `beyond`; a `prefix` for a second one), `networkRadius` (the pipe model), `curvesToSurface` (capsules along curves and spheres at points melted into one skin, attributes carried); and in `three.ts`, `simplifyGeometry` (the engine's QEM, through the kernels) | Houdini's VDB from Polygons and Convert VDB, Find Shortest Path, Scatter, PolyWire into a VDB, PolyReduce; Blender's Mesh to Volume and Volume to Mesh, Shortest Edge Paths, Decimate |
| `strands.ts`, `bvh.ts` | Grown curves drawn as operators: `growthMask` (growth at a moment: curves cut at the front, radius thinned toward it), `sweep` (a profile swept along curves, pressed to the surface by an up attribute: round back, thread, or your own), `beadCurves` (beads swelling in a strand's own width, `profile` round or soft), `veinCurves` and `veinWeb` (veins over strands' backs, and a skin's web of fine veins); `TriangleBVH` (binned-SAH bounding volumes: nearest hit and line of sight; 20,000 rays in 15 ms over 20,480 triangles), `bvhOf` (a tree kept per topology and positions), `visibleFrom` (the points seen from a place, as a group) and `projectOntoSurface` (points cast along a direction onto the first real face the ray meets and set off it, with that face's normal, no further than `maxMove`: placing on a world's faces what a coarse field can't, such as a panel 2.4 cm in front of a wall) | Houdini's Sweep, Ray, intersect(); Blender's Curve to Mesh with a profile, Raycast |
| `film.ts` | A film laid on a world's own triangles, as a game lays a decal (a stain, moss, a scorch, a spore film): `filmOnSurface(world, sources, options)` from points with `reach`, `core` and `age` (each a disc; the value at a point is the most of reach − distance + noise and core − distance), the triangles split across their longest edge only where it can reach, each piece kept on its side (the winding's, the other, or where a guide geometry's attribute is finite), lifted and cut along its line; point attributes `normal`, `age` and `edge`. `filmOnTriangles` is the same on a triangle soup with code for the noise and the side (since 0.3.7 each point's value is its true one, found in a tree of the sources, so the outline is no longer notched where a big source's reach passed between corners) | Houdini's Labs decal projection and Attribute from Volume into Clip; Blender's Shrinkwrap decal |
| `fields.ts` | Fields as data: `evaluateField` (an expression over attributes, the element's number, noise, random and volumes, per element of a domain), `storeField` (kept as an attribute, anonymous unless named), `dropAnonymous`; `clip` and `groupBy` take one | Blender's fields and Store Named Attribute; Houdini's Attribute Wrangle for one expression |
| `measure.ts`, `topology.ts`, `curveops.ts` | The catalogue's gaps, with Polygonjs's operators as the checklist: `measure` (area, perimeter, mean curvature), `attributeBlur`, `pieceAttribute` (one value per piece), `fuse` (weld by distance), `facet` (points of its own per face), `convexHull` (Quickhull), `packPieces` (a packed instance per piece), `resampleCurves`, `carveCurves` | Houdini's Measure, Attribute Blur, Fuse, Facet, Convex Hull, Pack, Resample, Carve; Blender's Face Area, Blur Attribute, Merge by Distance, Split Edges, Convex Hull, Split to Instances, Resample Curve, Trim Curve |
| `walk.ts`, `volumes.ts` | Fields on wires (a geometry's `volumes`) and the operators that read them: `fanSeeds` and `walkSurface` (curves walked a step at a time over a field's surface, turning and forking), `settlePoints` (onto the surface, with a sideways jitter), `projectOntoVolume` (dropped along a direction until inside), `volumeOcclusion` (distance-field occlusion), `sampleVolume`, and `attributeTransfer` (nearest points, k blended, optionally found through a field) | Houdini's Volume Sample, Ray onto a volume, Attribute Transfer, a VEX surface walk; Blender's Sample Grid, Sample Nearest |
| `plane.ts` (`@open-formats/geo/plane`, not in the index: its names are 2D) | Geometry in the plane, one place for it before an app writes its own: `V2` vectors (`sub`, `dot`, `cross`, `perp`…), `nearestOnSegment`, `toSegment`, `segmentCrossing`, `area2`, `inside`, arcs from a bulge (`arcOf`, `arcBetween`), `welder` (points within a distance made one), `facesOf` (the faces a set of segments encloses), `faceMap` (those faces with their islands as holes), `planarGraph` (the segments as a graph, crossings the vertices, for `growNetwork` to grow along curves) and `flattenBezier`. The PDF die reader is built on it | Planar map, PolyExpand2D's groundwork |
| `ruffle.ts` | `ruffle`: a membrane from a pinned root curve to an edge that grows longer than it, buckled into rounded, uneven loops (a frill, a nudibranch's mantle, a lettuce leaf's edge), with `depth` and `along` on its vertices | Differential growth on a strip |

Mesh decimation (QEM) runs in the engine: `simplifyGeometry` here hands it to `@open-formats/three-modifiers`'
`simplifyArrays` through the kernels (`useKernels(fieldKernels())`), keeping every attribute.
Max's modifiers (bend, FFD, booleans, conform, shell, sweep) are there too.

## The rules it keeps

- **Pure.** The same inputs give the same output; randomness only from a seed (`random.ts`). Nothing reads a clock,
  the DOM, the network or a global.
- **Typed arrays at the core.** A mesh is `positions`, `indices`, `normals` and `attrs` (name to `{ size, data }`), so
  it crosses to a worker or to WebAssembly without copying object graphs.
- **Attributes ride along.** Every operator that makes or moves vertices interpolates every attribute onto them.
- **Coordinates are the caller's.** Metres; the library doesn't care which way is up.

## Where it could go

This package is the TypeScript side of open-formats' procedural geometry core : the
reference that Rust ports in `crates/geometry` (beside `simplify` and `conform`) are checked against, kernel by
kernel, with this API kept. A node graph in an editor is a view over these operators, not a second engine.

## Faster kernels in Rust

`trianglesField`, `signByFlood`, `shapesFields` and `surfaceNets` have Rust twins (`crates/geometry/src/sdf.rs`), shipped
in `@open-formats/three-modifiers`' WebAssembly. Hand them over once and the same calls run there:

```ts
import { useKernels } from "@open-formats/geo";
import { fieldKernels, loadModifiers } from "@open-formats/three-modifiers";
await loadModifiers();
useKernels(fieldKernels()); // useKernels(null) goes back to TypeScript
```

**Graphs are kept per topology** (2026-11-15: growing a network through the operators had taken three times as long as the same growth
written by hand). `pointNeighbours`, `neighbourRings` (the second ring that shortest paths take) and `edgesOf` are
built once for a topology and handed back to every operator over it: a derived geometry shares its topology arrays
until it writes them, so two `geodesicDistance`s over one skin (a growth's, and a film's reach) and `growNetworkOn` down one chain read one
graph. `bvhOf` keeps a triangle tree the same way, per topology and positions, which `visibleFrom` uses for a world
geometry. The arrays are the key (`keptOf`, a WeakMap), so nothing outlives the geometries; an array written in place
has what was kept from it forgotten when `writeTopology`, or `write` on an attribute already owned, is called: code that
holds an array from `write` and goes on writing it after asking for a kept result calls `write` again first (every geo
operator writes before it asks), and `forgetKept(g)` lets go of everything kept for a geometry now. Several geometries
sharing one array but not the rest (a skin and a copy with a curve added) each keep theirs. What comes back is
shared: read it, never write it. On an 83,000-point skin: the first geodesic distance down a chain 92 ms before, 49 now; a second 78 before, 3 now;
`growNetworkOn` 227 ms before, 107 with its graph kept (the rest is the network's own searches);
the point graph is built by counting, 61 ms before and 12 now.

**A field a kernel made stays in the kernel** (2026-11-15) until JavaScript reads or writes it (`sample`, `get`,
`blocks`): the kernels then take it as it is, so `shapesFields` into `surfaceNets` (and the channels it samples) copies
nothing through JavaScript, where it had copied each field out once whole, once block by block and again whole to hand
it back (a generator ran out of memory there in a busy tab). On a generated body (0.85 cm voxels, five channels, all
sampled) JavaScript's array buffers peaked at 34 MB over the cook before and 4 MB after, the same surface. The first
read copies the blocks out once, as views into one buffer, and frees the kernel's; a copy that fails says how many
blocks and megabytes. `field.resident` says which it is. Sampled fields go in through `SdfFields.pushField`
(three-modifiers 0.6.7 on); with an older one they are copied in as before.

**Freeing a field** (2026-11-16, 0.3.3): a kernel's field is freed when JavaScript collects the `SparseField` holding
it (wasm-bindgen registers a finalizer), but collection follows JavaScript's own heap, which these small wrappers hardly
touch, so a tab that cooks again and again can fill WebAssembly's memory first (an editor's tab: "Array buffer
allocation failed" after a dozen rebuilds; WebAssembly's memory never shrinks, though what is freed is used again).
`field.free()` frees it now; geo frees the fields its own operators make and drop (0.3.4), and a cache that drops a geometry frees its `volumes` that nothing still in use holds
(derived geometries share them). Reading a freed field throws. `field.byteLength` (and `blockCount`) count it wherever
it is, nothing copied out (three-modifiers 0.6.8's `blockCount`; with an older one the keys are copied, three numbers a
block). Twenty fields of 4.7 MB made and freed leave WebAssembly's memory where it was.

They give the same fields and surfaces as the TypeScript, value for value: on the benchmark below every stored distance,
channel, vertex, triangle, normal and sampled attribute matched exactly. A shape written by hand (no `spec`) keeps its
call in TypeScript. Measured on a growth case: a furnished room of 1,236 triangles at 5 cm (its growth surface) and 3,000 melted capsules at 1 cm with two
channels (its body). Node 26, best of five, 2026-11-15:

| Kernel | TypeScript | Rust (wasm) |
| --- | --- | --- |
| `trianglesField`, 5 cm, band 4 | 102 ms | 30 ms |
| `signByFlood` (after the field) | 13 ms | 8 ms |
| `surfaceNets`, growth surface (117,280 vertices) | 105 ms | 29 ms |
| `shapesFields`, smooth, two channels | 500 ms | 235 ms |
| `surfaceNets`, body, two attributes sampled (323,039 vertices) | 361 ms | 125 ms |
| The two together | 1,081 ms | 427 ms |

`shapesFields`' smooth union is held back by `exp` per point, which WebAssembly computes in software; the blocks also
cross between JavaScript and WebAssembly at each call (copied), which is in the times above.

## Where it came from

Written inside a game first, and moved here on 2026-11-15 when open-formats became the home of the procedural core.
A project takes it as a build (`open-formats-geo-<version>.tgz`, made by `node release.ts --to <folder>`), as it takes
`@open-formats/three-modifiers`.
