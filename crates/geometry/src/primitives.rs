//! 3ds Max's parametric objects built the way Max builds them: the same vertices in the same
//! order, polygons, UVs, material ids and smoothing groups. The `.max` reader builds a Box it reads
//! from its parameters with these, and `packages/three-modifiers` builds new ones, so an object
//! made in the browser and the same object read from a file are one mesh. Each is checked against Max's own mesh.

use crate::{MapChannel, Mesh};

/// A primitive's settings, as Max's Create panel has them. Lengths are in scene units.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Primitive {
    /// Centred on the pivot in X and Y and standing on it: width along X, length along Y.
    Box { length: f32, width: f32, height: f32, length_segs: usize, width_segs: usize, height_segs: usize, map_coords: bool },
    /// Centred on the pivot, or standing on it with `base_to_pivot` (Max's Base To Pivot: the lowest point there).
    /// `hemisphere` cuts it that far up from the bottom, chopped or (with `squash`) squashed. Slice is not applied yet.
    Sphere { radius: f32, segs: usize, smooth: bool, map_coords: bool, hemisphere: f32, squash: bool, base_to_pivot: bool },
    /// Standing on the pivot. Slice is not applied yet.
    Cylinder { radius: f32, height: f32, height_segs: usize, cap_segs: usize, sides: usize, smooth: bool, map_coords: bool },
    /// Centred on the pivot, facing +Z. Its UVs are always built.
    Plane { length: f32, width: f32, length_segs: usize, width_segs: usize },
    /// Standing on the pivot, `radius1` below and `radius2` above. Slice is not applied yet.
    Cone { radius1: f32, radius2: f32, height: f32, height_segs: usize, cap_segs: usize, sides: usize, smooth: bool, map_coords: bool },
    /// Standing on the pivot. Slice is not applied yet.
    Tube { radius1: f32, radius2: f32, height: f32, height_segs: usize, cap_segs: usize, sides: usize, smooth: bool, map_coords: bool },
    /// Centred on the pivot, in the XY plane; rotation and twist in degrees. Slice is not applied yet.
    Torus { radius1: f32, radius2: f32, rotation: f32, twist: f32, segs: usize, sides: usize, smooth: u8, map_coords: bool },
    /// Standing on the pivot: width along X, depth along Y.
    Pyramid { width: f32, depth: f32, height: f32, width_segs: usize, depth_segs: usize, height_segs: usize, map_coords: bool },
    /// Centred on the pivot; `base` 0 tetrahedron, 1 octahedron, 2 icosahedron. Hemisphere is not applied yet.
    GeoSphere { radius: f32, segs: usize, base: u8, smooth: bool, map_coords: bool },
}

