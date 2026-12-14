//! Array: copies of the mesh on a grid, around a circle or along a spline, as 3ds Max's Array modifier
//! (2022 on). Evidence: probes of Max 2027 on a 20 × 10 × 5 box (array-2027): every copy is the
//! whole mesh, the first where the original was, in order (X fastest, then Y, then Z; radial copies
//! ring after ring; along a spline from its start).
//!
//! - **Grid**: each axis's step is `offset` times the mesh's size along it plus `spacing`
//!   (Distribution Offset), or the Width, Length or Height divided over the copies (Fit). Centre
//!   puts the grid's middle on the pivot; Strength scales the steps; World Rotation turns the whole
//!   grid, copies and steps alike, about the pivot.
//! - **Radial**: copies round the axis through the pivot, the first `arrayRadius` out along X for
//!   the Z axis (Y for X, Z for Y), turning the positive way: a full turn over the count, or Start to
//!   End Angle with both ends taken (a full turn or more is spread as a whole turn). Each copy turns
//!   with its place by Orientation's share. Rings go out by `offsetRings` times the mesh's size that
//!   way plus `spacingRings`; rows go along the axis the same way.
//! - **Spline**: copies along the spline's first line, +X (or the Spline Axis) along it and +Z kept
//!   up (a frame carried along without spinning), turned Axial Angle about it; at a corner, the
//!   average of the two directions. Divide Evenly (both ends taken on an open spline), Spacing
//!   (`offsetX` times the size along the axis, plus `spacingX`), Fill (as many such steps as fit), or
//!   one at each knot. Percent moves every copy along by a share of the length: past the end they
//!   wrap round to the start, or with Percent Type Extend carry on straight.
//!
//! Each copy is first scaled (percent), turned (Local Rotation, X then Y then Z) and moved (Position)
//! about its own pivot: the same for every copy (Uniform), `i` times the change for copy `i`
//! (Incremental; a turn is `i + 1` times, as Max does it), or every other copy (Alternate).
//!
//! Ours, not Max's: the variation (`randomizationPosition*`, `randomizationRotation*`,
//! `randomizationScale*`, `remove`) draws from our own seeded sequence, so a seed gives the same
//! copies every time but not the copies Max's seed gives. Max's Surface and Phyllotaxis types, its
//! per-element mode, material ids and UV options are not built.

#[cfg(feature = "json")]
use super::params::Settings;
use super::params::{self, ModifierSpec, SelectionUse};
use crate::Mesh;
use crate::shapes::Shape;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrayType {
    Grid,
    Radial,
    Spline,
}

/// How a per-copy change is spread over the copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spread {
    Uniform,
    Incremental,
    Alternate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplineDistribution {
    Evenly,
    Spacing,
    Fill,
    Knots,
}

/// An Array's settings. Angles are radians, shares (percent in JSON) fractions.
#[derive(Debug, Clone, PartialEq)]
pub struct Array {
    pub kind: ArrayType,
    // Grid.
    pub fit: bool,
    pub counts: [usize; 3],
    pub offsets: [f32; 3],
    pub spacings: [f32; 3],
    /// Width, Length, Height: what Fit spreads the copies over.
    pub sizes: [f32; 3],
    pub center: bool,
    pub strength: f32,
    pub world_rotation: [f32; 3],
    // Radial.
    pub radial_axis: usize,
    pub radial_count: usize,
    pub radius: f32,
    pub angles: Option<(f32, f32)>,
    pub orientation: f32,
    pub rings: usize,
    pub offset_rings: f32,
    pub spacing_rings: f32,
    pub rows: usize,
    pub offset_rows: f32,
    pub spacing_rows: f32,
    // Spline.
    pub spline: Option<Shape>,
    /// The node the spline was picked from, by name, for an editor that keeps the pick live (the engine reads only
    /// `spline`).
    pub spline_node: Option<String>,
    pub spline_distribution: SplineDistribution,
    /// The mesh's axis laid along the spline (0 X, 1 Y, 2 Z).
    pub spline_axis: usize,
    pub flip: bool,
    pub axial_angle: f32,
    pub percent: f32,
    /// Past the end: carry on straight (Max's Percent Type Extend) rather than wrap round.
    pub extend: bool,
    // Each copy.
    pub scale: [f32; 3],
    pub scale_spread: Spread,
    pub position: [f32; 3],
    pub position_spread: Spread,
    pub rotation: [f32; 3],
    pub rotation_spread: Spread,
    // Variation, ours.
    pub seed: u32,
    pub jitter_position: [f32; 3],
    pub jitter_rotation: [f32; 3],
    pub jitter_scale: [f32; 3],
    pub remove: f32,
}

type Matrix = [[f32; 3]; 4];

fn apply(m: &Matrix, p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|j| p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + m[3][j])
}

/// `a` then `b`.
fn then(a: &Matrix, b: &Matrix) -> Matrix {
    let mut out = [[0.0; 3]; 4];
    for (r, row) in a.iter().enumerate() {
        let shift = if r == 3 { b[3] } else { [0.0; 3] };
        out[r] = [0, 1, 2].map(|j| row[0] * b[0][j] + row[1] * b[1][j] + row[2] * b[2][j] + shift[j]);
    }
    out
}

const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]];

fn translation(t: [f32; 3]) -> Matrix {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], t]
}

/// A turn of `angle` about axis `k` (0 X, 1 Y, 2 Z), the positive way.
fn turn(k: usize, angle: f32) -> Matrix {
    let (s, c) = angle.sin_cos();
    let mut m = IDENTITY;
    let (a, b) = ((k + 1) % 3, (k + 2) % 3);
    m[a][a] = c;
    m[a][b] = s;
    m[b][a] = -s;
    m[b][b] = c;
    m
}

