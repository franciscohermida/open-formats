# open-formats

Read, edit and write the files of proprietary creative software without that software: Photoshop
(`.psd`, `.psb`), Illustrator (`.ai`), 3ds Max (`.max`) and PDF vector art. Also 3ds Max's modelling
modifiers for any three.js geometry, and a procedural geometry core.

Each format is a Rust crate with no I/O of its own, so the same code runs natively, in the browser
and on a server, through WebAssembly and a TypeScript package. The readers are checked against files the
applications wrote; those files are other people's work, so they and the tests that read them are
kept outside this repository.

## Status

| Format | Crate | State |
| --- | --- | --- |
| Photoshop PSD/PSB, plus ABR, ACO, ASE, ATN, GRD, PAT | [`open-formats-psd`](crates/psd) | Lossless read and write; started from [PhotoCraft](https://github.com/storytold/photocraft)'s reader and kept in step with its successor in [craft-libs](https://github.com/storytold/craft-libs). Text layers read, and their words replaced so Photoshop opens them |
| 3ds Max `.max` | [`open-formats-max`](crates/max) | Nodes and transforms; Editable Poly and Mesh with material ids, smoothing groups and Max's triangulation; primitives' parameters; common modifiers evaluated; Physical, V-Ray and Multi/Sub-Object materials with their maps; lights and cameras |
| Polygon meshes and modifiers | [`open-formats-geometry`](crates/geometry) | The format-independent mesh and Max's modifiers (Chamfer, Smart Bevel, Booleans, Shell, TurboSmooth, Loft and more), used by the `.max` reader and by `packages/three-modifiers` |
| Illustrator `.ai` | [`open-formats-ai`](crates/ai) | Illustrator's own data: layers, groups, clip groups, paths, colours, opacity, names, text frames with their words, artboards. The PDF part is drawn with hayro |
| PDF vector art | [`open-formats-pdf`](crates/pdf) | Every path a page paints with its optional-content layers, colours (spot colours by name), widths and dashes; packaging dielines read as pieces and folds |

## Packages

| Path | What |
| --- | --- |
| `packages/max` | The `.max` reader: WebAssembly build and TypeScript types |
| `packages/three` | `MAXLoader`: `.max` files into a three.js scene |
| `packages/three-modifiers` | 3ds Max's modifiers for any three.js geometry |
| `packages/psd` | The PSD reader: layers, text, text and smart-object replacement, flattening |
| `packages/ai` | The `.ai` reader, with SVG drawings of the artwork |
| `packages/pdf` | The PDF vector-art reader and dieline pieces |
| `packages/geo` | The procedural geometry core: points, vertices, primitives and detail with named attributes; fields; volumes; operators |
| `packages/shading` | Shading functions over three.js's TSL, each described as data; seeded tiling noise the same in TypeScript, TSL and Rust |

Nothing is published to npm or crates.io yet.

## Development

```sh
pnpm install
cargo test --workspace
pnpm --filter @open-formats/max build   # a package's WebAssembly (needs wasm32-unknown-unknown and wasm-bindgen-cli)
```

## License

The project's own code is under MIT or Apache-2.0, at your option. The code that came from elsewhere
keeps its own licence: `crates/manifold` is Apache-2.0 only and `crates/polystrata` MIT only, so a build
that includes them (the `.max` reader and `packages/three-modifiers`) is under those as well. See
[NOTICE](NOTICE).

Adobe, Photoshop and Illustrator are trademarks of Adobe. Autodesk and 3ds Max are trademarks of
Autodesk. open-formats is not affiliated with or endorsed by either.