impl Primitive {
    /// Max's class name for it.
    pub fn class(&self) -> &'static str {
        match self {
            Primitive::Box { .. } => "Box",
            Primitive::Sphere { .. } => "Sphere",
            Primitive::Cylinder { .. } => "Cylinder",
            Primitive::Plane { .. } => "Plane",
            Primitive::Cone { .. } => "Cone",
            Primitive::Tube { .. } => "Tube",
            Primitive::Torus { .. } => "Torus",
            Primitive::Pyramid { .. } => "Pyramid",
            Primitive::GeoSphere { .. } => "GeoSphere",
        }
    }

    /// The mesh's edges as Max numbers them, which Edit Poly's edge selections count: Max adds
    /// each polygon's edges it has not seen yet, polygon by polygon, in an order of corners that
    /// comes from the triangles it builds the object from (primitives-2027, edge for edge).
    ///
    /// - Box and Sphere: corner to corner round each polygon ([`crate::poly::walk_edges`]).
    /// - Plane: each quad's first corner to its second, fourth to first, third to fourth, second
    ///   to third.
    /// - Cylinder: the bottom cap from its second-last corner backwards, then its last; each side
    ///   quad third to fourth, fourth to first, first to second, second to third; the top cap adds
    ///   none.
    pub fn edges(&self, polygons: &[Vec<u32>]) -> Vec<[u32; 2]> {
        let quad = |order: [(usize, usize); 4]| {
            move |_: usize, p: &[u32]| if p.len() == 4 { order.to_vec() } else { (0..p.len()).map(|k| (k, (k + 1) % p.len())).collect() }
        };
        match self {
            Primitive::Plane { .. } => numbered(polygons, quad([(0, 1), (3, 0), (2, 3), (1, 2)])),
            // Rings of quads, third to fourth, fourth to first, first to second, second to third.
            Primitive::Tube { .. } | Primitive::Torus { .. } | Primitive::Cylinder { .. } | Primitive::Cone { .. } if !one_polygon_caps(self) => {
                numbered(polygons, quad([(2, 3), (3, 0), (0, 1), (1, 2)]))
            }
            Primitive::Cylinder { .. } | Primitive::Cone { .. } => {
                let side = quad([(2, 3), (3, 0), (0, 1), (1, 2)]);
                numbered(polygons, move |f, p| {
                    let n = p.len();
                    if f == 0 { (0..n).map(|s| ((2 * n - 2 - s) % n, (2 * n - 1 - s) % n)).collect() } else { side(f, p) }
                })
            }
            _ => crate::poly::walk_edges(polygons),
        }
    }

    /// The mesh, its segment counts held to Max's spinner limits. Vertices are welded, as Max's
    /// are.
    pub fn build(&self) -> Mesh {
        // What each polygon is, for the shapes whose ids and groups go by part.
        let mut parts: Vec<u8> = Vec::new();
        let (positions, polygons, uvs) = match *self {
            Primitive::Box { length, width, height, length_segs, width_segs, height_segs, map_coords } => {
                let (p, f, map) = make_box(width, length, height, [width_segs.clamp(1, 200), length_segs.clamp(1, 200), height_segs.clamp(1, 200)]);
                (p, f, map_coords.then_some(map))
            }
            Primitive::Sphere { radius, segs, map_coords, hemisphere, squash, base_to_pivot, .. } => {
                let segs = segs.clamp(4, 400);
                let (mut p, f, map) = if hemisphere > 0.0 {
                    let (p, f, map, cap) = make_hemisphere(radius, segs, hemisphere, squash);
                    // What each polygon is: 1 the surface, 0 the cap.
                    parts = (0..f.len()).map(|k| u8::from(k < cap)).collect();
                    (p, f, map)
                } else {
                    make_sphere(radius, segs)
                };
                if base_to_pivot {
                    let low = p.iter().map(|q| q[2]).fold(f32::MAX, f32::min);
                    p.iter_mut().for_each(|q| q[2] -= low);
                }
                (p, f, map_coords.then_some(map))
            }
            Primitive::Cylinder { radius, height, height_segs, cap_segs, sides, map_coords, .. } if cap_segs <= 1 => {
                let (p, f, map) = make_cylinder(radius, height, height_segs.clamp(1, 200), sides.clamp(3, 400));
                let n = f.len();
                parts = (0..n)
                    .map(|k| {
                        if k == 0 {
                            0
                        } else if k == n - 1 {
                            2
                        } else {
                            1
                        }
                    })
                    .collect();
                (p, f, map_coords.then_some(map))
            }
            Primitive::Cylinder { radius, height, height_segs, cap_segs, sides, map_coords, .. } => {
                let (p, f, k) = make_cone(radius, radius, height, height_segs.clamp(1, 200), cap_segs, sides.clamp(3, 400));
                let map = map_coords.then(|| cone_map(&f, &k, cap_segs, height_segs.clamp(1, 200), sides.clamp(3, 400)));
                parts = k;
                (p, f, map)
            }
            Primitive::Plane { length, width, length_segs, width_segs } => {
                let (p, f, map) = make_plane(width, length, width_segs.clamp(1, 1000), length_segs.clamp(1, 1000));
                (p, f, Some(map))
            }
            Primitive::Cone { radius1, radius2, height, height_segs, cap_segs, sides, map_coords, .. } => {
                let (p, f, k) = make_cone(radius1, radius2, height, height_segs.clamp(1, 200), cap_segs.max(1), sides.clamp(3, 400));
                let map = map_coords.then(|| {
                    let mut map = cone_map(&f, &k, cap_segs.max(1), height_segs.clamp(1, 200), sides.clamp(3, 400));
                    // Where a radius is 0 the ring is one point, and its corners all sit at u 0.5 (ConeDefault).
                    for uv in &mut map.coords {
                        if (radius2 == 0.0 && uv[1] >= 1.0) || (radius1 == 0.0 && uv[1] <= 0.0) {
                            uv[0] = 0.5;
                        }
                    }
                    map
                });
                parts = k;
                (p, f, map)
            }
            Primitive::Tube { radius1, radius2, height, height_segs, cap_segs, sides, map_coords, .. } => {
                let (p, f, k) = make_tube(radius1, radius2, height, height_segs.clamp(1, 200), cap_segs.clamp(1, 100), sides.clamp(3, 400));
                let across = 2 * (height_segs.clamp(1, 200) + cap_segs.clamp(1, 100));
                parts = k;
                (p, f, map_coords.then(|| ring_map(sides.clamp(3, 400), across)))
            }
            Primitive::Torus { radius1, radius2, rotation, twist, segs, sides, map_coords, .. } => {
                let (p, f) = make_torus(radius1, radius2, rotation.to_radians(), twist.to_radians(), segs.clamp(3, 400), sides.clamp(3, 400));
                (p, f, map_coords.then(|| ring_map(segs.clamp(3, 400), sides.clamp(3, 400))))
            }
            Primitive::Pyramid { width, depth, height, width_segs, depth_segs, height_segs, map_coords } => {
                let (w, d, h) = (width_segs.clamp(1, 200), depth_segs.clamp(1, 200), height_segs.clamp(1, 200));
                let (p, f, k) = make_pyramid(width, depth, height, w, d, h);
                let map = map_coords.then(|| pyramid_map(&p, &f, &k, [width, depth], [w, d], h));
                parts = k;
                (p, f, map)
            }
            Primitive::GeoSphere { radius, segs, base, map_coords, .. } => {
                let (p, f) = make_geosphere(radius, segs.clamp(1, 200), base);
                let map = map_coords.then(|| geo_map(&p, &f, base));
                (p, f, map)
            }
        };
        let mut mesh = Mesh::new(positions, polygons);
        mesh.uvs = uvs;
        let count = mesh.polygons.len();
        // Material ids as Max gives them (checked against the oracle, 0-based here): a box's sides
        // in the order bottom, top, front, right, back, left take 1, 0, 4, 3, 5, 2; a cylinder's and a
        // cone's sides 2, a bottom cap's fan 1 and its rings 0, a top cap's rings 1 and its fan 0; a tube's outside 2, top 0, inside 3, bottom 1; a sphere and
        // a GeoSphere 1 all over; a plane, a torus and a pyramid 0.
        mesh.materials = match *self {
            Primitive::Box { length_segs, width_segs, height_segs, .. } => {
                let (w, l, h) = (width_segs.clamp(1, 200), length_segs.clamp(1, 200), height_segs.clamp(1, 200));
                let sizes = [l * w, w * l, w * h, l * h, w * h, l * h];
                let mut ids = Vec::with_capacity(mesh.polygons.len());
                for (side, id) in [1u16, 0, 4, 3, 5, 2].into_iter().enumerate() {
                    ids.extend(std::iter::repeat_n(id, sizes[side]));
                }
                ids
            }
            Primitive::Cylinder { .. } | Primitive::Cone { .. } => parts.iter().map(|&k| [1, 2, 0, 0, 1][k as usize]).collect(),
            Primitive::Tube { .. } => parts.iter().map(|&k| [2, 0, 3, 1][k as usize]).collect(),
            // A hemisphere's cap takes id 0 (hemi-2027).
            Primitive::Sphere { .. } if !parts.is_empty() => parts.iter().map(|&k| u16::from(k)).collect(),
            Primitive::Sphere { .. } | Primitive::GeoSphere { .. } => vec![1; count],
            Primitive::Plane { .. } | Primitive::Torus { .. } | Primitive::Pyramid { .. } => Vec::new(),
        };
        // Smoothing groups as Max gives them: a smooth sphere or GeoSphere group 1 all over (none when
        // faceted), a cylinder's and a cone's caps 1 and sides 8 (none when faceted), a tube's walls 2 and
        // ends 4, a pyramid's sides 4, 2, 16, 32 with its base 8.
        mesh.smoothing = match *self {
            // A hemisphere's cap takes group 2 (hemi-2027, smooth; unchecked faceted).
            Primitive::Sphere { smooth, .. } if !parts.is_empty() => parts.iter().map(|&k| if k == 0 { 2 } else { u32::from(smooth) }).collect(),
            Primitive::Sphere { smooth, .. } | Primitive::GeoSphere { smooth, .. } => vec![u32::from(smooth); count],
            Primitive::Cylinder { smooth, .. } | Primitive::Cone { smooth, .. } => parts
                .iter()
                .map(|&k| {
                    if k != 1 {
                        1
                    } else if smooth {
                        8
                    } else {
                        0
                    }
                })
                .collect(),
            Primitive::Tube { smooth, .. } => parts
                .iter()
                .map(|&k| {
                    if !smooth {
                        0
                    } else if k == 0 || k == 2 {
                        2
                    } else {
                        4
                    }
                })
                .collect(),
            // A torus: 0 none, 1 alternating round each ring, 2 all, 3 alternating ring to ring (TorusSegments, TorusSides).
            Primitive::Torus { smooth, segs, sides, .. } => {
                let (segs, sides) = (segs.clamp(3, 400), sides.clamp(3, 400));
                (0..count)
                    .map(|f| match smooth {
                        0 => 0,
                        1 => {
                            if (f % sides).is_multiple_of(2) {
                                2
                            } else {
                                1
                            }
                        }
                        3 if (f / sides % segs).is_multiple_of(2) => 2,
                        _ => 1,
                    })
                    .collect()
            }
            Primitive::Pyramid { .. } => parts.iter().map(|&k| [4, 2, 16, 32, 8][k as usize]).collect(),
            // A box's sides take groups 2, 4, 8, 16, 32 and 64 in its order bottom, top, front, right,
            // back, left; a plane is group 1 (primitives-2027).
            Primitive::Box { length_segs, width_segs, height_segs, .. } => {
                let (w, l, h) = (width_segs.clamp(1, 200), length_segs.clamp(1, 200), height_segs.clamp(1, 200));
                let sizes = [l * w, w * l, w * h, l * h, w * h, l * h];
                (0..6).flat_map(|side| std::iter::repeat_n(2u32 << side, sizes[side])).collect()
            }
            Primitive::Plane { .. } => vec![1; count],
        };
        // Max keeps a cone's apex as a whole ring of vertices at one point (ConeDefault), and a chopped hemisphere's ring
        // on the cut beside the cut's own (hemi-2027: 32 segments at 0.5, a band of no height; Squash has none).
        let chopped = matches!(self, Primitive::Sphere { hemisphere, squash: false, .. } if *hemisphere > 0.0);
        if !matches!(self, Primitive::Cone { .. }) && !chopped {
            mesh.weld();
        }
        mesh
    }
}