/// X, then Y, then Z.
fn euler(r: [f32; 3]) -> Matrix {
    then(&then(&turn(0, r[0]), &turn(1, r[1])), &turn(2, r[2]))
}

fn scaling(s: [f32; 3]) -> Matrix {
    [[s[0], 0.0, 0.0], [0.0, s[1], 0.0], [0.0, 0.0, s[2]], [0.0; 3]]
}

/// A share in [0, 1) from the seed, the copy and what it is for.
fn draw(seed: u32, copy: usize, what: u32) -> f32 {
    // Each input mixed in turn (SplitMix64's finaliser), so no two of them share bits.
    let mix = |mut x: u64| {
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^ (x >> 31)
    };
    let x = mix(mix(mix(u64::from(seed) ^ 0x9e37_79b9_7f4a_7c15) ^ copy as u64) ^ u64::from(what));
    (x >> 40) as f32 / (1u64 << 24) as f32
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn unit(a: [f32; 3]) -> [f32; 3] {
    let l = dot(a, a).sqrt();
    if l > 0.0 { a.map(|c| c / l) } else { a }
}

/// A polyline walked by distance: each point's distance from the start, each segment's direction and
/// the up carried to it.
struct Walk {
    points: Vec<[f32; 3]>,
    at: Vec<f32>,
    tangents: Vec<[f32; 3]>,
    ups: Vec<[f32; 3]>,
}

impl Walk {
    fn new(mut points: Vec<[f32; 3]>) -> Option<Walk> {
        points.dedup_by(|a, b| dot(sub(*a, *b), sub(*a, *b)) < 1e-12);
        if points.len() < 2 {
            return None;
        }
        let mut at = vec![0.0];
        let tangents: Vec<[f32; 3]> = points.windows(2).map(|w| unit(sub(w[1], w[0]))).collect();
        for w in points.windows(2) {
            at.push(at.last().unwrap() + dot(sub(w[1], w[0]), sub(w[1], w[0])).sqrt());
        }
        // Up starts as Z held square to the first direction (X when the spline starts along Z), then is
        // turned from each segment to the next by the turn between their directions.
        let first = tangents[0];
        let mut up = sub([0.0, 0.0, 1.0], first.map(|c| c * first[2]));
        if dot(up, up) < 1e-8 {
            up = sub([1.0, 0.0, 0.0], first.map(|c| c * first[0]));
        }
        up = unit(up);
        let mut ups = vec![up];
        for k in 1..tangents.len() {
            let (a, b) = (tangents[k - 1], tangents[k]);
            let axis = cross(a, b);
            let sine = dot(axis, axis).sqrt();
            if sine > 1e-7 {
                let axis = axis.map(|c| c / sine);
                let cosine = dot(a, b);
                // Rodrigues: up turned about `axis` by the angle from a to b.
                let u = up;
                let k_cross = cross(axis, u);
                let k_dot = dot(axis, u);
                up = unit([0, 1, 2].map(|j| u[j] * cosine + k_cross[j] * sine + axis[j] * k_dot * (1.0 - cosine)));
            }
            ups.push(up);
        }
        Some(Walk { points, at, tangents, ups })
    }
    fn length(&self) -> f32 {
        *self.at.last().unwrap()
    }
    /// Whether `s` falls on a point where the walk turns.
    fn at_corner(&self, s: f32) -> bool {
        let eps = 1e-4 * self.length().max(1.0);
        (1..self.tangents.len()).any(|k| (self.at[k] - s).abs() < eps && dot(self.tangents[k - 1], self.tangents[k]) < 1.0 - 1e-6)
    }
    /// Where the walk is at `s`, which way it goes and which way is up; past the end, straight on.
    fn frame(&self, s: f32) -> ([f32; 3], [f32; 3], [f32; 3]) {
        let last = self.tangents.len() - 1;
        let eps = 1e-4 * self.length().max(1.0);
        if s >= self.length() - eps {
            let end = *self.points.last().unwrap();
            return ([0, 1, 2].map(|j| end[j] + self.tangents[last][j] * (s - self.length())), self.tangents[last], self.ups[last]);
        }
        let k = self.at.partition_point(|&a| a <= s).saturating_sub(1).min(last);
        // At a point between two segments, the two directions' average.
        let (tangent, up) = if k > 0 && (s - self.at[k]).abs() < eps {
            (unit([0, 1, 2].map(|j| self.tangents[k - 1][j] + self.tangents[k][j])), unit([0, 1, 2].map(|j| self.ups[k - 1][j] + self.ups[k][j])))
        } else if k < last && (self.at[k + 1] - s).abs() < eps {
            (unit([0, 1, 2].map(|j| self.tangents[k][j] + self.tangents[k + 1][j])), unit([0, 1, 2].map(|j| self.ups[k][j] + self.ups[k + 1][j])))
        } else {
            (self.tangents[k], self.ups[k])
        };
        let t = (s - self.at[k]) / (self.at[k + 1] - self.at[k]).max(1e-12);
        let (a, b) = (self.points[k], self.points[k + 1]);
        (([0, 1, 2]).map(|j| a[j] + (b[j] - a[j]) * t), tangent, unit(sub(up, tangent.map(|c| c * dot(up, tangent)))))
    }
}

impl Array {
    /// Copy `i`'s own change about its pivot, before it is placed.
    fn own(&self, i: usize) -> Matrix {
        let times = |spread: Spread, turn: bool| -> f32 {
            match spread {
                Spread::Uniform => 1.0,
                Spread::Incremental => i as f32 + if turn { 1.0 } else { 0.0 },
                Spread::Alternate => (i % 2) as f32,
            }
        };
        let ts = times(self.scale_spread, false);
        let mut scale = self.scale.map(|s| 1.0 + (s - 1.0) * ts);
        let tr = times(self.rotation_spread, true);
        let mut rotation = self.rotation.map(|r| r * tr);
        let tp = times(self.position_spread, false);
        let mut position = self.position.map(|p| p * tp);
        for k in 0..3 {
            let jitter = |amount: f32, what: u32| if amount == 0.0 { 0.0 } else { amount * (2.0 * draw(self.seed, i, what) - 1.0) };
            position[k] += jitter(self.jitter_position[k], k as u32);
            rotation[k] += jitter(self.jitter_rotation[k], 3 + k as u32);
            scale[k] += jitter(self.jitter_scale[k], 6 + k as u32);
        }
        then(&then(&scaling(scale), &euler(rotation)), &translation(position))
    }

    /// Each copy's placement, in order, and whether a copy sits on a corner of the spline.
    fn placements(&self, size: [f32; 3]) -> (Vec<Matrix>, bool) {
        let mut corner = false;
        let placed = match self.kind {
            ArrayType::Grid => {
                let steps: [f32; 3] = [0, 1, 2].map(|k| {
                    let n = self.counts[k].max(1);
                    let step = if self.fit { if n > 1 { self.sizes[k] / (n - 1) as f32 } else { 0.0 } } else { self.offsets[k] * size[k] + self.spacings[k] };
                    step * self.strength
                });
                let middle: [f32; 3] = [0, 1, 2].map(|k| if self.center { steps[k] * (self.counts[k].max(1) - 1) as f32 / 2.0 } else { 0.0 });
                let world = euler(self.world_rotation);
                let mut out = Vec::new();
                for z in 0..self.counts[2].max(1) {
                    for y in 0..self.counts[1].max(1) {
                        for x in 0..self.counts[0].max(1) {
                            let at = [x as f32 * steps[0] - middle[0], y as f32 * steps[1] - middle[1], z as f32 * steps[2] - middle[2]];
                            out.push(then(&translation(at), &world));
                        }
                    }
                }
                out
            }
            ArrayType::Radial => {
                let axis = self.radial_axis.min(2);
                let out_dir = (axis + 1) % 3;
                let n = self.radial_count.max(1);
                let (start, step) = match self.angles {
                    Some((from, to)) => {
                        let span = to - from;
                        // A full turn or more is spread as one whole turn, the way the span runs (ours: not checked past 360°).
                        let whole = span.abs() >= std::f32::consts::TAU - 1e-4;
                        let step = if whole {
                            std::f32::consts::TAU.copysign(span) / n as f32
                        } else if n == 1 {
                            0.0
                        } else {
                            span / (n - 1) as f32
                        };
                        (from, step)
                    }
                    None => (0.0, std::f32::consts::TAU / n as f32),
                };
                let mut out = Vec::new();
                for row in 0..self.rows.max(1) {
                    for ring in 0..self.rings.max(1) {
                        let radius = self.radius + ring as f32 * (self.offset_rings * size[out_dir] + self.spacing_rings);
                        let along = row as f32 * (self.offset_rows * size[axis] + self.spacing_rows);
                        let mut place = [0.0; 3];
                        place[out_dir] = radius;
                        place[axis] = along;
                        for k in 0..n {
                            let angle = start + step * k as f32;
                            let spin = turn(axis, angle * self.orientation);
                            let at = apply(&turn(axis, angle), place);
                            out.push(then(&spin, &translation(at)));
                        }
                    }
                }
                out
            }
            ArrayType::Spline => {
                let Some(shape) = &self.spline else { return (vec![IDENTITY], false) };
                let Some(spline) = shape.splines.first() else { return (vec![IDENTITY], false) };
                let mut points = spline.points(shape.interpolation);
                if spline.closed
                    && let Some(&first) = points.first()
                {
                    points.push(first);
                }
                let mut knots: Vec<[f32; 3]> = spline.knots.iter().map(|k| k.point).collect();
                if self.flip {
                    points.reverse();
                    knots.reverse();
                }
                let Some(walk) = Walk::new(points) else { return (vec![IDENTITY], false) };
                let length = walk.length();
                let axis = self.spline_axis.min(2);
                let step = self.offsets[0] * size[axis] + self.spacings[0];
                let n = self.counts[0].max(1);
                let mut at: Vec<f32> = match self.spline_distribution {
                    SplineDistribution::Evenly => {
                        let parts = if spline.closed { n } else { n.saturating_sub(1).max(1) };
                        (0..n).map(|i| length * i as f32 / parts as f32).collect()
                    }
                    SplineDistribution::Spacing => (0..n).map(|i| i as f32 * step).collect(),
                    SplineDistribution::Fill => {
                        // As many copies as steps fit, plus one; on an open spline the last is moved to its end
                        // (array-2027's ArraySplineFill: steps of 30 along 200 give 0 to 150, then 200).
                        let fit = if step > 0.0 { (length / step + 1e-4).floor() as usize + 1 } else { 1 };
                        let mut at: Vec<f32> = (0..fit).map(|i| i as f32 * step).collect();
                        if !spline.closed && fit > 1 {
                            at[fit - 1] = length;
                        } else if spline.closed && fit > 1 && at[fit - 1] >= length - 1e-4 * length.max(1.0) {
                            // Round a closed spline the last step lands back on the first copy (ours: not checked against Max).
                            at.pop();
                        }
                        at
                    }
                    SplineDistribution::Knots => knots
                        .iter()
                        .map(|k| {
                            let near =
                                walk.points.iter().enumerate().min_by(|a, b| dot(sub(*a.1, *k), sub(*a.1, *k)).total_cmp(&dot(sub(*b.1, *k), sub(*b.1, *k))));
                            near.map_or(0.0, |(i, _)| walk.at[i])
                        })
                        .collect(),
                };
                for s in &mut at {
                    *s += self.percent * length;
                    // Wrap takes a copy past either end round to the other.
                    if !self.extend && length > 0.0 && (*s > length + 1e-4 * length || *s < -1e-4 * length) {
                        *s = s.rem_euclid(length);
                    }
                }
                let axial = turn(axis, self.axial_angle);
                at.iter()
                    .map(|&s| {
                        corner |= walk.at_corner(s);
                        let (point, t, u) = walk.frame(s);
                        let side = cross(u, t);
                        let neg = side.map(|c| -c);
                        // The mesh's axis along the spline; its other two keep a right-handed frame with Z up.
                        let rows = match axis {
                            0 => [t, side, u],
                            1 => [neg, t, u],
                            _ => [u, neg, t],
                        };
                        then(&axial, &[rows[0], rows[1], rows[2], point])
                    })
                    .collect()
            }
        };
        (placed, corner)
    }

    pub fn apply(&self, mesh: &mut Mesh) -> Option<&'static str> {
        if mesh.positions.is_empty() {
            return None;
        }
        let (low, high) = mesh.bounds();
        let size = [0, 1, 2].map(|k| high[k] - low[k]);
        let source = mesh.clone();
        let count = source.positions.len() as u32;
        let polygons = source.polygons.len();
        let (placements, corner) = self.placements(size);
        let mut out = Mesh::new(Vec::new(), Vec::new());
        out.uvs = source.uvs.as_ref().map(|m| crate::MapChannel { coords: m.coords.clone(), faces: Vec::new() });
        out.channels = source.channels.iter().map(|(n, m)| (*n, crate::MapChannel { coords: m.coords.clone(), faces: Vec::new() })).collect();
        let mut made = 0u32;
        for (i, place) in placements.iter().enumerate() {
            if self.remove > 0.0 && draw(self.seed, i, 9) < self.remove {
                continue;
            }
            let m = then(&self.own(i), place);
            let det = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
                + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
            let inside_out = det < 0.0;
            let shift = made * count;
            out.positions.extend(source.positions.iter().map(|&p| apply(&m, p)));
            for polygon in &source.polygons {
                let mut p: Vec<u32> = polygon.iter().map(|&v| v + shift).collect();
                if inside_out {
                    p.reverse();
                }
                out.polygons.push(p);
            }
            for (to, from) in out.maps_mut().zip(source.maps()) {
                for f in 0..polygons {
                    let mut face = from.faces.get(f).cloned().unwrap_or_default();
                    if inside_out {
                        face.reverse();
                    }
                    to.faces.push(face);
                }
            }
            if !source.materials.is_empty() {
                out.materials.extend_from_slice(&source.materials);
            }
            if !source.smoothing.is_empty() {
                out.smoothing.extend_from_slice(&source.smoothing);
            }
            made += 1;
        }
        *mesh = out;
        if self.kind == ArrayType::Spline && self.spline.is_none() {
            return Some("No spline is given: the mesh is left as it is, as Max leaves it.");
        }
        if corner {
            return Some(
                "approximate: a copy on a corner of the spline is turned halfway between its two directions; Max turns it a little more (45.03° at a right angle)",
            );
        }
        None
    }
}

