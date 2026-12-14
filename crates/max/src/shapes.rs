//! Shapes: Line and Editable Spline objects read into Bézier splines, and every parametric shape
//! rebuilt from its settings (`open_formats_geometry::shapes`).

use open_formats_geometry::shapes::{self as geometry, Interpolation, Knot, KnotKind, Render, Shape, Spline, builders};

use crate::primitives::Param;
use crate::scene::Scene;

pub mod class_ids {
    /// Editable Spline.
    pub const SPLINE_SHAPE: (u32, u32) = (0x0000_000a, 0);
    pub const LINE: (u32, u32) = (0x0000_1040, 0);
    pub const RECTANGLE: (u32, u32) = (0x0000_1065, 0);
    pub const CIRCLE: (u32, u32) = (0x0000_1999, 0);
    pub const ELLIPSE: (u32, u32) = (0x0000_1097, 0);
    pub const ARC: (u32, u32) = (0x0000_1996, 0);
    pub const DONUT: (u32, u32) = (0x0000_1060, 0);
    pub const NGON: (u32, u32) = (0x0000_1050, 0);
    pub const STAR: (u32, u32) = (0x0000_1995, 0);
    pub const HELIX: (u32, u32) = (0x0000_1994, 0);
    pub const EGG: (u32, u32) = (0x171a_1afe, 0);
    pub const WRECTANGLE: (u32, u32) = (0xd8bf_f66c, 0);
    pub const CHANNEL: (u32, u32) = (0x7dbc_0e96, 0);
    pub const ANGLE: (u32, u32) = (0x9325_7030, 0);
    pub const TEE: (u32, u32) = (0xfaea_d70c, 0);
    pub const WIDE_FLANGE: (u32, u32) = (0xa2b7_2ef6, 0);
    pub const HALF_ROUND: (u32, u32) = (0x0000_1997, 0);
    pub const QUARTER_ROUND: (u32, u32) = (0x0000_1998, 0);
    pub const PIPE: (u32, u32) = (0x0000_199a, 0);
}

const SHAPE_SUPER_CLASS: u32 = 0x40;
const SPLINES: u16 = 0x1010;
const LINE_DATA: u16 = 0x2000;
const SPLINE: u16 = 0x1010;
const KNOT_COUNT: u16 = 0x2900;
const CLOSED: u16 = 0x290d;
const KNOTS: u16 = 0x290a;
const STEPS: u16 = 0x1050;
const OPTIMIZE: u16 = 0x1060;
/// Each knot: kind, segment type (1 straight), a float, then point, in handle and out handle as
/// three `f32`s each, and a `u32`.
const KNOT_SIZE: usize = 52;

impl Scene {
    /// A shape object's splines, its steps and its render settings. An Editable Spline or Line keeps
    /// its splines (`0x1010 → 0x1010` per spline: `0x2900` knot count, `0x290d` closed, `0x290a` the
    /// knots); the others keep only settings, rebuilt by `parametric_shape`.
    pub fn shape(&self, index: usize) -> Option<Shape> {
        let entry = self.class_of(index)?;
        if entry.super_class_id != SHAPE_SUPER_CLASS {
            return None;
        }
        if entry.class_id != class_ids::SPLINE_SHAPE && entry.class_id != class_ids::LINE {
            return self.parametric_shape(index, entry.class_id);
        }
        // A Line keeps the same data one level down, inside `0x2000` (AI35's lamp cable).
        let object = self.object(index)?;
        let container = match object.child(SPLINES) {
            Some(c) => c,
            None => object.child(LINE_DATA)?.child(SPLINES)?,
        };
        let u32_of =
            |chunk: Option<&crate::Chunk>| chunk.and_then(|c| c.data(self.bytes())).and_then(|d| d.get(..4)).map(|d| u32::from_le_bytes(d.try_into().unwrap()));
        let mut splines = Vec::new();
        for spline in container.children().iter().filter(|c| c.id == SPLINE && !c.children().is_empty()) {
            let count = u32_of(spline.child(KNOT_COUNT)).unwrap_or(0) as usize;
            let closed = u32_of(spline.child(CLOSED)).unwrap_or(0) != 0;
            let data = spline.child(KNOTS).and_then(|c| c.data(self.bytes()))?;
            let knots: Vec<Knot> = data.as_chunks::<KNOT_SIZE>().0.iter().take(count).map(|b| knot(b)).collect();
            if knots.len() == count {
                splines.push(Spline { closed, knots });
            }
        }
        let steps = u32_of(container.child(STEPS)).unwrap_or(6) as usize;
        let optimize = u32_of(container.child(OPTIMIZE)).unwrap_or(1) != 0;
        Some(Shape { splines, interpolation: Interpolation { steps: steps.min(100), optimize }, render: self.render_settings(index) })
    }

    /// A shape's render settings: the older ParamBlock at reference 0 (0 thickness, 1 sides, 2
    /// angle in degrees, 6 renderable), when it renders.
    fn render_settings(&self, index: usize) -> Option<Render> {
        let params = self.reference(index, 0).and_then(|r| self.param_block(r)).unwrap_or_default();
        let by_id = |i: u16| params.iter().find(|p| p.index == i);
        by_id(6).is_some_and(|p| p.int() != 0).then(|| Render {
            thickness: by_id(0).map_or(1.0, Param::float),
            sides: by_id(1).map_or(12, |p| p.int().max(3) as usize),
            angle: by_id(2).map_or(0.0, |p| p.float().to_radians()),
        })
    }