/// A cylinder or cone whose caps are one polygon each.
fn one_polygon_caps(primitive: &Primitive) -> bool {
    matches!(primitive, Primitive::Cylinder { cap_segs: 0 | 1, .. } | Primitive::Cone { cap_segs: 0 | 1, .. })
}

/// Edges numbered polygon by polygon: each polygon's corner pairs in the order `order` gives, the
/// ones not seen before.
fn numbered(polygons: &[Vec<u32>], order: impl Fn(usize, &[u32]) -> Vec<(usize, usize)>) -> Vec<[u32; 2]> {
    let mut seen = std::collections::HashSet::new();
    let mut edges = Vec::new();
    for (f, p) in polygons.iter().enumerate() {
        for (a, b) in order(f, p) {
            let (a, b) = (p[a], p[b]);
            if seen.insert((a.min(b), a.max(b))) {
                edges.push([a, b]);
            }
        }
    }
    edges
}

/// A plane centred on the pivot: `width` along X in `wsegs` segments, `length` along Y in `lsegs`.
/// Its UVs run 0 to 1 across it (*guess*, not yet checked against Max).
fn make_plane(width: f32, length: f32, wsegs: usize, lsegs: usize) -> (Vec<[f32; 3]>, Vec<Vec<u32>>, MapChannel) {
    let mut positions = Vec::with_capacity((wsegs + 1) * (lsegs + 1));
    let mut coords = Vec::with_capacity(positions.capacity());
    for j in 0..=lsegs {
        for i in 0..=wsegs {
            let (u, v) = (i as f32 / wsegs as f32, j as f32 / lsegs as f32);
            positions.push([(u - 0.5) * width, (v - 0.5) * length, 0.0]);
            coords.push([u, v]);
        }
    }
    let row = wsegs as u32 + 1;
    let mut polygons = Vec::with_capacity(wsegs * lsegs);
    // Each quad starts at its corner on the next row, as Max's do (an Edit Poly over a Plane counts
    // corners and edges from there).
    for j in 0..lsegs as u32 {
        for i in 0..wsegs as u32 {
            let a = j * row + i;
            polygons.push(vec![a + row, a, a + 1, a + row + 1]);
        }
    }
    let faces = polygons.clone();
    (positions, polygons, MapChannel { coords, faces })
}

/// One side of a box: an origin corner, two edge vectors, and the segments along each.
type Side = ([f32; 3], [f32; 3], [f32; 3], usize, usize);

/// A box centred on the pivot in X and Y and standing on it in Z, as Max builds one: `width`
/// along X, `length` along Y, `height` along Z. Each side is a grid of quads, and each side's UVs
/// span 0 to 1: (a, b) along the side's two edges, except the bottom, which Max maps as
/// (1 - a, b). Each side's quads run along its first edge, row by row (the bottom along X, its
/// corners turning the other way). Evidence: uvs-2027, primitives-2027's BoxSegs, polygon for
/// polygon.
fn make_box(width: f32, length: f32, height: f32, [wsegs, lsegs, hsegs]: [usize; 3]) -> (Vec<[f32; 3]>, Vec<Vec<u32>>, MapChannel) {
    let mut positions = Vec::new();
    let mut polygons = Vec::new();
    let mut coords = Vec::new();
    let (hx, hy) = (width / 2.0, length / 2.0);
    // Each side: an origin corner and two edge vectors, with its segment counts.
    let sides: [Side; 6] = [
        ([-hx, -hy, 0.0], [width, 0.0, 0.0], [0.0, length, 0.0], wsegs, lsegs),    // bottom
        ([-hx, -hy, height], [width, 0.0, 0.0], [0.0, length, 0.0], wsegs, lsegs), // top
        ([-hx, -hy, 0.0], [width, 0.0, 0.0], [0.0, 0.0, height], wsegs, hsegs),    // front
        ([hx, -hy, 0.0], [0.0, length, 0.0], [0.0, 0.0, height], lsegs, hsegs),    // right
        ([hx, hy, 0.0], [-width, 0.0, 0.0], [0.0, 0.0, height], wsegs, hsegs),     // back
        ([-hx, hy, 0.0], [0.0, -length, 0.0], [0.0, 0.0, height], lsegs, hsegs),   // left
    ];
    for (side, (origin, u, v, us, vs)) in sides.into_iter().enumerate() {
        let base = positions.len() as u32;
        for j in 0..=vs {
            for i in 0..=us {
                let (a, b) = (i as f32 / us as f32, j as f32 / vs as f32);
                positions.push([0, 1, 2].map(|k| origin[k] + u[k] * a + v[k] * b));
                coords.push(if side == 0 { [1.0 - a, b] } else { [a, b] });
            }
        }
        let row = us as u32 + 1;
        for j in 0..vs as u32 {
            for i in 0..us as u32 {
                let at = base + j * row + i;
                // The bottom faces down: its corners run the other way round.
                polygons.push(if side == 0 { vec![at, at + row, at + row + 1, at + 1] } else { vec![at, at + 1, at + row + 1, at + row] });
            }
        }
    }
    // The sides above have their own vertices, which the UVs keep. The mesh shares them, numbered
    // as Max numbers a Box (what Edit Poly's selections count): the bottom grid, the top grid, x
    // first, then each ring between them from the bottom up, starting at -x -y and running +x, +y,
    // -x, -y round the sides.
    let faces = polygons.clone();
    let (w, l, h) = (wsegs.max(1), lsegs.max(1), hsegs.max(1));
    let grid = (w + 1) * (l + 1);
    let ring = 2 * (w + l);
    let step = |value: f32, size: f32, segs: usize| if size.abs() > 0.0 { (value / size * segs as f32).round().max(0.0) as usize } else { 0 };
    let index = |p: [f32; 3]| {
        let (ix, iy, iz) = (step(p[0] + hx, width, w).min(w), step(p[1] + hy, length, l).min(l), step(p[2], height, h).min(h));
        if iz == 0 || iz == h {
            return (if iz == 0 { 0 } else { grid }) + iy * (w + 1) + ix;
        }
        let around = if iy == 0 {
            ix
        } else if ix == w {
            w + iy
        } else if iy == l {
            w + l + (w - ix)
        } else {
            2 * w + l + (l - iy)
        };
        2 * grid + (iz - 1) * ring + around
    };
    let mut shared = vec![[0.0; 3]; 2 * grid + (h - 1) * ring];
    let numbers: Vec<u32> = positions
        .iter()
        .map(|&p| {
            let i = index(p);
            shared[i] = p;
            i as u32
        })
        .collect();
    let polygons = polygons.into_iter().map(|p| p.into_iter().map(|i| numbers[i as usize]).collect()).collect();
    (shared, polygons, MapChannel { coords, faces })
}

/// A sphere centred on the pivot with `segs` segments around and `segs / 2` bands from pole to
/// pole, one vertex at each pole. Slice is not applied yet (Hemisphere: [`make_hemisphere`]). Its UVs (when
/// `mapCoords` is on) are a grid: u is the turn from +Y anticlockwise (0 to 1, the seam doubled at
/// +Y), v the latitude (0 at the bottom pole, 1 at the top); a pole's corner takes the u of its
/// triangle's first ring corner. Evidence: uv-smooth-2027's Ball.
fn make_sphere(radius: f32, segs: usize) -> (Vec<[f32; 3]>, Vec<Vec<u32>>, MapChannel) {
    let bands = (segs / 2).max(2);
    let rings: Vec<f32> = (1..bands).map(|b| std::f32::consts::TAU * b as f32 / segs as f32).collect();
    make_sphere_rings(radius, segs, &rings, -radius)
}

