//! Sweep: a section carried along each spline of a path. Evidence: Sweeps made in Max 2027, compared vertex by
//! vertex: exact to the first bend, then within 2 %
//! of the section's size (Max's rings turn slightly more about the path than a ring carried along
//! it, as a renderable spline's do).

use super::{Interpolation, Shape, Spline, builders, cross, dot, normalize, sub};
use crate::{MapChannel, Mesh};

#[derive(Debug, Clone, PartialEq)]
pub struct Sweep {
    /// The section: a shape in its own XY plane, its X along `path × Z` and its Y up.
    pub section: Shape,
    pub mirror_xz: bool,
    pub mirror_xy: bool,
    pub x_offset: f32,
    pub y_offset: f32,
    /// A turn of the section about the path, in radians.
    pub angle: f32,
    /// Which of the nine pivot alignment buttons is down (0 to 8), if any: that point of the section's
    /// box sits on the path.
    pub pivot: Option<u8>,
    pub banking: bool,
    pub smooth_section: bool,
    pub smooth_path: bool,
    pub map_coords: bool,
    pub material_ids: bool,
}

impl Sweep {
    /// A built-in section with Max's other defaults.
    pub fn new(section: Shape) -> Sweep {
        Sweep {
            section,
            mirror_xz: false,
            mirror_xy: false,
            x_offset: 0.0,
            y_offset: 0.0,
            angle: 0.0,
            pivot: None,
            banking: true,
            smooth_section: true,
            smooth_path: true,
            map_coords: false,
            material_ids: true,
        }
    }

    /// The section's loops as flat points, moved and turned as the settings say: each loop with
    /// whether it closes. A second closed loop inside the first (a Pipe's, a Tube's inside) runs
    /// back the other way from the same first point, so its walls face out of the solid.
    fn section_points(&self) -> Vec<(Vec<[f32; 2]>, bool)> {
        let mut loops: Vec<(Vec<[f32; 3]>, bool)> =
            self.section.splines.iter().map(|s| (s.points(self.section.interpolation), s.closed)).filter(|(p, _)| p.len() >= 2).collect();
        let closed: Vec<Vec<[f32; 3]>> = loops.iter().filter(|(_, c)| *c).map(|(p, _)| p.clone()).collect();
        let depth = super::fill::depths(&closed);
        let mut seen = 0;
        for (points, is_closed) in &mut loops {
            if *is_closed {
                if depth[seen] % 2 == 1 {
                    points[1..].reverse();
                }
                seen += 1;
            }
        }
        let flat: Vec<[f32; 2]> = loops.iter().flat_map(|(p, _)| p.iter().map(|q| [q[0], q[1]])).collect();
        let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in &flat {
            for k in 0..2 {
                low[k] = low[k].min(p[k]);
                high[k] = high[k].max(p[k]);
            }
        }
        let pivot = self.pivot.map_or([0.0, 0.0], |b| {
            let (across, up) = (f32::from(b / 3), f32::from(b % 3));
            // Three columns from the section's low X, each of three rows from its high Y (sweep-2027's SweepPivot0 to 8).
            [low[0] + (high[0] - low[0]) * across / 2.0, high[1] - (high[1] - low[1]) * up / 2.0]
        });
        let (sin, cos) = self.angle.sin_cos();
        loops
            .into_iter()
            .map(|(points, is_closed)| {
                let moved = points
                    .iter()
                    .map(|q| {
                        let (mut x, mut y) = (q[0] - pivot[0], q[1] - pivot[1]);
                        if self.mirror_xz {
                            x = -x;
                        }
                        if self.mirror_xy {
                            y = -y;
                        }
                        let (x, y) = (x * cos - y * sin, x * sin + y * cos);
                        [x + self.x_offset, y + self.y_offset]
                    })
                    .collect();
                (moved, is_closed)
            })
            .collect()
    }