const TYPES: &[&str] = &["grid", "radial", "spline"];
const DISTRIBUTIONS: &[&str] = &["fit", "offset"];
const SPLINE_DISTRIBUTIONS: &[&str] = &["evenly", "spacing", "fill", "knots"];
const SPREADS: &[&str] = &["uniform", "incremental", "alternate"];
const PERCENT_TYPES: &[&str] = &["extend", "wrap"];

const PARAMETERS: &[params::Parameter] = &[
    params::choice("arrayType", "Type", TYPES, "grid").hint("Max's Surface and Phyllotaxis are not built"),
    params::choice("distributionMethod", "Distribution", DISTRIBUTIONS, "offset")
        .hint("Fit spreads the copies over Width, Length and Height; Offset steps by the mesh's size"),
    params::integer("countX", "Count X", 5.0, 1.0, 10000.0),
    params::integer("countY", "Count Y", 1.0, 1.0, 10000.0),
    params::integer("countZ", "Count Z", 1.0, 1.0, 10000.0),
    params::number("offsetX", "Offset X", 1.0).hint("Steps in the mesh's own size along X"),
    params::number("offsetY", "Offset Y", 1.0),
    params::number("offsetZ", "Offset Z", 1.0),
    params::number("spacingX", "Spacing X", 0.0).length(),
    params::number("spacingY", "Spacing Y", 0.0).length(),
    params::number("spacingZ", "Spacing Z", 0.0).length(),
    params::number("width", "Width", 1.0).length().hint("What Fit spreads the copies over along X"),
    params::number("length", "Length", 1.0).length().hint("Along Y"),
    params::number("height", "Height", 1.0).length().hint("Along Z"),
    params::boolean("center", "Center", false),
    params::number("strength", "Strength", 100.0).hint("Percent of the grid's steps"),
    params::number("worldRotationX", "World Rotation X", 0.0).degrees(),
    params::number("worldRotationY", "World Rotation Y", 0.0).degrees(),
    params::number("worldRotationZ", "World Rotation Z", 0.0).degrees(),
    params::choice("radialAxis", "Axis", params::AXES, "z"),
    params::integer("radialCount", "Count", 5.0, 1.0, 10000.0),
    params::number("arrayRadius", "Radius", 0.0).length(),
    params::boolean("useStartEndAngle", "Start/End Angle", false),
    params::number("startAngle", "Start Angle", 0.0).degrees(),
    params::number("endAngle", "End Angle", 360.0).degrees(),
    params::number("orientation", "Orientation", 100.0).hint("Percent of its place's turn each copy takes"),
    params::integer("rings", "Rings", 1.0, 1.0, 10000.0),
    params::number("offsetRings", "Ring Offset", 1.0),
    params::number("spacingRings", "Ring Spacing", 0.0).length(),
    params::integer("rows", "Rows", 1.0, 1.0, 10000.0),
    params::number("offsetRows", "Row Offset", 1.0),
    params::number("spacingRows", "Row Spacing", 0.0).length(),
    params::shape("referenceSpline", "Spline").hint("The spline's shape in the stack's space (as `shapePoints` and `fromShape` take one): Max's picked spline"),
    params::choice("splineDistributionMethod", "Distribution", SPLINE_DISTRIBUTIONS, "evenly")
        .hint("Spacing and Fill step by Offset X and Spacing X; Count X copies for Evenly and Spacing"),
    params::boolean("useSplineAxis", "Spline Axis", false),
    params::choice("splineAxis", "Axis", params::AXES, "x").hint("The mesh's axis laid along the spline, with Spline Axis on"),
    params::boolean("flip", "Flip", false),
    params::number("splineAxialAngle", "Axial Angle", 0.0).degrees(),
    params::number("splinePercentAmount", "Percent", 0.0),
    params::choice("splinePercentType", "Percent Type", PERCENT_TYPES, "wrap"),
    params::number("scaleX", "Scale X", 100.0),
    params::number("scaleY", "Scale Y", 100.0),
    params::number("scaleZ", "Scale Z", 100.0),
    params::choice("scaleMethod", "Scale", SPREADS, "uniform").hint("Max's Grid, Radial and Spline Scale method, for the type in use"),
    params::number("posx", "Position X", 0.0).length(),
    params::number("posy", "Position Y", 0.0).length(),
    params::number("posz", "Position Z", 0.0).length(),
    params::choice("positionMethod", "Position", SPREADS, "uniform"),
    params::number("localRotationX", "Local Rotation X", 0.0).degrees(),
    params::number("localRotationY", "Local Rotation Y", 0.0).degrees(),
    params::number("localRotationZ", "Local Rotation Z", 0.0).degrees(),
    params::choice("localRotationMethod", "Local Rotation", SPREADS, "uniform"),
    params::integer("seed", "Seed", 12345.0, 0.0, 4294967295.0).hint("Ours: the variation's own sequence, not Max's"),
    params::number("randomizationPositionX", "Random Position X", 0.0).length(),
    params::number("randomizationPositionY", "Random Position Y", 0.0).length(),
    params::number("randomizationPositionZ", "Random Position Z", 0.0).length(),
    params::number("randomizationRotationX", "Random Rotation X", 0.0).degrees(),
    params::number("randomizationRotationY", "Random Rotation Y", 0.0).degrees(),
    params::number("randomizationRotationZ", "Random Rotation Z", 0.0).degrees(),
    params::number("randomizationScaleX", "Random Scale X", 0.0).hint("Percent either way"),
    params::number("randomizationScaleY", "Random Scale Y", 0.0),
    params::number("randomizationScaleZ", "Random Scale Z", 0.0),
    params::number("remove", "Remove", 0.0).range(0.0, 100.0).hint("Percent of the copies left out"),
];