/// A Sphere's Hemisphere as Max 2027 builds it (probed by script at 7, 8, 9 and 32 segments and 0.25, 0.5, 0.75): cut
/// `hemisphere` of the way up from the bottom, at the angle π(1 − hemisphere) from the top pole, and
/// capped by a fan round a centre on the cut. Chop keeps the whole sphere's rings down to the cut, one lying on it too, and
/// adds the cut's own (so a ring on the cut makes a band of no height, as Max's does: 32 segments at 0.5); Squash keeps the
/// sphere's count of rings, ring k at k × 2·cut / (segs − 2) and the last on the cut. Ids, groups and mapping as the
/// whole sphere's, the cap id 0 and group 2, its map row one past the last ring's. Returns the mesh and the cap's first
/// polygon.
fn make_hemisphere(radius: f32, segs: usize, hemisphere: f32, squash: bool) -> (Vec<[f32; 3]>, Vec<Vec<u32>>, MapChannel, usize) {
    let cut = std::f32::consts::PI * (1.0 - hemisphere.clamp(0.0, 1.0));
    let bands = (segs / 2).max(2);
    let step = std::f32::consts::TAU / segs as f32;
    let rings: Vec<f32> = if squash {
        let spacing = 2.0 * cut / (segs as f32 - 2.0).max(1.0);
        (1..bands - 1).map(|k| k as f32 * spacing).chain(std::iter::once(cut)).collect()
    } else {
        // A ring within 1e-5 of the cut is taken as on it (one a hair below would make a band running down and back up).
        (1..bands).map(|k| k as f32 * step).map(|a| if (a - cut).abs() <= 1e-5 { cut } else { a }).filter(|&a| a <= cut).chain(std::iter::once(cut)).collect()
    };
    let (positions, polygons, map) = make_sphere_rings(radius, segs, &rings, radius * cut.cos());
    let cap = polygons.len() - segs;
    (positions, polygons, map, cap)
}

/// A sphere's rings at the polar angles `rings` (from the top pole), the top pole above them and a last vertex below at
/// height `bottom` on the axis: the bottom pole, or a hemisphere's cap centre.
fn make_sphere_rings(radius: f32, segs: usize, rings: &[f32], bottom: f32) -> (Vec<[f32; 3]>, Vec<Vec<u32>>, MapChannel) {
    let bands = rings.len() + 1;
    let mut positions = vec![[0.0, 0.0, radius]];
    for &phi in rings {
        for s in 0..segs {
            // Each ring starts at +Y and runs anticlockwise, as Max numbers it (deformers-2027).
            let theta = std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * s as f32 / segs as f32;
            positions.push([radius * phi.sin() * theta.cos(), radius * phi.sin() * theta.sin(), radius * phi.cos()]);
        }
    }
    positions.push([0.0, 0.0, bottom]);
    let bottom = positions.len() as u32 - 1;
    let ring = |b: usize, s: usize| (1 + (b - 1) * segs + s % segs) as u32;
    // Map vertices: a row of `segs` at each pole (one per triangle, at its first ring corner's u),
    // and `segs + 1` on each ring between, the seam doubled.
    let row = |b: usize, s: usize| (segs + (b - 1) * (segs + 1) + s) as u32;
    let bottom_row = segs + (bands - 1) * (segs + 1);
    let mut coords: Vec<[f32; 2]> = (0..segs).map(|s| [s as f32 / segs as f32, 1.0]).collect();
    for b in 1..bands {
        coords.extend((0..=segs).map(|s| [s as f32 / segs as f32, 1.0 - 2.0 * b as f32 / segs as f32]));
    }
    coords.extend((0..segs).map(|s| [s as f32 / segs as f32, 1.0 - 2.0 * bands as f32 / segs as f32]));
    // Polygons ring by ring: the top's triangles, each band's quads, the bottom's triangles (each
    // starting at the pole).
    let mut polygons = Vec::new();
    let mut faces = Vec::new();
    for s in 0..segs {
        polygons.push(vec![0, ring(1, s), ring(1, s + 1)]);
        faces.push(vec![s as u32, row(1, s), row(1, s + 1)]);
    }
    for b in 1..bands - 1 {
        for s in 0..segs {
            polygons.push(vec![ring(b, s), ring(b + 1, s), ring(b + 1, s + 1), ring(b, s + 1)]);
            faces.push(vec![row(b, s), row(b + 1, s), row(b + 1, s + 1), row(b, s + 1)]);
        }
    }
    for s in 0..segs {
        polygons.push(vec![bottom, ring(bands - 1, s + 1), ring(bands - 1, s)]);
        faces.push(vec![(bottom_row + s) as u32, row(bands - 1, s + 1), row(bands - 1, s)]);
    }
    (positions, polygons, MapChannel { coords, faces })
}

/// A cylinder standing on the pivot: `sides` around, `hsegs` along its height, one polygon per
/// cap. Cap segments and slice are not applied yet. Its UVs (when `mapCoords` is on): v is the
/// height (0 to 1); u is the turn from +X anticlockwise plus three quarters, s / sides − ¼ for
/// side columns s = 1 to sides + 1, so the seam falls at column 1 (u −0.125 and 0.875 on eight
/// sides). The caps take their ring corners' side UVs (Max's own caps also have a centre vertex
/// at u 0.5, which these polygons do not). Evidence: uv-smooth-2027's Can.
fn make_cylinder(radius: f32, height: f32, hsegs: usize, sides: usize) -> (Vec<[f32; 3]>, Vec<Vec<u32>>, MapChannel) {
    let mut positions = Vec::new();
    for h in 0..=hsegs {
        let z = height * h as f32 / hsegs as f32;
        for s in 0..sides {
            let theta = std::f32::consts::TAU * s as f32 / sides as f32;
            positions.push([radius * theta.cos(), radius * theta.sin(), z]);
        }
    }
    let at = |h: usize, s: usize| (h * sides + s % sides) as u32;
    // Map vertex (h, t) for column t = 1 to sides + 1; corner s of the ring is column s, but 0 is
    // column `sides` (so a quad never crosses the seam).
    let column = |s: usize| if s == 0 { sides } else { s };
    let uv = |h: usize, t: usize| (h * (sides + 1) + t - 1) as u32;
    let coords: Vec<[f32; 2]> = (0..=hsegs).flat_map(|h| (1..=sides + 1).map(move |t| [t as f32 / sides as f32 - 0.25, h as f32 / hsegs as f32])).collect();
    // The bottom cap first, running backwards from the last corner; the sides row by row; the top
    // cap last, from its last corner (primitives-2027).
    let mut polygons = vec![(0..sides).rev().map(|s| at(0, s)).collect::<Vec<u32>>()];
    let mut faces = vec![(0..sides).rev().map(|s| uv(0, column(s))).collect::<Vec<u32>>()];
    for h in 0..hsegs {
        for s in 0..sides {
            let t = column(s);
            polygons.push(vec![at(h, s), at(h, s + 1), at(h + 1, s + 1), at(h + 1, s)]);
            faces.push(vec![uv(h, t), uv(h, t + 1), uv(h + 1, t + 1), uv(h + 1, t)]);
        }
    }
    polygons.push((0..sides).map(|s| at(hsegs, (s + sides - 1) % sides)).collect());
    faces.push((0..sides).map(|s| uv(hsegs, column((s + sides - 1) % sides))).collect());
    (positions, polygons, MapChannel { coords, faces })
}