    /// The swept mesh over `path`: a ring of the section's points at each point of each spline,
    /// joined by quads, and each open end capped. Sides take material id 0, the start cap 0 and the
    /// end cap 1 (Max's "use section ids", built-in sections' segments all having id 1).
    pub fn apply(&self, path: &[Spline], interpolation: Interpolation) -> Mesh {
        let loops = self.section_points();
        let mut positions = Vec::new();
        let mut polygons: Vec<Vec<u32>> = Vec::new();
        let mut materials: Vec<u16> = Vec::new();
        let mut smoothing: Vec<u32> = Vec::new();
        // Map channel 1, when asked for: U round each section loop by length, V along the path by length
        // (SweepMapped), a corner's own numbers wherever a section's seam or a path's join needs two.
        let mut coords: Vec<[f32; 2]> = Vec::new();
        let mut map_faces: Vec<Vec<u32>> = Vec::new();
        let around: Vec<Vec<f32>> = loops.iter().map(|(l, is_closed)| along_loop(l, *is_closed)).collect();
        for spline in path {
            let mut points = spline.points(interpolation);
            points.dedup_by(|a, b| {
                let d = sub(*a, *b);
                dot(d, d) < 1e-12
            });
            if spline.closed && points.len() > 2 && points.first() == points.last() {
                points.pop();
            }
            if points.len() < 2 {
                continue;
            }
            let rings = self.rings(&points, spline.closed, &loops);
            let width: usize = loops.iter().map(|(l, _)| l.len()).sum();
            let base = positions.len() as u32;
            positions.extend(rings.iter().flatten());
            let count = rings.len() as u32;
            let at = |r: u32, s: u32| base + (r % count) * width as u32 + s;
            let segments = if spline.closed { count } else { count - 1 };
            // How far along the path each ring is, from 0 to 1 (a closed path's last ring comes back at 1).
            let along = along_path(&points, spline.closed);
            let map_base = coords.len() as u32;
            let row: u32 = around.iter().map(|a| a.len() as u32).sum();
            if self.map_coords {
                for v in &along {
                    for a in &around {
                        coords.extend(a.iter().map(|&u| [u, *v]));
                    }
                }
            }
            let map_at = |r: u32, c: u32| map_base + r * row + c;
            let mut first = 0u32;
            let mut map_first = 0u32;
            for ((l, is_closed), a) in loops.iter().zip(&around) {
                let n = l.len() as u32;
                let edges = if *is_closed { n } else { n - 1 };
                for r in 0..segments {
                    for e in 0..edges {
                        if self.map_coords {
                            map_faces.push(vec![
                                map_at(r, map_first + e),
                                map_at(r + 1, map_first + e),
                                map_at(r + 1, map_first + e + 1),
                                map_at(r, map_first + e + 1),
                            ]);
                        }
                        polygons.push(vec![at(r, first + e), at(r + 1, first + e), at(r + 1, first + (e + 1) % n), at(r, first + (e + 1) % n)]);
                        materials.push(0);
                        // A bit for each smooth piece of the section, or each edge with Smooth Section off;
                        // along the path the same bit runs on, or a band per ring with Smooth Path off.
                        let piece = if self.smooth_section { section_bits(l, *is_closed, e as usize) } else { e % 3 };
                        let band = if self.smooth_path { 3 } else { 6 + (r % 3) * 3 };
                        smoothing.push(1u32 << (piece + band));
                    }
                }
                first += n;
                map_first += a.len() as u32;
            }
            if !spline.closed {
                let caps = self.caps(&loops);
                for (r, id) in [(0, 0u16), (count - 1, 1u16)] {
                    let flip = r == 0;
                    for corners in &caps {
                        let mut polygon: Vec<u32> = corners.iter().map(|&s| at(r, s)).collect();
                        if !flip {
                            polygon.reverse();
                        }
                        if self.map_coords {
                            // A corner of a cap shows the same numbers as the side beside it, its seam's first.
                            let mut map: Vec<u32> =
                                corners.iter().map(|&s| map_at(if r == 0 { 0 } else { along.len() as u32 - 1 }, seam_column(s, &around))).collect();
                            if !flip {
                                map.reverse();
                            }
                            map_faces.push(map);
                        }
                        polygons.push(polygon);
                        materials.push(if self.material_ids { id } else { 0 });
                        smoothing.push(0);
                    }
                }
            }
        }
        // A section mirrored once runs the other way round: the faces turn with it.
        if self.mirror_xz != self.mirror_xy {
            for polygon in polygons.iter_mut().chain(map_faces.iter_mut()) {
                polygon.reverse();
            }
        }
        let mut mesh = Mesh::new(positions, polygons);
        mesh.materials = materials;
        mesh.smoothing = smoothing;
        if self.map_coords {
            mesh.uvs = Some(MapChannel { coords, faces: map_faces });
        }
        mesh
    }