pub const SPEC: ModifierSpec = ModifierSpec {
    name: "array",
    label: "Array",
    parameters: PARAMETERS,
    selection: SelectionUse::Whole,
    topology: true,
    note: Some(
        "Copies of the mesh on a grid, round a circle or along `referenceSpline` (a shape given inline, in the stack's space). Variation is seeded by our own sequence, not Max's.",
    ),
};

#[cfg(feature = "json")]
impl Array {
    pub fn from_json(s: &Settings) -> Result<Array, String> {
        let spread = |name: &str| [Spread::Uniform, Spread::Incremental, Spread::Alternate][s.choice(name)];
        let spline = match s.value.get("referenceSpline").filter(|v| !v.is_null()) {
            Some(v) => Some(Shape::from_json(v)?),
            None => None,
        };
        let deg = |name: &str| s.number(name).to_radians();
        Ok(Array {
            kind: [ArrayType::Grid, ArrayType::Radial, ArrayType::Spline][s.choice("arrayType")],
            fit: s.choice("distributionMethod") == 0,
            counts: [s.count("countX"), s.count("countY"), s.count("countZ")],
            offsets: [s.number("offsetX"), s.number("offsetY"), s.number("offsetZ")],
            spacings: [s.number("spacingX"), s.number("spacingY"), s.number("spacingZ")],
            sizes: [s.number("width"), s.number("length"), s.number("height")],
            center: s.flag("center"),
            strength: s.number("strength") / 100.0,
            world_rotation: [deg("worldRotationX"), deg("worldRotationY"), deg("worldRotationZ")],
            radial_axis: s.choice("radialAxis"),
            radial_count: s.count("radialCount"),
            radius: s.number("arrayRadius"),
            angles: s.flag("useStartEndAngle").then(|| (deg("startAngle"), deg("endAngle"))),
            orientation: s.number("orientation") / 100.0,
            rings: s.count("rings"),
            offset_rings: s.number("offsetRings"),
            spacing_rings: s.number("spacingRings"),
            rows: s.count("rows"),
            offset_rows: s.number("offsetRows"),
            spacing_rows: s.number("spacingRows"),
            spline,
            spline_node: s.value.get("referenceSplineNode").and_then(serde_json::Value::as_str).map(str::to_string),
            spline_distribution: [SplineDistribution::Evenly, SplineDistribution::Spacing, SplineDistribution::Fill, SplineDistribution::Knots]
                [s.choice("splineDistributionMethod")],
            spline_axis: if s.flag("useSplineAxis") { s.choice("splineAxis") } else { 0 },
            flip: s.flag("flip"),
            axial_angle: deg("splineAxialAngle"),
            percent: s.number("splinePercentAmount") / 100.0,
            extend: s.choice("splinePercentType") == 0,
            scale: [s.number("scaleX") / 100.0, s.number("scaleY") / 100.0, s.number("scaleZ") / 100.0],
            scale_spread: spread("scaleMethod"),
            position: [s.number("posx"), s.number("posy"), s.number("posz")],
            position_spread: spread("positionMethod"),
            rotation: [deg("localRotationX"), deg("localRotationY"), deg("localRotationZ")],
            rotation_spread: spread("localRotationMethod"),
            seed: s.number("seed") as u32,
            jitter_position: [s.number("randomizationPositionX"), s.number("randomizationPositionY"), s.number("randomizationPositionZ")],
            jitter_rotation: [deg("randomizationRotationX"), deg("randomizationRotationY"), deg("randomizationRotationZ")],
            jitter_scale: [s.number("randomizationScaleX") / 100.0, s.number("randomizationScaleY") / 100.0, s.number("randomizationScaleZ") / 100.0],
            remove: s.number("remove") / 100.0,
        })
    }