/// A cone or cylinder with cap segments, standing on the pivot, `radius1` below and `radius2` above:
/// each cap a centre, rings out to the rim; `hsegs` bands between. With one cap segment a cap is one
/// polygon. Polygons from the bottom up, each cap's fan first from its centre, as Max lists them
/// (primitives-2027's ConeDefault, ConeFrustum, CylCaps). Returns what each polygon is: 0 bottom fan or
/// cap, 1 side, 2 top fan or cap, 3 bottom ring, 4 top ring. A negative height turns the rings the other
/// way, so the polygons still face out (ConeUpsideDown).
fn make_cone(radius1: f32, radius2: f32, height: f32, hsegs: usize, csegs: usize, sides: usize) -> (Vec<[f32; 3]>, Vec<Vec<u32>>, Vec<u8>) {
    let mut positions = Vec::new();
    let way = if height < 0.0 { -1.0 } else { 1.0 };
    let ring = |positions: &mut Vec<[f32; 3]>, r: f32, z: f32| {
        for s in 0..sides {
            let theta = way * std::f32::consts::TAU * s as f32 / sides as f32;
            positions.push([r * theta.cos(), r * theta.sin(), z]);
        }
    };
    let capped = csegs > 1;
    if capped {
        positions.push([0.0, 0.0, 0.0]);
        for c in 1..csegs {
            ring(&mut positions, radius1 * c as f32 / csegs as f32, 0.0);
        }
    }
    for h in 0..=hsegs {
        let t = h as f32 / hsegs as f32;
        ring(&mut positions, radius1 + (radius2 - radius1) * t, height * t);
    }
    if capped {
        for c in 1..csegs {
            ring(&mut positions, radius2 * (csegs - c) as f32 / csegs as f32, height);
        }
        positions.push([0.0, 0.0, height]);
    }
    let first = u32::from(capped);
    let at = |band: usize, s: usize| first + (band * sides + s % sides) as u32;
    let rows = if capped { csegs - 1 } else { 0 };
    let total_rings = rows * 2 + hsegs + 1;
    let mut polygons = Vec::new();
    let mut kind = Vec::new();
    if capped {
        for s in 0..sides {
            polygons.push(vec![0, at(0, s + 1), at(0, s)]);
            kind.push(0);
        }
    } else {
        polygons.push((0..sides).rev().map(|s| at(0, s)).collect());
        kind.push(0);
    }
    for band in 0..total_rings - 1 {
        for s in 0..sides {
            polygons.push(vec![at(band, s), at(band, s + 1), at(band + 1, s + 1), at(band + 1, s)]);
            kind.push(if band < rows {
                3
            } else if band < rows + hsegs {
                1
            } else {
                4
            });
        }
    }
    if capped {
        let top = (positions.len() - 1) as u32;
        for s in 0..sides {
            polygons.push(vec![top, at(total_rings - 1, s), at(total_rings - 1, s + 1)]);
            kind.push(2);
        }
    } else {
        polygons.push((0..sides).map(|s| at(total_rings - 1, (s + sides - 1) % sides)).collect());
        kind.push(2);
    }
    (positions, polygons, kind)
}

/// A tube: a closed section (up the outside, in over the top, down the inside, out under the bottom)
/// at each of `sides` turns from +Y clockwise. Returns what each polygon is: 0 outside, 1 top, 2 inside,
/// 3 bottom (primitives-2027's TubeDefault, TubeCaps).
fn make_tube(radius1: f32, radius2: f32, height: f32, hsegs: usize, csegs: usize, sides: usize) -> (Vec<[f32; 3]>, Vec<Vec<u32>>, Vec<u8>) {
    let (radius1, radius2) = (radius1.max(radius2), radius1.min(radius2));
    let mut section: Vec<(f32, f32, u8)> = Vec::new();
    for h in 0..hsegs {
        section.push((radius1, height * h as f32 / hsegs as f32, 0));
    }
    for c in 0..csegs {
        section.push((radius1 + (radius2 - radius1) * c as f32 / csegs as f32, height, 1));
    }
    for h in 0..hsegs {
        section.push((radius2, height * (hsegs - h) as f32 / hsegs as f32, 2));
    }
    for c in 0..csegs {
        section.push((radius2 + (radius1 - radius2) * c as f32 / csegs as f32, 0.0, 3));
    }
    let n = section.len();
    let mut positions = Vec::with_capacity(n * sides);
    for s in 0..sides {
        let theta = std::f32::consts::FRAC_PI_2 - std::f32::consts::TAU * s as f32 / sides as f32;
        positions.extend(section.iter().map(|&(r, z, _)| [r * theta.cos(), r * theta.sin(), z]));
    }
    let at = |s: usize, j: usize| (s % sides * n + j % n) as u32;
    let mut polygons = Vec::with_capacity(n * sides);
    let mut kind = Vec::with_capacity(n * sides);
    for s in 0..sides {
        for (j, part) in section.iter().enumerate() {
            polygons.push(vec![at(s, j), at(s, j + 1), at(s + 1, j + 1), at(s + 1, j)]);
            kind.push(part.2);
        }
    }
    (positions, polygons, kind)
}

/// A torus: a ring of `sides` points at each of `segs` turns from +Y clockwise, each ring turned by
/// `rotation` plus `twist` over the turn, its first point on the outside then up (primitives-2027's
/// TorusDefault, TorusTwisted). Angles in radians.
fn make_torus(radius1: f32, radius2: f32, rotation: f32, twist: f32, segs: usize, sides: usize) -> (Vec<[f32; 3]>, Vec<Vec<u32>>) {
    let mut positions = Vec::with_capacity(segs * sides);
    for s in 0..segs {
        let theta = std::f32::consts::FRAC_PI_2 - std::f32::consts::TAU * s as f32 / segs as f32;
        let turned = rotation + twist * (s + 1) as f32 / segs as f32;
        for j in 0..sides {
            let phi = turned + std::f32::consts::TAU * j as f32 / sides as f32;
            let r = radius1 + radius2 * phi.cos();
            positions.push([r * theta.cos(), r * theta.sin(), radius2 * phi.sin()]);
        }
    }
    let at = |s: usize, j: usize| (s % segs * sides + j % sides) as u32;
    let mut polygons = Vec::with_capacity(segs * sides);
    for s in 0..segs {
        for j in 0..sides {
            polygons.push(vec![at(s, j), at(s, j + 1), at(s + 1, j + 1), at(s + 1, j)]);
        }
    }
    (positions, polygons)
}

/// Rings round a turn: `(rows + 1) (across + 1)` map vertices, u across a ring and v along the turn, each
/// seam doubled (primitives-2027's TorusDefault, TubeDefault).
fn ring_map(rows: usize, across: usize) -> MapChannel {
    let at = |r: usize, j: usize| (r * (across + 1) + j) as u32;
    let coords = (0..=rows).flat_map(|r| (0..=across).map(move |j| [j as f32 / across as f32, r as f32 / rows as f32])).collect();
    let mut faces = Vec::with_capacity(rows * across);
    for r in 0..rows {
        for j in 0..across {
            faces.push(vec![at(r, j), at(r, j + 1), at(r + 1, j + 1), at(r + 1, j)]);
        }
    }
    MapChannel { coords, faces }
}