    /// The polygons closing the section at an end: each outline with its holes, as point numbers
    /// within a ring. One polygon for an outline alone, triangles round holes. Facing back along
    /// the path, the ring's winding as it comes: the end's is turned round.
    fn caps(&self, loops: &[(Vec<[f32; 2]>, bool)]) -> Vec<Vec<u32>> {
        let mut starts = Vec::new();
        let mut first = 0u32;
        for (l, _) in loops {
            starts.push(first);
            first += l.len() as u32;
        }
        let closed: Vec<usize> = (0..loops.len()).filter(|&i| loops[i].1).collect();
        let flat: Vec<Vec<[f32; 3]>> = closed.iter().map(|&i| loops[i].0.iter().map(|p| [p[0], p[1], 0.0]).collect()).collect();
        let points: Vec<[f32; 3]> = loops.iter().flat_map(|(l, _)| l.iter().map(|p| [p[0], p[1], 0.0])).collect();
        let mut out = Vec::new();
        for region in super::fill::regions(&flat) {
            let indices = |i: usize| -> Vec<u32> { (0..loops[closed[i]].0.len() as u32).map(|k| starts[closed[i]] + k).collect() };
            let mut outline = indices(region.outline);
            // The triangulator wants the outline anticlockwise, the holes clockwise.
            let mirrored = super::fill::signed_area(&flat[region.outline]) < 0.0;
            if mirrored {
                outline.reverse();
            }
            if region.holes.is_empty() {
                if mirrored {
                    outline.reverse();
                }
                out.push(outline);
                continue;
            }
            let holes: Vec<Vec<u32>> = region
                .holes
                .iter()
                .map(|&h| {
                    let mut hole = indices(h);
                    if super::fill::signed_area(&flat[h]) > 0.0 {
                        hole.reverse();
                    }
                    hole
                })
                .collect();
            for t in super::fill::triangulate(&points, &outline, &holes) {
                out.push(if mirrored { t.to_vec() } else { vec![t[0], t[1], t[2]] });
            }
        }
        out
    }

    /// A ring per path point, every loop's points one after another.
    fn rings(&self, points: &[[f32; 3]], closed: bool, loops: &[(Vec<[f32; 2]>, bool)]) -> Vec<Vec<[f32; 3]>> {
        let count = points.len();
        let segments = if closed { count } else { count - 1 };
        let dirs: Vec<[f32; 3]> = (0..segments).map(|i| normalize(sub(points[(i + 1) % count], points[i]))).collect();
        let flat: Vec<[f32; 2]> = loops.iter().flat_map(|(l, _)| l.iter().copied()).collect();
        let frame = |d: [f32; 3]| {
            let mut u = cross(d, [0.0, 0.0, 1.0]);
            if dot(u, u) < 1e-10 {
                u = cross(d, [0.0, 1.0, 0.0]);
            }
            let u = normalize(u);
            (u, cross(u, d))
        };
        let place =
            |at: [f32; 3], u: [f32; 3], v: [f32; 3]| -> Vec<[f32; 3]> { flat.iter().map(|q| [0, 1, 2].map(|k| at[k] + q[0] * u[k] + q[1] * v[k])).collect() };
        // Along `dir` until each point meets the plane through `at`.
        let carry = |ring: &[[f32; 3]], dir: [f32; 3], at: [f32; 3], plane: [f32; 3]| -> Vec<[f32; 3]> {
            let along = dot(dir, plane);
            ring.iter()
                .map(|&p| {
                    let t = if along.abs() > 1e-8 { dot(sub(at, p), plane) / along } else { 0.0 };
                    [0, 1, 2].map(|k| p[k] + dir[k] * t)
                })
                .collect()
        };
        let bisector = |i: usize| normalize([0, 1, 2].map(|k| dirs[(i + segments - 1) % segments][k] + dirs[i % segments][k]));
        let (u, v) = frame(dirs[0]);
        let mut ring = place(points[0], u, v);
        if closed {
            ring = carry(&ring, dirs[0], points[0], bisector(0));
        }
        let mut rings = vec![ring.clone()];
        for i in 1..count {
            let incoming = dirs[i - 1];
            let plane = if i < segments { bisector(i) } else { incoming };
            ring = if self.banking {
                carry(&ring, incoming, points[i], plane)
            } else {
                // Without banking each ring keeps the section's Y as near Z as the path allows.
                let (u, v) = frame(incoming);
                carry(&place(points[i], u, v), incoming, points[i], plane)
            };
            rings.push(ring.clone());
        }
        rings
    }
}

