//! The frame a SimpleMod deformer (Bend, Twist, Taper) works in: its gizmo, a placement in object
//! space, and the affine matrices that place it (rows for x, y and z, then the move; a point as a
//! row vector, as Max writes matrices).

/// A gizmo where the modifier was applied: object space itself.
pub const IDENTITY: [[f32; 3]; 4] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]];

/// Moves each point into the frame of `gizmo` (its placement in object space), deforms it there
/// and brings it back. A gizmo scaled to nothing leaves the points where they are.
pub(crate) fn in_gizmo(positions: &mut [[f32; 3]], gizmo: [[f32; 3]; 4], mut deform: impl FnMut(&mut [f32; 3])) {
    if gizmo == IDENTITY {
        positions.iter_mut().for_each(deform);
        return;
    }
    let Some(inverse) = invert(gizmo) else { return };
    for p in positions {
        let mut q = apply(inverse, *p);
        deform(&mut q);
        *p = apply(gizmo, q);
    }
}

/// A point (a row vector) through an affine matrix: three rows for x, y and z, then the move.
pub fn apply(m: [[f32; 3]; 4], p: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|j| p[0] * m[0][j] + p[1] * m[1][j] + p[2] * m[2][j] + m[3][j])
}

/// The inverse of an affine matrix in the same form, or `None` when it flattens space.
pub fn invert(m: [[f32; 3]; 4]) -> Option<[[f32; 3]; 4]> {
    let [a, b, c, t] = m;
    let det = a[0] * (b[1] * c[2] - b[2] * c[1]) - a[1] * (b[0] * c[2] - b[2] * c[0]) + a[2] * (b[0] * c[1] - b[1] * c[0]);
    if det.abs() < 1e-12 {
        return None;
    }
    let r = [
        [(b[1] * c[2] - b[2] * c[1]) / det, (a[2] * c[1] - a[1] * c[2]) / det, (a[1] * b[2] - a[2] * b[1]) / det],
        [(b[2] * c[0] - b[0] * c[2]) / det, (a[0] * c[2] - a[2] * c[0]) / det, (a[2] * b[0] - a[0] * b[2]) / det],
        [(b[0] * c[1] - b[1] * c[0]) / det, (a[1] * c[0] - a[0] * c[1]) / det, (a[0] * b[1] - a[1] * b[0]) / det],
    ];
    let moved = [0, 1, 2].map(|k| -(t[0] * r[0][k] + t[1] * r[1][k] + t[2] * r[2][k]));
    Some([r[0], r[1], r[2], moved])
}

/// The two axes after `axis`, in turn: (Y, Z) for X, (Z, X) for Y, (X, Y) for Z.
pub(crate) fn other_axes(axis: usize) -> (usize, usize) {
    match axis {
        0 => (1, 2),
        1 => (2, 0),
        _ => (0, 1),
    }
}

/// A gizmo where the modifier was applied, moved to the centre of `fit` (the box a sub-object
/// selection reaches): as Max centres a deformer's gizmo added over a selection. A gizmo already
/// placed, or no box, leaves it as it is.
pub fn centred_on(gizmo: [[f32; 3]; 4], fit: Option<([f32; 3], [f32; 3])>) -> [[f32; 3]; 4] {
    match fit {
        Some((lo, hi)) if gizmo == IDENTITY => {
            let mut g = gizmo;
            g[3] = [0, 1, 2].map(|c| (lo[c] + hi[c]) / 2.0);
            g
        }
        _ => gizmo,
    }
}