/// A cone's or capped cylinder's map: u round the turn from three quarters at +X, each column keeping its
/// two u side by side across the seam; v up the sides from 0 to 1, each cap's rings at its end's v and a cap's
/// centre at u 0.5 (primitives-2027's ConeDefault, ConeFrustum, CylCaps).
fn cone_map(polygons: &[Vec<u32>], kind: &[u8], csegs: usize, hsegs: usize, sides: usize) -> MapChannel {
    let n = sides as f32;
    let column = |s: usize| {
        let u = 0.75 + s as f32 / n;
        if u >= 1.0 - 1e-5 { u - 1.0 } else { u }
    };
    let capped = csegs > 1;
    let mut coords: Vec<[f32; 2]> = Vec::new();
    let mut add = |u: f32, v: f32| {
        coords.push([u, v]);
        coords.len() as u32 - 1
    };
    let rows = if capped { csegs - 1 } else { 0 };
    let mut faces = Vec::with_capacity(polygons.len());
    let mut band = 0usize;
    let mut column_of_band = 0usize;
    for (f, polygon) in polygons.iter().enumerate() {
        let face = match (kind[f], polygon.len()) {
            // A cap of one polygon.
            (0 | 2, count) if count == sides && !capped => {
                let v = if kind[f] == 0 { 0.0 } else { 1.0 };
                let order: Vec<usize> = if kind[f] == 0 { (0..sides).rev().collect() } else { (0..sides).map(|s| (s + sides - 1) % sides).collect() };
                order.into_iter().map(|s| add(column(s), v)).collect()
            }
            // A fan: its centre, then two ring corners.
            (0, _) => {
                let s = f;
                vec![add(0.5, 0.0), add(column(s + 1), 0.0), add(column(s), 0.0)]
            }
            (2, _) => {
                let s = f + sides - polygons.len();
                vec![add(0.5, 1.0), add(column(s), 1.0), add(column(s + 1), 1.0)]
            }
            // A quad of a band: its own two u side by side.
            _ => {
                let s = column_of_band;
                let (mut low, mut high) = (column(s), column(s) + 1.0 / n);
                // A column crossing u 1 sits just below 0 instead.
                if high >= 1.0 - 1e-4 {
                    low -= 1.0;
                    high -= 1.0;
                }
                let (v0, v1) = match kind[f] {
                    3 => (0.0, 0.0),
                    4 => (1.0, 1.0),
                    _ => ((band - rows) as f32 / hsegs as f32, (band - rows + 1) as f32 / hsegs as f32),
                };
                column_of_band += 1;
                if column_of_band == sides {
                    column_of_band = 0;
                    band += 1;
                }
                vec![add(low, v0), add(high, v0), add(high, v1), add(low, v1)]
            }
        };
        faces.push(face);
    }
    MapChannel { coords, faces }
}

/// A pyramid's map: each side a triangle of the whole square, the apex at (0.5, 1) and its base along v 0;
/// the base flat, u along X and v back along Y (primitives-2027's PyramidDefault, PyramidSegs).
fn pyramid_map(positions: &[[f32; 3]], polygons: &[Vec<u32>], kind: &[u8], size: [f32; 2], segs: [usize; 2], hsegs: usize) -> MapChannel {
    let (w, d) = (size[0] / 2.0, size[1] / 2.0);
    let height = positions[0][2];
    let mut coords: Vec<[f32; 2]> = Vec::new();
    let mut faces = Vec::with_capacity(polygons.len());
    let _ = (segs, hsegs);
    for (polygon, &side) in polygons.iter().zip(kind) {
        let mut face = Vec::with_capacity(polygon.len());
        for &v in polygon {
            let p = positions[v as usize];
            let uv = if side == 4 {
                [(p[0] + w) / (2.0 * w), 1.0 - (p[1] + d) / (2.0 * d)]
            } else {
                // How far down from the apex, and how far along this side at that height.
                let down = 1.0 - p[2] / height;
                let along = match side {
                    0 => p[0] / w,
                    1 => p[1] / d,
                    2 => -p[0] / w,
                    _ => -p[1] / d,
                };
                [0.5 + along * 0.5, 1.0 - down]
            };
            face.push(coords.len() as u32);
            coords.push(uv);
        }
        faces.push(face);
    }
    MapChannel { coords, faces }
}

/// A GeoSphere's map: spherical, u the turn from a half at +X and v the latitude. A triangle over the seam
/// takes its far corners a whole turn back, and a pole takes the middle of its triangle's other two
/// (primitives-2027's GeoOne).
fn geo_map(positions: &[[f32; 3]], polygons: &[Vec<u32>], base: u8) -> MapChannel {
    let mut coords: Vec<[f32; 2]> = Vec::new();
    let mut faces = Vec::with_capacity(polygons.len());
    for polygon in polygons {
        let spots: Vec<(f32, f32, bool)> = polygon
            .iter()
            .map(|&v| {
                let p = positions[v as usize];
                let r = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt().max(1e-9);
                let pole = p[0].hypot(p[1]) < r * 1e-4;
                let u = (0.5 + p[1].atan2(p[0]) / std::f32::consts::TAU).rem_euclid(1.0);
                (u, 1.0 - (p[2] / r).clamp(-1.0, 1.0).acos() / std::f32::consts::PI, pole)
            })
            .collect();
        let others: Vec<f32> = spots.iter().filter(|s| !s.2).map(|s| s.0).collect();
        let (low, high) = others.iter().fold((f32::MAX, f32::MIN), |(l, h), &u| (l.min(u), h.max(u)));
        let wrap = high - low > 0.5;
        // A polygon with a corner on the seam takes that corner as u 1 on a tetrahedron or octahedron; on an
        // icosahedron it stays at 0 and the far side goes below (primitives-2027).
        let on_seam = wrap && base != 2 && others.iter().any(|&u| !(1e-4..=1.0 - 1e-4).contains(&u));
        let fixed = |u: f32| {
            if on_seam {
                if u < 1e-4 { 1.0 } else { u }
            } else if wrap && u > 0.5 {
                u - 1.0
            } else {
                u
            }
        };
        let middle = others.iter().map(|&u| fixed(u)).sum::<f32>() / others.len().max(1) as f32;
        let mut face = Vec::with_capacity(polygon.len());
        for s in spots {
            face.push(coords.len() as u32);
            coords.push([if s.2 { middle } else { fixed(s.0) }, s.1]);
        }
        faces.push(face);
    }
    MapChannel { coords, faces }
}

