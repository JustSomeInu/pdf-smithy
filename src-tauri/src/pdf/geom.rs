//! Geometry shared by the redactor, OCR layer and compressor.
//!
//! The UI describes regions as normalized rectangles (`0..1`, top-left origin) over the
//! page *as displayed*, i.e. after `/Rotate`. These helpers map them into PDF user space.

use serde::{Deserialize, Serialize};

/// Normalized rectangle in the displayed page frame (top-left origin, 0..1).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct NormRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Margins as fractions of the displayed page (0..0.5 each).
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Margins {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

/// Axis-aligned rectangle in PDF user space (`x0 <= x1`, `y0 <= y1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Rect {
    pub fn new(ax: f32, ay: f32, bx: f32, by: f32) -> Self {
        Rect { x0: ax.min(bx), y0: ay.min(by), x1: ax.max(bx), y1: ay.max(by) }
    }

    pub fn from_points(points: &[(f32, f32)]) -> Option<Self> {
        let (&first, rest) = points.split_first()?;
        let mut r = Rect::new(first.0, first.1, first.0, first.1);
        for &(x, y) in rest {
            r.x0 = r.x0.min(x);
            r.y0 = r.y0.min(y);
            r.x1 = r.x1.max(x);
            r.y1 = r.y1.max(y);
        }
        Some(r)
    }

    pub fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    pub fn height(&self) -> f32 {
        self.y1 - self.y0
    }

    pub fn area(&self) -> f32 {
        self.width().max(0.0) * self.height().max(0.0)
    }

    pub fn intersection(&self, o: &Rect) -> Option<Rect> {
        let r = Rect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) };
        (r.x0 <= r.x1 && r.y0 <= r.y1).then_some(r)
    }

    /// True when the rectangles overlap with positive area (touching edges do not count),
    /// or when a degenerate rectangle (a hairline) crosses the other.
    pub fn intersects(&self, o: &Rect) -> bool {
        match self.intersection(o) {
            Some(i) => i.area() > 0.0 || self.area() == 0.0 || o.area() == 0.0,
            None => false,
        }
    }

    pub fn union(&self, o: &Rect) -> Rect {
        Rect { x0: self.x0.min(o.x0), y0: self.y0.min(o.y0), x1: self.x1.max(o.x1), y1: self.y1.max(o.y1) }
    }
}

/// PDF affine matrix `[a b c d e f]` using the row-vector convention of the spec:
/// `p' = p × M`, so `a.then(b)` applies `a` first.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Default for Matrix {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Matrix {
    pub const IDENTITY: Matrix = Matrix { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

    pub fn new(a: f32, b: f32, c: f32, d: f32, e: f32, f: f32) -> Self {
        Matrix { a, b, c, d, e, f }
    }

    pub fn translate(tx: f32, ty: f32) -> Self {
        Matrix::new(1.0, 0.0, 0.0, 1.0, tx, ty)
    }

    /// `self` followed by `next`.
    pub fn then(&self, n: &Matrix) -> Matrix {
        Matrix {
            a: self.a * n.a + self.b * n.c,
            b: self.a * n.b + self.b * n.d,
            c: self.c * n.a + self.d * n.c,
            d: self.c * n.b + self.d * n.d,
            e: self.e * n.a + self.f * n.c + n.e,
            f: self.e * n.b + self.f * n.d + n.f,
        }
    }

    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (self.a * x + self.c * y + self.e, self.b * x + self.d * y + self.f)
    }

    pub fn inverse(&self) -> Option<Matrix> {
        let det = self.a * self.d - self.b * self.c;
        if det.abs() < 1e-12 {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Matrix { a, b, c, d, e: -(self.e * a + self.f * c), f: -(self.e * b + self.f * d) })
    }

    /// Bounding box of `r` after transformation.
    pub fn apply_rect(&self, r: &Rect) -> Rect {
        let pts = [self.apply(r.x0, r.y0), self.apply(r.x1, r.y0), self.apply(r.x0, r.y1), self.apply(r.x1, r.y1)];
        Rect::from_points(&pts).expect("four points")
    }

    /// Length of the transformed unit x / y vectors (placement size of a unit square).
    pub fn scale_x(&self) -> f32 {
        (self.a * self.a + self.b * self.b).sqrt()
    }

    pub fn scale_y(&self) -> f32 {
        (self.c * self.c + self.d * self.d).sqrt()
    }

    pub fn from_operands(ops: &[lopdf::Object]) -> Option<Matrix> {
        if ops.len() != 6 {
            return None;
        }
        let v: Vec<f32> = ops.iter().map(|o| o.as_float().ok()).collect::<Option<_>>()?;
        Some(Matrix::new(v[0], v[1], v[2], v[3], v[4], v[5]))
    }
}