    pub fn to_json(&self) -> serde_json::Value {
        let spread = |s: Spread| ["uniform", "incremental", "alternate"][s as usize];
        let deg = |r: f32| r.to_degrees();
        let pairs: Vec<(&str, serde_json::Value)> = vec![
            ("type", serde_json::json!("array")),
            ("arrayType", serde_json::json!(TYPES[self.kind as usize])),
            ("distributionMethod", serde_json::json!(if self.fit { "fit" } else { "offset" })),
            ("countX", serde_json::json!(self.counts[0])),
            ("countY", serde_json::json!(self.counts[1])),
            ("countZ", serde_json::json!(self.counts[2])),
            ("offsetX", serde_json::json!(self.offsets[0])),
            ("offsetY", serde_json::json!(self.offsets[1])),
            ("offsetZ", serde_json::json!(self.offsets[2])),
            ("spacingX", serde_json::json!(self.spacings[0])),
            ("spacingY", serde_json::json!(self.spacings[1])),
            ("spacingZ", serde_json::json!(self.spacings[2])),
            ("width", serde_json::json!(self.sizes[0])),
            ("length", serde_json::json!(self.sizes[1])),
            ("height", serde_json::json!(self.sizes[2])),
            ("center", serde_json::json!(self.center)),
            ("strength", serde_json::json!(self.strength * 100.0)),
            ("worldRotationX", serde_json::json!(deg(self.world_rotation[0]))),
            ("worldRotationY", serde_json::json!(deg(self.world_rotation[1]))),
            ("worldRotationZ", serde_json::json!(deg(self.world_rotation[2]))),
            ("radialAxis", serde_json::json!(params::AXES[self.radial_axis])),
            ("radialCount", serde_json::json!(self.radial_count)),
            ("arrayRadius", serde_json::json!(self.radius)),
            ("useStartEndAngle", serde_json::json!(self.angles.is_some())),
            ("startAngle", serde_json::json!(deg(self.angles.map_or(0.0, |a| a.0)))),
            ("endAngle", serde_json::json!(deg(self.angles.map_or(std::f32::consts::TAU, |a| a.1)))),
            ("orientation", serde_json::json!(self.orientation * 100.0)),
            ("rings", serde_json::json!(self.rings)),
            ("offsetRings", serde_json::json!(self.offset_rings)),
            ("spacingRings", serde_json::json!(self.spacing_rings)),
            ("rows", serde_json::json!(self.rows)),
            ("offsetRows", serde_json::json!(self.offset_rows)),
            ("spacingRows", serde_json::json!(self.spacing_rows)),
            ("referenceSpline", serde_json::json!(self.spline.as_ref().map(Shape::to_json))),
            ("referenceSplineNode", serde_json::json!(self.spline_node)),
            ("splineDistributionMethod", serde_json::json!(SPLINE_DISTRIBUTIONS[self.spline_distribution as usize])),
            ("useSplineAxis", serde_json::json!(self.spline_axis != 0)),
            ("splineAxis", serde_json::json!(params::AXES[self.spline_axis])),
            ("flip", serde_json::json!(self.flip)),
            ("splineAxialAngle", serde_json::json!(deg(self.axial_angle))),
            ("splinePercentAmount", serde_json::json!(self.percent * 100.0)),
            ("splinePercentType", serde_json::json!(if self.extend { "extend" } else { "wrap" })),
            ("scaleX", serde_json::json!(self.scale[0] * 100.0)),
            ("scaleY", serde_json::json!(self.scale[1] * 100.0)),
            ("scaleZ", serde_json::json!(self.scale[2] * 100.0)),
            ("scaleMethod", serde_json::json!(spread(self.scale_spread))),
            ("posx", serde_json::json!(self.position[0])),
            ("posy", serde_json::json!(self.position[1])),
            ("posz", serde_json::json!(self.position[2])),
            ("positionMethod", serde_json::json!(spread(self.position_spread))),
            ("localRotationX", serde_json::json!(deg(self.rotation[0]))),
            ("localRotationY", serde_json::json!(deg(self.rotation[1]))),
            ("localRotationZ", serde_json::json!(deg(self.rotation[2]))),
            ("localRotationMethod", serde_json::json!(spread(self.rotation_spread))),
            ("seed", serde_json::json!(self.seed)),
            ("randomizationPositionX", serde_json::json!(self.jitter_position[0])),
            ("randomizationPositionY", serde_json::json!(self.jitter_position[1])),
            ("randomizationPositionZ", serde_json::json!(self.jitter_position[2])),
            ("randomizationRotationX", serde_json::json!(deg(self.jitter_rotation[0]))),
            ("randomizationRotationY", serde_json::json!(deg(self.jitter_rotation[1]))),
            ("randomizationRotationZ", serde_json::json!(deg(self.jitter_rotation[2]))),
            ("randomizationScaleX", serde_json::json!(self.jitter_scale[0] * 100.0)),
            ("randomizationScaleY", serde_json::json!(self.jitter_scale[1] * 100.0)),
            ("randomizationScaleZ", serde_json::json!(self.jitter_scale[2] * 100.0)),
            ("remove", serde_json::json!(self.remove * 100.0)),
        ];
        serde_json::Value::Object(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }
}

#[cfg(all(test, feature = "json"))]
mod tests {
    use super::*;
    use crate::shapes::{Interpolation, Knot, KnotKind, Spline};