/// A pyramid standing on the pivot: the apex, a ring of the base's outline shrunk at each height
/// segment down to the base, the base's centre. Each side's smoothing group: its index along the
/// outline (primitives-2027's PyramidDefault, PyramidSegs).
#[allow(clippy::needless_range_loop)]
fn make_pyramid(width: f32, depth: f32, height: f32, wsegs: usize, dsegs: usize, hsegs: usize) -> (Vec<[f32; 3]>, Vec<Vec<u32>>, Vec<u8>) {
    let (w, d) = (width / 2.0, depth / 2.0);
    // The outline, from (−X, −Y) along +X, then +Y, −X, −Y, and which side each stretch is.
    let mut outline: Vec<([f32; 2], u8)> = Vec::new();
    for i in 0..wsegs {
        outline.push(([-w + width * i as f32 / wsegs as f32, -d], 0));
    }
    for i in 0..dsegs {
        outline.push(([w, -d + depth * i as f32 / dsegs as f32], 1));
    }
    for i in 0..wsegs {
        outline.push(([w - width * i as f32 / wsegs as f32, d], 2));
    }
    for i in 0..dsegs {
        outline.push(([-w, d - depth * i as f32 / dsegs as f32], 3));
    }
    let n = outline.len();
    let mut positions = vec![[0.0, 0.0, height]];
    for h in 1..=hsegs {
        let t = h as f32 / hsegs as f32;
        positions.extend(outline.iter().map(|(p, _)| [p[0] * t, p[1] * t, height * (1.0 - t)]));
    }
    positions.push([0.0, 0.0, 0.0]);
    let centre = (positions.len() - 1) as u32;
    let at = |h: usize, k: usize| (1 + (h - 1) * n + k % n) as u32;
    let mut polygons = Vec::new();
    let mut kind = Vec::new();
    for k in 0..n {
        polygons.push(vec![0, at(1, k), at(1, k + 1)]);
        kind.push(outline[k].1);
    }
    for h in 1..hsegs {
        for k in 0..n {
            polygons.push(vec![at(h, k), at(h + 1, k), at(h + 1, k + 1), at(h, k + 1)]);
            kind.push(outline[k].1);
        }
    }
    for k in 0..n {
        polygons.push(vec![at(hsegs, k), centre, at(hsegs, k + 1)]);
        kind.push(4);
    }
    (positions, polygons, kind)
}

/// A GeoSphere's base solid: its vertices on the unit sphere and its faces in Max's order (the corners
/// and order read from primitives-2027's GeoOne, GeoOcta and GeoTetra).
fn geo_base(kind: u8) -> (Vec<[f32; 3]>, Vec<[u32; 3]>) {
    let normal = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] / l, v[1] / l, v[2] / l]
    };
    match kind {
        0 => {
            let s = (8.0f32 / 9.0).sqrt();
            let third = std::f32::consts::TAU / 3.0;
            let low = -1.0 / 3.0;
            let verts = vec![[0.0, 0.0, 1.0], [s, 0.0, low], [s * third.cos(), s * third.sin(), low], [s * third.cos(), -s * third.sin(), low]];
            (verts, vec![[0, 1, 2], [0, 2, 3], [0, 3, 1], [1, 3, 2]])
        }
        1 => (
            vec![[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]],
            vec![[0, 1, 2], [0, 2, 3], [0, 3, 4], [0, 4, 1], [5, 2, 1], [5, 3, 2], [5, 4, 3], [5, 1, 4]],
        ),
        _ => {
            let (r, z) = (2.0 / 5.0f32.sqrt(), 1.0 / 5.0f32.sqrt());
            let fifth = std::f32::consts::TAU / 5.0;
            let mut verts = vec![[0.0, 0.0, 1.0]];
            verts.extend((0..5).map(|k| normal([r * (fifth * k as f32).cos(), r * (fifth * k as f32).sin(), z])));
            verts.extend((0..5).map(|k| normal([r * (fifth * (k as f32 + 0.5)).cos(), r * (fifth * (k as f32 + 0.5)).sin(), -z])));
            verts.push([0.0, 0.0, -1.0]);
            let mut faces = Vec::new();
            for k in 0..5u32 {
                faces.push([0, 1 + k, 1 + (k + 1) % 5]);
            }
            for k in 0..5u32 {
                faces.push([1 + k, 6 + (k + 4) % 5, 6 + k]);
            }
            for k in 0..5u32 {
                faces.push([6 + k, 2 + k % 5 - if k == 4 { 5 } else { 0 }, 1 + k]);
            }
            for k in 0..5u32 {
                faces.push([11, 6 + (k + 1) % 5, 6 + k]);
            }
            (verts, faces)
        }
    }
}

/// A GeoSphere: each base face cut into `segs` rows of triangles and pushed out to the radius. Its
/// vertices: the base's, then each edge's inside points, edges by their lower then higher vertex, then
/// each face's inside points. Each face's triangles from its first corner, row by row
/// (primitives-2027's GeoTetra, GeoOcta, GeoIcosa).
fn make_geosphere(radius: f32, segs: usize, kind: u8) -> (Vec<[f32; 3]>, Vec<Vec<u32>>) {
    let (base, faces) = geo_base(kind);
    let n = segs.max(1);
    let unit = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt().max(1e-9);
        [v[0] / l * radius, v[1] / l * radius, v[2] / l * radius]
    };
    let mut positions: Vec<[f32; 3]> = base.iter().map(|&v| unit(v)).collect();
    // Edges in Max's order, each with its inside points (read from GeoTetra, GeoOcta, GeoIcosa).
    let edges: Vec<(u32, u32)> = match kind {
        0 => vec![(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)],
        1 => vec![(0, 1), (0, 2), (0, 3), (0, 4), (1, 5), (2, 5), (3, 5), (4, 5), (1, 2), (2, 3), (3, 4), (4, 1)],
        _ => {
            let mut list: Vec<(u32, u32)> = (1..=5).map(|k| (0, k)).collect();
            list.extend([(1, 2), (2, 3), (3, 4), (4, 5), (5, 1)]);
            list.extend((1..=5).map(|k| (k, k + 5)));
            list.extend([(1, 10), (2, 6), (3, 7), (4, 8), (5, 9)]);
            list.extend([(6, 7), (7, 8), (8, 9), (9, 10), (10, 6)]);
            list.extend((6..=10).map(|k| (11, k)));
            list
        }
    };
    // Along the great circle between two points on the unit sphere.
    let slerp = |p: [f32; 3], q: [f32; 3], t: f32| {
        let cos = (p[0] * q[0] + p[1] * q[1] + p[2] * q[2]).clamp(-1.0, 1.0);
        let angle = cos.acos();
        let sin = angle.sin().max(1e-9);
        let (a, b) = (((1.0 - t) * angle).sin() / sin, (t * angle).sin() / sin);
        [0, 1, 2].map(|c| p[c] * a + q[c] * b)
    };
    let mut on_edge: std::collections::HashMap<(u32, u32), Vec<u32>> = std::collections::HashMap::new();
    for &(a, b) in &edges {
        let mut list = Vec::with_capacity(n.saturating_sub(1));
        for k in 1..n {
            let t = k as f32 / n as f32;
            list.push(positions.len() as u32);
            positions.push(unit(slerp(base[a as usize], base[b as usize], t)));
        }
        on_edge.insert((a, b), list);
    }
    let along = |a: u32, b: u32, k: usize| -> u32 {
        // Point k of n along a to b, 0 being a.
        if k == 0 {
            a
        } else if k == n {
            b
        } else if let Some(list) = on_edge.get(&(a, b)) {
            list[k - 1]
        } else {
            on_edge[&(b, a)][n - k - 1]
        }
    };
    let mut polygons = Vec::with_capacity(faces.len() * n * n);
    for f in &faces {
        let [a, b, c] = *f;
        // Grid rows from the first corner: row r holds r + 1 points from the a-b side to the a-c side.
        let mut grid: Vec<Vec<u32>> = Vec::with_capacity(n + 1);
        for r in 0..=n {
            let mut row = Vec::with_capacity(r + 1);
            for k in 0..=r {
                let v = if r == 0 {
                    a
                } else if k == 0 {
                    along(a, b, r)
                } else if k == r {
                    along(a, c, r)
                } else if r == n {
                    along(b, c, k)
                } else {
                    // Across the row, between its two ends on the great circle.
                    let on_unit = |v: u32, positions: &Vec<[f32; 3]>| positions[v as usize].map(|x| x / radius);
                    let (left, right) = (on_unit(along(a, b, r), &positions), on_unit(along(a, c, r), &positions));
                    let point = slerp(left, right, k as f32 / r as f32);
                    let index = positions.len() as u32;
                    positions.push(unit(point));
                    index
                };
                row.push(v);
            }
            grid.push(row);
        }
        for r in 0..n {
            for k in 0..=r {
                polygons.push(vec![grid[r][k], grid[r + 1][k], grid[r + 1][k + 1]]);
                if k < r {
                    polygons.push(vec![grid[r][k], grid[r + 1][k + 1], grid[r][k + 1]]);
                }
            }
        }
    }
    (positions, polygons)
}