/// Normalizes a `/Rotate` value to 0, 90, 180 or 270.
pub fn norm_rotation(r: i64) -> i32 {
    (r.rem_euclid(360) / 90 * 90) as i32
}

/// Maps a point in the displayed frame (u right, v down, both 0..1) to user space,
/// for a page whose visible box is `bx` and whose total rotation is `rotation`.
pub fn display_to_user(bx: &Rect, rotation: i32, u: f32, v: f32) -> (f32, f32) {
    let (w, h) = (bx.width(), bx.height());
    match norm_rotation(rotation as i64) {
        90 => (bx.x0 + v * w, bx.y0 + u * h),
        180 => (bx.x1 - u * w, bx.y0 + v * h),
        270 => (bx.x1 - v * w, bx.y1 - u * h),
        _ => (bx.x0 + u * w, bx.y1 - v * h),
    }
}

pub fn norm_rect_to_user(bx: &Rect, rotation: i32, r: &NormRect) -> Rect {
    let a = display_to_user(bx, rotation, r.x, r.y);
    let b = display_to_user(bx, rotation, r.x + r.w, r.y + r.h);
    Rect::new(a.0, a.1, b.0, b.1)
}

/// Inverse of `norm_rect_to_user`. Regions outside the visible box map outside `0..1`.
pub fn user_rect_to_norm(bx: &Rect, rotation: i32, r: &Rect) -> NormRect {
    let (w, h) = (bx.width().max(f32::EPSILON), bx.height().max(f32::EPSILON));
    let point = |x: f32, y: f32| match norm_rotation(rotation as i64) {
        90 => ((y - bx.y0) / h, (x - bx.x0) / w),
        180 => ((bx.x1 - x) / w, (y - bx.y0) / h),
        270 => ((bx.y1 - y) / h, (bx.x1 - x) / w),
        _ => ((x - bx.x0) / w, (bx.y1 - y) / h),
    };
    let (a, b) = (point(r.x0, r.y0), point(r.x1, r.y1));
    let n = Rect::new(a.0, a.1, b.0, b.1);
    NormRect { x: n.x0, y: n.y0, w: n.width(), h: n.height() }
}

/// The rectangle left after cutting `m` off each displayed edge of the page.
pub fn crop_to_user(bx: &Rect, rotation: i32, m: &Margins) -> Rect {
    let clamp = |v: f32| v.clamp(0.0, 0.49);
    let r = NormRect {
        x: clamp(m.left),
        y: clamp(m.top),
        w: (1.0 - clamp(m.left) - clamp(m.right)).max(0.02),
        h: (1.0 - clamp(m.top) - clamp(m.bottom)).max(0.02),
    };
    norm_rect_to_user(bx, rotation, &r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotation_mapping_hits_the_expected_corners() {
        let bx = Rect::new(0.0, 0.0, 100.0, 200.0);
        assert_eq!(display_to_user(&bx, 0, 0.0, 0.0), (0.0, 200.0));
        assert_eq!(display_to_user(&bx, 90, 0.0, 0.0), (0.0, 0.0));
        assert_eq!(display_to_user(&bx, 180, 0.0, 0.0), (100.0, 0.0));
        assert_eq!(display_to_user(&bx, 270, 0.0, 0.0), (100.0, 200.0));
    }

    #[test]
    fn user_rects_round_trip_through_every_rotation() {
        let bx = Rect::new(10.0, 20.0, 110.0, 220.0);
        let r = Rect::new(30.0, 50.0, 60.0, 65.0);
        for rot in [0, 90, 180, 270] {
            let b = norm_rect_to_user(&bx, rot, &user_rect_to_norm(&bx, rot, &r));
            assert!((b.x0 - r.x0).abs() + (b.y0 - r.y0).abs() + (b.x1 - r.x1).abs() + (b.y1 - r.y1).abs() < 1e-3, "{rot}: {b:?}");
        }
    }

    #[test]
    fn matrix_inverse_round_trips() {
        let m = Matrix::new(2.0, 0.5, -0.3, 1.5, 10.0, -4.0);
        let inv = m.inverse().unwrap();
        let (x, y) = m.apply(3.0, 7.0);
        let (bx, by) = inv.apply(x, y);
        assert!((bx - 3.0).abs() < 1e-4 && (by - 7.0).abs() < 1e-4);
    }
}