    /// A 20 × 10 × 5 box standing on its pivot, as the probes had it.
    fn boxed() -> Mesh {
        let p = |x: f32, y: f32, z: f32| [x, y, z];
        let positions =
            vec![p(-10., -5., 0.), p(10., -5., 0.), p(-10., 5., 0.), p(10., 5., 0.), p(-10., -5., 5.), p(10., -5., 5.), p(-10., 5., 5.), p(10., 5., 5.)];
        let polygons = vec![vec![0, 2, 3, 1], vec![4, 5, 7, 6], vec![0, 1, 5, 4], vec![1, 3, 7, 5], vec![3, 2, 6, 7], vec![2, 0, 4, 6]];
        Mesh::new(positions, polygons)
    }

    type Copy = ([f32; 3], [f32; 3], [f32; 3]);

    fn run(settings: serde_json::Value) -> Vec<Copy> {
        let mut value = settings;
        value["type"] = "array".into();
        let array = Array::from_json(&Settings { value: &value, spec: &SPEC }).unwrap();
        let mut mesh = boxed();
        array.apply(&mut mesh);
        mesh.positions
            .chunks(8)
            .map(|c| {
                let (lo, hi) = crate::kernel::bounds(c);
                ([0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0), [0, 1, 2].map(|k| hi[k] - lo[k]), c[0])
            })
            .collect()
    }