#[cfg(feature = "json")]
mod json {
    use serde_json::{Value, json};

    use super::Primitive;

    impl Primitive {
        /// The primitive as `packages/three-modifiers` takes it: `{ "type": "box", "length": 25, … }`,
        /// with MAXScript's property names in camel case.
        pub fn to_json(&self) -> Value {
            match *self {
                Primitive::Box { length, width, height, length_segs, width_segs, height_segs, map_coords } => json!({
                    "type": "box", "length": length, "width": width, "height": height,
                    "lengthSegs": length_segs, "widthSegs": width_segs, "heightSegs": height_segs, "mapCoords": map_coords,
                }),
                Primitive::Sphere { radius, segs, smooth, map_coords, hemisphere, squash, base_to_pivot } => {
                    json!({ "type": "sphere", "radius": radius, "segs": segs, "smooth": smooth, "mapCoords": map_coords, "hemisphere": hemisphere, "chop": u8::from(squash), "baseToPivot": base_to_pivot })
                }
                Primitive::Cylinder { radius, height, height_segs, cap_segs, sides, smooth, map_coords } => {
                    json!({ "type": "cylinder", "radius": radius, "height": height, "heightSegs": height_segs, "capSegs": cap_segs, "sides": sides, "smooth": smooth, "mapCoords": map_coords })
                }
                Primitive::Plane { length, width, length_segs, width_segs } => {
                    json!({ "type": "plane", "length": length, "width": width, "lengthSegs": length_segs, "widthSegs": width_segs })
                }
                Primitive::Cone { radius1, radius2, height, height_segs, cap_segs, sides, smooth, map_coords } => {
                    json!({ "type": "cone", "radius1": radius1, "radius2": radius2, "height": height, "heightSegs": height_segs, "capSegs": cap_segs, "sides": sides, "smooth": smooth, "mapCoords": map_coords })
                }
                Primitive::Tube { radius1, radius2, height, height_segs, cap_segs, sides, smooth, map_coords } => {
                    json!({ "type": "tube", "radius1": radius1, "radius2": radius2, "height": height, "heightSegs": height_segs, "capSegs": cap_segs, "sides": sides, "smooth": smooth, "mapCoords": map_coords })
                }
                Primitive::Torus { radius1, radius2, rotation, twist, segs, sides, smooth, map_coords } => {
                    json!({ "type": "torus", "radius1": radius1, "radius2": radius2, "rotation": rotation, "twist": twist, "segs": segs, "sides": sides, "smooth": smooth, "mapCoords": map_coords })
                }
                Primitive::Pyramid { width, depth, height, width_segs, depth_segs, height_segs, map_coords } => {
                    json!({ "type": "pyramid", "width": width, "depth": depth, "height": height, "widthSegs": width_segs, "depthSegs": depth_segs, "heightSegs": height_segs, "mapCoords": map_coords })
                }
                Primitive::GeoSphere { radius, segs, base, smooth, map_coords } => {
                    json!({ "type": "geosphere", "radius": radius, "segs": segs, "base": base, "smooth": smooth, "mapCoords": map_coords })
                }
            }
        }

        /// Reads a primitive written as [`to_json`](Self::to_json) writes it. A setting left out takes
        /// the value a new object gets from MAXScript's constructor (`Box()`: 25 by 25 by 25, one
        /// segment each way, no mapping coordinates).
        pub fn from_json(p: &Value) -> Result<Primitive, String> {
            let number = |key: &str, default: f32| p.get(key).and_then(Value::as_f64).map_or(default, |v| v as f32);
            let count = |key: &str, default: usize| p.get(key).and_then(Value::as_u64).map_or(default, |v| v as usize);
            let map_coords = |default: bool| p.get("mapCoords").and_then(Value::as_bool).unwrap_or(default);
            let flag = |key: &str, default: bool| p.get(key).and_then(Value::as_bool).unwrap_or(default);
            Ok(match p.get("type").and_then(Value::as_str).ok_or("no type")? {
                "box" => Primitive::Box {
                    length: number("length", 25.0),
                    width: number("width", 25.0),
                    height: number("height", 25.0),
                    length_segs: count("lengthSegs", 1),
                    width_segs: count("widthSegs", 1),
                    height_segs: count("heightSegs", 1),
                    map_coords: map_coords(false),
                },
                "sphere" => Primitive::Sphere {
                    radius: number("radius", 25.0),
                    segs: count("segs", 16),
                    smooth: flag("smooth", true),
                    map_coords: map_coords(false),
                    hemisphere: number("hemisphere", 0.0).clamp(0.0, 1.0),
                    squash: number("chop", 0.0) != 0.0,
                    base_to_pivot: flag("baseToPivot", false),
                },
                "cylinder" => Primitive::Cylinder {
                    radius: number("radius", 15.0),
                    height: number("height", 25.0),
                    height_segs: count("heightSegs", 1),
                    cap_segs: count("capSegs", 1),
                    sides: count("sides", 24),
                    smooth: flag("smooth", true),
                    map_coords: map_coords(false),
                },
                "plane" => Primitive::Plane {
                    length: number("length", 25.0),
                    width: number("width", 25.0),
                    length_segs: count("lengthSegs", 4),
                    width_segs: count("widthSegs", 4),
                },
                "cone" => Primitive::Cone {
                    radius1: number("radius1", 15.0),
                    radius2: number("radius2", 0.0),
                    height: number("height", 25.0),
                    height_segs: count("heightSegs", 5),
                    cap_segs: count("capSegs", 1),
                    sides: count("sides", 24),
                    smooth: flag("smooth", true),
                    map_coords: map_coords(false),
                },
                "tube" => Primitive::Tube {
                    radius1: number("radius1", 15.0),
                    radius2: number("radius2", 10.0),
                    height: number("height", 25.0),
                    height_segs: count("heightSegs", 5),
                    cap_segs: count("capSegs", 1),
                    sides: count("sides", 18),
                    smooth: flag("smooth", true),
                    map_coords: map_coords(false),
                },
                "torus" => Primitive::Torus {
                    radius1: number("radius1", 25.0),
                    radius2: number("radius2", 10.0),
                    rotation: number("rotation", 0.0),
                    twist: number("twist", 0.0),
                    segs: count("segs", 24),
                    sides: count("sides", 12),
                    smooth: count("smooth", 2) as u8,
                    map_coords: map_coords(false),
                },
                "pyramid" => Primitive::Pyramid {
                    width: number("width", 25.0),
                    depth: number("depth", 25.0),
                    height: number("height", 25.0),
                    width_segs: count("widthSegs", 1),
                    depth_segs: count("depthSegs", 1),
                    height_segs: count("heightSegs", 1),
                    map_coords: map_coords(false),
                },
                "geosphere" => Primitive::GeoSphere {
                    radius: number("radius", 25.0),
                    segs: count("segs", 4),
                    base: count("base", 2) as u8,
                    smooth: flag("smooth", true),
                    map_coords: map_coords(false),
                },
                other => return Err(format!("unknown primitive {other:?}")),
            })
        }
    }
}