/// The bit number of a section edge's smooth piece: a new piece where the section turns by more than
/// about 25 degrees.
fn section_bits(points: &[[f32; 2]], closed: bool, edge: usize) -> u32 {
    let n = points.len();
    let direction = |k: usize| {
        let (a, b) = (points[k % n], points[(k + 1) % n]);
        let (x, y) = (b[0] - a[0], b[1] - a[1]);
        let l = x.hypot(y).max(1e-9);
        [x / l, y / l]
    };
    let turn = |k: usize| {
        let (a, b) = (direction(k + n - 1), direction(k));
        a[0] * b[0] + a[1] * b[1] < 0.9
    };
    let mut piece = 0u32;
    for k in 1..=edge {
        if turn(k) {
            piece += 1;
        }
    }
    // A closed section's last piece runs into its first when the seam does not turn; otherwise the bit
    // pattern 0, 1, 2 only clashes if the piece count leaves the last on the first's bit.
    if closed && !turn(0) {
        let total: u32 = (1..n).filter(|&k| turn(k)).count() as u32;
        if piece == total {
            return 0;
        }
    }
    if closed && turn(0) {
        let total: u32 = (1..n).filter(|&k| turn(k)).count() as u32;
        if piece == total && total.is_multiple_of(3) && total > 0 {
            return 1;
        }
    }
    piece % 3
}

/// How far round a section loop each of its points is, by length, 0 to 1; a closed loop repeats its
/// first point at 1.
fn along_loop(points: &[[f32; 2]], closed: bool) -> Vec<f32> {
    let n = points.len();
    let mut out = vec![0.0];
    let mut sum = 0.0;
    for k in 1..n + usize::from(closed) {
        let (a, b) = (points[k - 1], points[k % n]);
        sum += (b[0] - a[0]).hypot(b[1] - a[1]);
        out.push(sum);
    }
    if sum > 0.0 {
        out.iter_mut().for_each(|v| *v /= sum);
    }
    out
}

/// How far along a path each ring is, by length, 0 to 1.
fn along_path(points: &[[f32; 3]], closed: bool) -> Vec<f32> {
    let n = points.len();
    let mut out = vec![0.0];
    let mut sum = 0.0;
    for k in 1..n + usize::from(closed) {
        let d = sub(points[k % n], points[k - 1]);
        sum += dot(d, d).sqrt();
        out.push(sum);
    }
    if sum > 0.0 {
        out.iter_mut().for_each(|v| *v /= sum);
    }
    out
}

/// Which column of a row of map coordinates a ring's point `s` falls in: a closed loop's seam adds one.
fn seam_column(s: u32, around: &[Vec<f32>]) -> u32 {
    let mut first = 0u32;
    let mut column = 0u32;
    for a in around {
        let count = a.len() as u32;
        // A closed loop's row has one more entry than the ring has points; `first` counts the ring's.
        let points = if a.last().is_some_and(|v| *v == 1.0) && count > 1 { count - 1 } else { count };
        if s < first + points {
            return column + (s - first);
        }
        first += points;
        column += count;
    }
    0
}

/// Built-in section `choice`, from 0 in the order of Max's list, at the sizes a new Sweep gives it
/// (read back from batch Max): Angle, Bar, Channel, Cylinder, Half Round, Pipe, Quarter Round, Tee,
/// Tube, Wide Flange, Egg, Ellipse.
pub fn built_in(choice: usize) -> Option<Shape> {
    let splines = match choice {
        0 => vec![builders::angle(6.0, 4.0, 0.5, 0.0, 0.5, false, 0.0)],
        1 => vec![super::rectangle(6.0, 6.0, 0.0)],
        2 => vec![builders::channel(12.0, 4.0, 0.5, 0.0, 0.5, false)],
        3 => vec![super::circle(3.0)],
        4 => vec![builders::arc(3.0, 0.0, 180.0, true, false)],
        5 => builders::donut(3.0, 2.5),
        6 => vec![builders::arc(3.0, 0.0, 90.0, true, false)],
        7 => vec![builders::tee(12.0, 6.0, 0.5, 0.5)],
        8 => builders::walled_rectangle(6.0, 6.0, 0.5, 0.8, 0.0, true),
        9 => vec![builders::wide_flange(14.0, 8.0, 0.5, 0.5)],
        10 => builders::egg(15.0, 10.0, Some(0.5), 0.0),
        11 => builders::ellipse(35.0, 25.0, None),
        _ => return None,
    };
    Some(Shape { splines, interpolation: Interpolation { steps: 6, optimize: true }, render: None })
}