    fn near(a: [f32; 3], b: [f32; 3]) -> bool {
        (0..3).all(|k| (a[k] - b[k]).abs() < 0.02)
    }

    #[track_caller]
    fn centres(copies: &[Copy], want: &[[f32; 3]]) {
        assert_eq!(copies.len(), want.len(), "{copies:?}");
        for (c, w) in copies.iter().zip(want) {
            assert!(near(c.0, *w), "{:?} not {w:?} in {copies:?}", c.0);
        }
    }

    fn path() -> serde_json::Value {
        let knot = |p: [f32; 3]| Knot { kind: KnotKind::Corner, line: true, point: p, in_handle: p, out_handle: p };
        Shape {
            splines: vec![Spline { closed: false, knots: vec![knot([0.0, 0.0, 0.0]), knot([100.0, 0.0, 0.0]), knot([100.0, 100.0, 0.0])] }],
            interpolation: Interpolation { steps: 6, optimize: true },
            render: None,
        }
        .to_json()
    }

    #[test]
    fn a_grid_steps_by_the_mesh_size_as_max_does() {
        use serde_json::json;
        centres(&run(json!({})), &[[0., 0., 2.5], [20., 0., 2.5], [40., 0., 2.5], [60., 0., 2.5], [80., 0., 2.5]]);
        let grid = run(json!({ "countX": 3, "countY": 2, "countZ": 2 }));
        assert!(near(grid[4].0, [20., 10., 2.5]) && near(grid[6].0, [0., 0., 7.5]), "{grid:?}");
        centres(&run(json!({ "countX": 3, "offsetX": 2 })), &[[0., 0., 2.5], [40., 0., 2.5], [80., 0., 2.5]]);
        centres(&run(json!({ "countX": 3, "spacingX": 7 })), &[[0., 0., 2.5], [27., 0., 2.5], [54., 0., 2.5]]);
        centres(&run(json!({ "countX": 3, "center": true })), &[[-20., 0., 2.5], [0., 0., 2.5], [20., 0., 2.5]]);
        centres(&run(json!({ "countX": 3, "distributionMethod": "fit", "width": 100 })), &[[0., 0., 2.5], [50., 0., 2.5], [100., 0., 2.5]]);
        centres(&run(json!({ "countX": 3, "strength": 50 })), &[[0., 0., 2.5], [10., 0., 2.5], [20., 0., 2.5]]);
        centres(&run(json!({ "countX": 3, "posx": 4, "posz": 3 })), &[[4., 0., 5.5], [24., 0., 5.5], [44., 0., 5.5]]);
        let turned = run(json!({ "countX": 3, "worldRotationZ": 30 }));
        assert!(near(turned[1].0, [17.32, 10., 2.5]) && near(turned[1].1, [22.32, 18.66, 5.]), "{turned:?}");
    }

    #[test]
    fn each_copy_changes_uniformly_incrementally_or_alternately() {
        use serde_json::json;
        let sizes = |v| run(v).iter().map(|c| c.1[0]).collect::<Vec<f32>>();
        let close = |a: Vec<f32>, b: [f32; 3]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.02);
        assert!(close(sizes(json!({ "countX": 3, "scaleX": 50 })), [10., 10., 10.]));
        assert!(close(sizes(json!({ "countX": 3, "scaleX": 50, "scaleMethod": "incremental" })), [20., 10., 0.]));
        assert!(close(sizes(json!({ "countX": 3, "scaleX": 50, "scaleMethod": "alternate" })), [20., 10., 20.]));
        assert!(close(sizes(json!({ "countX": 3, "localRotationZ": 30, "localRotationMethod": "incremental" })), [22.32, 18.66, 10.]));
        centres(&run(json!({ "countX": 3, "posx": 4, "positionMethod": "incremental" })), &[[0., 0., 2.5], [24., 0., 2.5], [48., 0., 2.5]]);
    }