    /// A shape kept only as settings, rebuilt. Reference 0 is its render block; its size and steps
    /// are at references 1 and 2 (older ParamBlocks: Rectangle 0 length, 1 width, 2 corner radius;
    /// Circle 0 radius; Arc 0 radius, 1 from, 2 to, 3 pie, 4 reverse; Donut 0 and 1 radii; NGon 0
    /// radius, 1 sides, 2 circular, 3 corner radius, 4 scribe; Star 0 and 1 radii, 2 points, 3
    /// distort, 4 and 5 fillets; Helix 0 and 1 radii, 2 height, 3 turns, 4 bias, 5 direction, and no
    /// steps), or the other way round with a ParamBlock2 (Ellipse's stays at 1: 0 length, 1 width, 2
    /// thickness, 3 outline; Egg 0 outline, 1 length, 2 width, 3 thickness, 4 angle; the extended
    /// splines 0 length, 1 width, 2 thickness, Walled Rectangle's, Channel's and Angle's 3 sync, 4
    /// and 5 radii, Angle's 6 edge fillet, Tee's and Wide Flange's 3 radius). Evidence: shapes-2027.
    fn parametric_shape(&self, index: usize, class: (u32, u32)) -> Option<Shape> {
        use class_ids as c;
        // A ParamBlock2 is the size wherever it sits; the steps are then the three-entry older block.
        const PARAM_BLOCK2: (u32, u32) = (0x82, 0);
        let references = self.references(index);
        let block2 = references.iter().map(|&(_, r)| r).find(|&r| self.class_of(r).is_some_and(|k| k.class_id == PARAM_BLOCK2));
        let (size_at, steps_at) = match block2 {
            Some(b) => (b, references.iter().map(|&(_, r)| r).find(|&r| r != b && self.param_block(r).is_some_and(|p| p.len() == 3))),
            None if class == c::HELIX => (self.reference(index, 1)?, None),
            None => (self.reference(index, 1)?, self.reference(index, 2)),
        };
        let size = self.param_block(size_at)?;
        let float = |i: u16| size.iter().find(|p| p.index == i).map_or(0.0, Param::float);
        let int = |i: u16| size.iter().find(|p| p.index == i).map_or(0, Param::int);
        let on = |i: u16| int(i) != 0;
        let splines = match class {
            c::RECTANGLE => vec![geometry::rectangle(float(1), float(0), float(2))],
            c::CIRCLE => vec![geometry::circle(float(0))],
            c::ELLIPSE => builders::ellipse(float(0), float(1), on(3).then(|| float(2))),
            c::ARC => vec![builders::arc(float(0), float(1), float(2), on(3), on(4))],
            c::DONUT => builders::donut(float(0), float(1)),
            c::NGON => vec![builders::ngon(float(0), int(1).max(3) as usize, int(4), float(3), on(2))],
            c::STAR => vec![builders::star(float(0), float(1), int(2).max(3) as usize, float(3), float(4), float(5))],
            c::HELIX => vec![builders::helix(float(0), float(1), float(2), float(3), float(4), int(5) == 0)],
            c::EGG => builders::egg(float(1), float(2), on(0).then(|| float(3)), float(4)),
            c::WRECTANGLE => builders::walled_rectangle(float(0), float(1), float(2), float(4), float(5), on(3)),
            c::CHANNEL => vec![builders::channel(float(0), float(1), float(2), float(4), float(5), on(3))],
            c::ANGLE => vec![builders::angle(float(0), float(1), float(2), float(4), float(5), on(3), float(6))],
            c::TEE => vec![builders::tee(float(0), float(1), float(2), float(3))],
            c::WIDE_FLANGE => vec![builders::wide_flange(float(0), float(1), float(2), float(3))],
            // Sweep's own sections: half and quarter circles closed through the centre, and a tube.
            c::HALF_ROUND => vec![builders::arc(float(0), 0.0, 180.0, true, false)],
            c::QUARTER_ROUND => vec![builders::arc(float(0), 0.0, 90.0, true, false)],
            c::PIPE => builders::donut(float(0), float(0) - float(1)),
            _ => return None,
        };
        let steps = steps_at.and_then(|r| self.param_block(r)).unwrap_or_default();
        let setting = |i: u16| steps.iter().find(|p| p.index == i).map(Param::int);
        let interpolation = Interpolation { steps: setting(0).unwrap_or(6).clamp(0, 100) as usize, optimize: setting(1).unwrap_or(1) != 0 };
        Some(Shape { splines, interpolation, render: self.render_settings(index) })
    }
}

fn knot(b: &[u8]) -> Knot {
    let u = |at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let f = |at: usize| f32::from_le_bytes(b[at..at + 4].try_into().unwrap());
    let v = |at: usize| [f(at), f(at + 4), f(at + 8)];
    Knot {
        kind: match u(0) {
            1 => KnotKind::Corner,
            2 => KnotKind::Bezier,
            3 => KnotKind::BezierCorner,
            _ => KnotKind::Smooth,
        },
        line: u(4) == 1,
        point: v(12),
        in_handle: v(24),
        out_handle: v(36),
    }
}