    #[test]
    fn radial_copies_go_round_the_axis_as_max_lays_them() {
        use serde_json::json;
        let r = run(json!({ "arrayType": "radial", "arrayRadius": 50 }));
        centres(&r, &[[50., 0., 2.5], [15.45, 47.55, 2.5], [-40.45, 29.39, 2.5], [-40.45, -29.39, 2.5], [15.45, -47.55, 2.5]]);
        assert!(near(r[1].1, [15.69, 22.11, 5.]), "{r:?}");
        let still = run(json!({ "arrayType": "radial", "arrayRadius": 50, "orientation": 0 }));
        assert!(near(still[1].1, [20., 10., 5.]), "{still:?}");
        let rings = run(json!({ "arrayType": "radial", "arrayRadius": 50, "radialCount": 6, "rings": 2 }));
        assert!(rings.len() == 12 && near(rings[6].0, [70., 0., 2.5]) && near(rings[7].0, [35., 60.62, 2.5]), "{rings:?}");
        let x = run(json!({ "arrayType": "radial", "arrayRadius": 50, "radialAxis": "x" }));
        assert!(near(x[0].0, [0., 50., 2.5]) && near(x[1].0, [0., 13.07, 48.33]), "{x:?}");
        let arc = run(json!({ "arrayType": "radial", "arrayRadius": 50, "useStartEndAngle": true, "startAngle": 10, "endAngle": 100 }));
        assert!(near(arc[0].0, [49.24, 8.682, 2.5]) && near(arc[4].0, [-8.682, 49.24, 2.5]), "{arc:?}");
    }

    #[test]
    fn copies_follow_a_spline_as_max_lays_them() {
        use serde_json::json;
        let along = |more: serde_json::Value| {
            let mut v = json!({ "arrayType": "spline", "referenceSpline": path() });
            for (k, x) in more.as_object().unwrap() {
                v[k] = x.clone();
            }
            run(v)
        };
        let even = along(json!({}));
        centres(&even, &[[0., 0., 2.5], [50., 0., 2.5], [100., 0., 2.5], [100., 50., 2.5], [100., 100., 2.5]]);
        assert!(near(even[2].1, [21.21, 21.21, 5.]) && near(even[3].2, [105., 40., 0.]), "{even:?}");
        assert_eq!(along(json!({ "splineDistributionMethod": "fill" })).len(), 11);
        centres(&along(json!({ "splineDistributionMethod": "knots" })), &[[0., 0., 2.5], [100., 0., 2.5], [100., 100., 2.5]]);
        centres(&along(json!({ "splineDistributionMethod": "spacing" })), &[[0., 0., 2.5], [20., 0., 2.5], [40., 0., 2.5], [60., 0., 2.5], [80., 0., 2.5]]);
        let y = along(json!({ "useSplineAxis": true, "splineAxis": "y" }));
        assert!(near(y[0].1, [10., 20., 5.]) && near(y[0].2, [-5., 10., 0.]), "{y:?}");
        let z = along(json!({ "useSplineAxis": true, "splineAxis": "z" }));
        assert!(near(z[0].0, [2.5, 0., 0.]) && near(z[0].2, [0., 5., -10.]), "{z:?}");
        let flipped = along(json!({ "flip": true }));
        assert!(near(flipped[0].0, [100., 100., 2.5]) && near(flipped[0].2, [95., 110., 0.]), "{flipped:?}");
        let axial = along(json!({ "splineAxialAngle": 90 }));
        assert!(near(axial[0].0, [0., -2.5, 0.]), "{axial:?}");
        assert!(near(along(json!({ "splinePercentAmount": 10 }))[4].0, [20., 0., 2.5]));
        assert!(near(along(json!({ "splinePercentAmount": 10, "splinePercentType": "extend" }))[4].0, [100., 120., 2.5]));
    }

    #[test]
    fn copies_wrap_both_ways_close_a_loop_and_spread_a_long_turn() {
        use serde_json::json;
        let along = |more: serde_json::Value| {
            let mut v = json!({ "arrayType": "spline", "referenceSpline": path() });
            for (k, x) in more.as_object().unwrap() {
                v[k] = x.clone();
            }
            run(v)
        };
        // Percent −10 on the 200-long rail: the first copy wraps round to 180, none before the start.
        let back = along(json!({ "splinePercentAmount": -10 }));
        assert!(near(back[0].0, [100.0, 80.0, 2.5]), "{back:?}");
        // Round a closed square 400 long in steps of 50 (Offset X 2.5 of a 20-wide box): eight copies, not a ninth on the first.
        let knot = |p: [f32; 3]| Knot { kind: KnotKind::Corner, line: true, point: p, in_handle: p, out_handle: p };
        let square = Shape {
            splines: vec![Spline {
                closed: true,
                knots: vec![knot([0.0, 0.0, 0.0]), knot([100.0, 0.0, 0.0]), knot([100.0, 100.0, 0.0]), knot([0.0, 100.0, 0.0])],
            }],
            interpolation: Interpolation { steps: 6, optimize: true },
            render: None,
        };
        assert_eq!(run(json!({ "arrayType": "spline", "referenceSpline": square.to_json(), "splineDistributionMethod": "fill", "offsetX": 2.5 })).len(), 8);
        // 0 to 720° with four copies: spread as one turn, not two on top of each other.
        let turn = run(json!({ "arrayType": "radial", "arrayRadius": 50, "radialCount": 4, "useStartEndAngle": true, "startAngle": 0, "endAngle": 720 }));
        centres(&turn, &[[50.0, 0.0, 2.5], [0.0, 50.0, 2.5], [-50.0, 0.0, 2.5], [0.0, -50.0, 2.5]]);
    }

    #[test]
    fn variation_is_the_same_for_a_seed() {
        use serde_json::json;
        let a = run(json!({ "countX": 20, "randomizationPositionY": 5, "remove": 30, "seed": 7 }));
        let b = run(json!({ "countX": 20, "randomizationPositionY": 5, "remove": 30, "seed": 7 }));
        let c = run(json!({ "countX": 20, "randomizationPositionY": 5, "remove": 30, "seed": 8 }));
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.len() < 20 && a.len() > 5, "{}", a.len());
        assert!(a.iter().all(|c| c.0[1].abs() <= 5.0));
    }
}
