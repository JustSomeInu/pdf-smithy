//! Lays one scan exactly over another and finds small differences between them.
//!
//! Paper never lies in a scanner twice in the same way: it is moved, slightly turned, a print
//! may be a little smaller, and rollers stretch it unevenly. So the second page is first placed
//! as a whole (`coarse`), then tile by tile (`tiles`), and drawn anew in the place of the first.
//! Only then can strokes be compared closely enough to tell a 0 from a 5.

use image::RgbImage;

use rayon::prelude::*;

use super::geom::{Matrix, Rect};

/// Side of the small pictures' pixels in the full picture: one is about 1 mm wide.
const SMALL: usize = 8;
/// How far the second page may be shifted, in small pixels (about 8 mm).
const REACH: i32 = 8;
/// Degrees it may be turned, and how much its size may differ.
const MAX_TURN: f32 = 3.0;
const MAX_SCALE: f32 = 0.06;
const TILE: usize = 80;

/// How dark each pixel is, from the paper around it (0) to the strokes around it (255).
#[derive(Clone)]
pub struct Ink {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Ink {
    pub fn new(img: &RgbImage) -> Self {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let luma: Vec<u8> = img.pixels().map(|p| ((p[0] as u32 * 77 + p[1] as u32 * 151 + p[2] as u32 * 28) >> 8) as u8).collect();
        // The brightness of the paper, which often fades towards the edges of a scan. A large
        // dark area is no paper.
        let page = brightness(luma.iter().step_by(5).copied(), 0.8).max(120) as f32;
        let paper = Grid::new(w, h, |r| {
            let around = (r[1]..r[3]).step_by(3).flat_map(|y| (r[0]..r[2]).step_by(3).map(move |x| y * w + x));
            [(brightness(around.map(|i| luma[i]), 0.8) as f32).max(page * 0.75), 0.0]
        });
        let px = by_rows(w, h, |x, y| (255.0 - luma[y * w + x] as f32 * 255.0 / paper.at(x as f32, y as f32)[0]).clamp(0.0, 255.0) as u8);
        let mut ink = Ink { w, h, px };
        ink.px = even(&ink);
        ink
    }

    pub fn is_dark(&self, x: u32, y: u32) -> bool {
        self.get(x as i32, y as i32) > 150
    }

    fn get(&self, x: i32, y: i32) -> u8 {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 { 0 } else { self.px[y as usize * self.w + x as usize] }
    }

    fn soft(&self, x: f32, y: f32) -> f32 {
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let v = |dx: i32, dy: i32| self.get(x0 as i32 + dx, y0 as i32 + dy) as f32;
        (v(0, 0) * (1.0 - fx) + v(1, 0) * fx) * (1.0 - fy) + (v(0, 1) * (1.0 - fx) + v(1, 1) * fx) * fy
    }

    /// Averages of `by` × `by` pixels.
    fn shrink(&self, by: usize) -> Ink {
        let (w, h) = (self.w.div_ceil(by), self.h.div_ceil(by));
        let mut sum = vec![0u32; w * h];
        for y in 0..self.h {
            for x in 0..self.w {
                sum[y / by * w + x / by] += self.px[y * self.w + x] as u32;
            }
        }
        Ink { w, h, px: sum.into_iter().map(|s| (s / (by * by) as u32) as u8).collect() }
    }

    /// This picture as seen from another one of `w` × `h`, whose places `to` maps onto this.
    fn seen(&self, w: usize, h: usize, to: impl Fn(f32, f32) -> (f32, f32) + Sync) -> Ink {
        let px = by_rows(w, h, |x, y| {
            let (x, y) = to(x as f32, y as f32);
            (self.soft(x, y) + 0.5) as u8
        });
        Ink { w, h, px }
    }
}

fn by_rows<T: Send + Default + Clone>(w: usize, h: usize, of: impl Fn(usize, usize) -> T + Sync) -> Vec<T> {
    let mut out = vec![T::default(); w * h];
    out.par_chunks_mut(w.max(1)).enumerate().for_each(|(y, row)| row.iter_mut().enumerate().for_each(|(x, v)| *v = of(x, y)));
    out
}

fn brightness(values: impl Iterator<Item = u8>, share: f32) -> u8 {
    let mut counts = [0usize; 256];
    values.for_each(|v| counts[v as usize] += 1);
    let mut left = (counts.iter().sum::<usize>() as f32 * share) as usize;
    for (v, &n) in counts.iter().enumerate() {
        if n > left {
            return v as u8;
        }
        left -= n;
    }
    255
}

/// Values known for the middles of tiles, blended in between.
struct Grid {
    cols: usize,
    rows: usize,
    values: Vec<[f32; 2]>,
}

impl Grid {
    /// `of` gets the bounds of each tile, with half of its neighbours: x0, y0, x1, y1.
    fn new(w: usize, h: usize, of: impl Fn([usize; 4]) -> [f32; 2]) -> Self {
        let (cols, rows) = (w.div_ceil(TILE).max(1), h.div_ceil(TILE).max(1));
        let bounds = |c: usize, r: usize| [(c * TILE).saturating_sub(TILE / 2), (r * TILE).saturating_sub(TILE / 2), ((c + 1) * TILE + TILE / 2).min(w), ((r + 1) * TILE + TILE / 2).min(h)];
        let values = (0..cols * rows).map(|i| of(bounds(i % cols, i / cols))).collect();
        Grid { cols, rows, values }
    }

    fn at(&self, x: f32, y: f32) -> [f32; 2] {
        let split = |v: f32, n: usize| {
            let v = (v / TILE as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            (v as usize, (v as usize + 1).min(n - 1), v.fract())
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (split(x, self.cols), split(y, self.rows));
        let v = |x: usize, y: usize| self.values[y * self.cols + x];
        [0, 1].map(|k| (v(x0, y0)[k] * (1.0 - fx) + v(x1, y0)[k] * fx) * (1.0 - fy) + (v(x0, y1)[k] * (1.0 - fx) + v(x1, y1)[k] * fx) * fy)
    }
}

/// Where each place of the first page is on the second.
pub struct Placement {
    whole: Matrix,
    rest: Grid,
}

impl Placement {
    pub fn find(a: &Ink, b: &Ink) -> Self {
        let mut whole = coarse(&a.shrink(SMALL), &b.shrink(SMALL));
        // From half size to full size, with the pages closer together each time.
        let (ha, hb) = (a.shrink(2), b.shrink(2));
        for _ in 0..2 {
            let half = |x: f32, y: f32| {
                let (x, y) = whole.apply(x * 2.0, y * 2.0);
                (x / 2.0, y / 2.0)
            };
            let found = tiles(&ha, &hb.seen(ha.w, ha.h, half), 6);
            let found: Vec<Tile> = found.into_iter().flatten().map(|t| Tile { x: t.x * 2.0, y: t.y * 2.0, dx: t.dx * 2.0, dy: t.dy * 2.0 }).collect();
            whole = adjust(&whole, &found, 3.0);
        }
        let found = tiles(a, &b.seen(a.w, a.h, |x, y| whole.apply(x, y)), 5);
        whole = adjust(&whole, &found.iter().flatten().copied().collect::<Vec<_>>(), 1.5);

        // What is left differs from place to place. A tile alone may be wrong, so the middle
        // one of its neighbourhood counts.
        let found = tiles(a, &b.seen(a.w, a.h, |x, y| whole.apply(x, y)), 4);
        let mut rest = Grid::new(a.w, a.h, |_| [0.0; 2]);
        let (cols, rows) = (rest.cols, rest.rows);
        for (i, v) in rest.values.iter_mut().enumerate() {
            let (c, r) = (i % cols, i / cols);
            let near = (r.saturating_sub(1)..(r + 2).min(rows)).flat_map(|r| (c.saturating_sub(1)..(c + 2).min(cols)).map(move |c| r * cols + c));
            let near: Vec<&Tile> = near.filter_map(|i| found[i].as_ref()).collect();
            if near.len() >= 3 {
                let middle = |of: fn(&Tile) -> f32| {
                    let mut all: Vec<f32> = near.iter().map(|t| of(t)).collect();
                    all.sort_by(f32::total_cmp);
                    all[all.len() / 2]
                };
                *v = [middle(|t| t.dx), middle(|t| t.dy)];
            }
        }
        Placement { whole, rest }
    }

    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let ((u, v), d) = (self.whole.apply(x, y), self.rest.at(x, y));
        (u + d[0], v + d[1])
    }

    /// The place on the second page of an area of the first.
    pub fn area(&self, r: &Rect) -> Rect {
        Rect::from_points(&[self.at(r.x0, r.y0), self.at(r.x1, r.y0), self.at(r.x0, r.y1), self.at(r.x1, r.y1)]).expect("four points")
    }

    /// The second page drawn in the place of the first, on paper of the given colour.
    pub fn draw(&self, b: &RgbImage, w: u32, h: u32, paper: [u8; 3]) -> RgbImage {
        let get = |x: i32, y: i32| if x < 0 || y < 0 || x >= b.width() as i32 || y >= b.height() as i32 { paper } else { b.get_pixel(x as u32, y as u32).0 };
        let pixels = by_rows(w as usize, h as usize, |x, y| {
            let (u, v) = self.at(x as f32, y as f32);
            let (x0, y0) = (u.floor(), v.floor());
            let (fx, fy) = (u - x0, v - y0);
            let (x0, y0) = (x0 as i32, y0 as i32);
            let (p, q, r, s) = (get(x0, y0), get(x0 + 1, y0), get(x0, y0 + 1), get(x0 + 1, y0 + 1));
            [0, 1, 2].map(|c| ((p[c] as f32 * (1.0 - fx) + q[c] as f32 * fx) * (1.0 - fy) + (r[c] as f32 * (1.0 - fx) + s[c] as f32 * fx) * fy + 0.5) as u8)
        });
        RgbImage::from_raw(w, h, pixels.into_flattened()).expect("three bytes for each pixel")
    }
}

/// Turned and resized around the middle of the page.
fn around(w: usize, h: usize, degrees: f32, scale: f32) -> Matrix {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    Matrix::translate(-cx, -cy).then(&Matrix::new(cos * scale, sin * scale, -sin * scale, cos * scale, cx, cy))
}

/// Shift, turn and size of the whole page, found on small pictures.
fn coarse(a: &Ink, b: &Ink) -> Matrix {
    #[derive(Clone, Copy)]
    struct Pose {
        turn: f32,
        scale: f32,
        dx: i32,
        dy: i32,
        cost: f32,
    }
    // Costs of the quick first round are not comparable with later ones.
    let try_pose = |best: &mut Pose, turn: f32, scale: f32, middle: (i32, i32), reach: i32| {
        let m = around(a.w, a.h, turn, scale);
        let seen = b.seen(a.w, a.h, |x, y| m.apply(x, y));
        for dy in middle.1 - reach..=middle.1 + reach {
            for dx in middle.0 - reach..=middle.0 + reach {
                let mut sum = 0u32;
                for y in (0..a.h).step_by(if reach == REACH { 4 } else { 1 }) {
                    if sum as f32 >= best.cost {
                        break;
                    }
                    let v = y as i32 + dy;
                    let (x0, x1) = ((-dx).max(0) as usize, (a.w as i32 - dx.max(0)).max(0) as usize);
                    let row = &a.px[y * a.w..(y + 1) * a.w];
                    if v < 0 || v >= a.h as i32 || x0 >= x1 {
                        sum += row.iter().map(|&p| p as u32).sum::<u32>();
                        continue;
                    }
                    let other = &seen.px[v as usize * a.w..(v as usize + 1) * a.w];
                    sum += row[x0..x1].iter().zip(&other[(x0 as i32 + dx) as usize..]).map(|(&p, &q)| p.abs_diff(q) as u32).sum::<u32>();
                    sum += row[..x0].iter().chain(&row[x1..]).map(|&p| p as u32).sum::<u32>();
                }
                // The simplest of equally good poses.
                let cost = sum as f32 * (1.0 + 0.0005 * (dx.abs() + dy.abs()) as f32 + 0.002 * turn.abs() + 0.05 * (scale - 1.0).abs());
                if cost < best.cost {
                    *best = Pose { turn, scale, dx, dy, cost };
                }
            }
        }
    };
    let mut best = Pose { turn: 0.0, scale: 1.0, dx: 0, dy: 0, cost: f32::INFINITY };
    let steps = |from: f32, to: f32, step: f32| (0..=((to - from) / step).round() as i32).map(move |i| from + i as f32 * step);
    try_pose(&mut best, 0.0, 1.0, (0, 0), REACH);
    for scale in steps(1.0 - MAX_SCALE, 1.0 + MAX_SCALE, 0.02) {
        for turn in steps(-MAX_TURN, MAX_TURN, 0.4) {
            try_pose(&mut best, turn, scale, (0, 0), REACH);
        }
    }
    let found = best;
    best.cost = f32::INFINITY;
    for scale in steps(found.scale - 0.015, found.scale + 0.015, 0.005) {
        try_pose(&mut best, found.turn, scale, (found.dx, found.dy), 2);
    }
    let found = best;
    for turn in steps(found.turn - 0.6, found.turn + 0.6, 0.1) {
        try_pose(&mut best, turn, found.scale, (found.dx, found.dy), 2);
    }
    let m = Matrix::translate(best.dx as f32, best.dy as f32).then(&around(a.w, a.h, best.turn, best.scale));
    // The middle of a small pixel is not the middle of its first one.
    let (s, half) = (SMALL as f32, (SMALL as f32 - 1.0) / 2.0);
    Matrix::new(1.0 / s, 0.0, 0.0, 1.0 / s, -half / s, -half / s).then(&m).then(&Matrix::new(s, 0.0, 0.0, s, half, half))
}

/// How far the content around a place is shifted.
#[derive(Clone, Copy)]
struct Tile {
    x: f32,
    y: f32,
    dx: f32,
    dy: f32,
}

/// The shift of every tile between two pictures of the same size, where there is enough to
/// tell by.
fn tiles(a: &Ink, b: &Ink, reach: i32) -> Vec<Option<Tile>> {
    let (cols, rows) = (a.w.div_ceil(TILE).max(1), a.h.div_ceil(TILE).max(1));
    let one = |i: usize| {
        let (c, r) = (i % cols, i / cols);
        let half = TILE / 2;
        let edge = reach as usize;
        let (x0, x1) = ((c * TILE).saturating_sub(half).max(edge), ((c + 1) * TILE + half).min(a.w.saturating_sub(edge)));
        let (y0, y1) = ((r * TILE).saturating_sub(half).max(edge), ((r + 1) * TILE + half).min(a.h.saturating_sub(edge)));
        if x0 + half > x1 || y0 + half > y1 {
            return None;
        }
        let inky = (y0..y1).step_by(2).map(|y| a.px[y * a.w + x0..y * a.w + x1].iter().filter(|&&p| p > 90).count()).sum::<usize>();
        if inky < 40 {
            return None;
        }
        let side = (2 * reach + 1) as usize;
        let mut costs = vec![0u32; side * side];
        for (k, cost) in costs.iter_mut().enumerate() {
            let (dx, dy) = ((k % side) as i32 - reach, (k / side) as i32 - reach);
            for y in (y0..y1).step_by(2) {
                let row = &a.px[y * a.w + x0..y * a.w + x1];
                let at = ((y as i32 + dy) * a.w as i32 + x0 as i32 + dx) as usize;
                *cost += row.iter().zip(&b.px[at..]).map(|(&p, &q)| p.abs_diff(q) as u32).sum::<u32>();
            }
        }
        let (k, &least) = costs.iter().enumerate().min_by_key(|&(k, &c)| (c, (k % side).abs_diff(reach as usize) + (k / side).abs_diff(reach as usize)))?;
        let mean = costs.iter().map(|&c| c as f32).sum::<f32>() / costs.len() as f32;
        let (kx, ky) = (k % side, k / side);
        // Nothing fits really well, or the right place lies outside.
        if least as f32 > 0.75 * mean || kx == 0 || ky == 0 || kx == side - 1 || ky == side - 1 {
            return None;
        }
        // Between the pixels: the lowest point of a curve through three costs.
        let between = |before: u32, after: u32| {
            let (p, m, n) = (before as f32, least as f32, after as f32);
            let bend = p - 2.0 * m + n;
            if bend > 0.0 { ((p - n) / (2.0 * bend)).clamp(-0.5, 0.5) } else { 0.0 }
        };
        Some(Tile {
            x: (x0 + x1) as f32 / 2.0,
            y: (y0 + y1) as f32 / 2.0,
            dx: kx as f32 - reach as f32 + between(costs[k - 1], costs[k + 1]),
            dy: ky as f32 - reach as f32 + between(costs[k - side], costs[k + side]),
        })
    };
    (0..cols * rows).into_par_iter().map(one).collect()
}

/// Corrects the placement of the whole page by what most tiles agree on. Tiles that are off by
/// more than `slack` hardly count: their content has changed.
fn adjust(whole: &Matrix, found: &[Tile], slack: f32) -> Matrix {
    if found.is_empty() {
        return *whole;
    }
    let n = found.len() as f32;
    let (cx, cy) = (found.iter().map(|t| t.x).sum::<f32>() / n, found.iter().map(|t| t.y).sum::<f32>() / n);
    const UNIT: f32 = 1000.0;
    let middle = |of: fn(&Tile) -> f32| {
        let mut all: Vec<f32> = found.iter().map(of).collect();
        all.sort_by(f32::total_cmp);
        all[all.len() / 2]
    };
    // Shift, and change along x and y, for each direction.
    let mut fit = [[middle(|t| t.dx), 0.0, 0.0], [middle(|t| t.dy), 0.0, 0.0]];
    for _ in 0..12 {
        let mut sums = [[0f32; 3]; 3];
        let mut right = [[0f32; 3]; 2];
        for t in found {
            let row = [1.0, (t.x - cx) / UNIT, (t.y - cy) / UNIT];
            let off = [0, 1].map(|k| [t.dx, t.dy][k] - (0..3).map(|i| fit[k][i] * row[i]).sum::<f32>());
            let weight = 1.0 / (1.0 + (off[0] * off[0] + off[1] * off[1]) / (slack * slack)).powi(2);
            for i in 0..3 {
                (0..3).for_each(|j| sums[i][j] += weight * row[i] * row[j]);
                (0..2).for_each(|k| right[k][i] += weight * row[i] * [t.dx, t.dy][k]);
            }
        }
        // A few tiles close together say nothing about the turn.
        sums[1][1] += 0.05;
        sums[2][2] += 0.05;
        match [solve(sums, right[0]), solve(sums, right[1])] {
            [Some(x), Some(y)] => fit = [x, y],
            _ => return *whole,
        }
    }
    let [[tx, xx, xy], [ty, yx, yy]] = fit.map(|f| [f[0], f[1] / UNIT, f[2] / UNIT]);
    let shift = Matrix::new(1.0 + xx, yx, xy, 1.0 + yy, tx - xx * cx - xy * cy, ty - yx * cx - yy * cy);
    // The tiles were seen through the old placement, so theirs comes first.
    shift.then(whole)
}

fn solve(m: [[f32; 3]; 3], v: [f32; 3]) -> Option<[f32; 3]> {
    let det = |m: [[f32; 3]; 3]| m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let d = det(m);
    (d.abs() > 1e-9).then(|| {
        [0, 1, 2].map(|k| {
            let mut with = m;
            (0..3).for_each(|i| with[i][k] = v[i]);
            det(with) / d
        })
    })
}

/// Side of the blocks that are looked at for strokes or left out as pictures.
const BLOCK: usize = 40;

/// Pieces of strokes that only one of two pictures in the same place has, leaving out `edge`
/// pixels all around.
///
/// The darkness is averaged over 3 × 3 pixels before it is compared, which cancels out what
/// only sits half a pixel beside its place. How much still differs then depends on the scans,
/// so a change is what stands out from the rest of the page.
pub fn strokes(a: &Ink, b: &Ink, edge: usize) -> Vec<(usize, usize)> {
    let (w, h) = (a.w, a.h);
    if w <= 2 * edge + 4 || h <= 2 * edge + 4 {
        return Vec::new();
    }
    let edge = edge.max(2);
    // Text leaves most of the paper free. Photos and dark areas are compared by their colours.
    let (cols, rows) = (w.div_ceil(BLOCK), h.div_ceil(BLOCK));
    let picture: Vec<bool> = (0..cols * rows)
        .map(|i| {
            let (x0, y0) = (i % cols * BLOCK, i / cols * BLOCK);
            let (x1, y1) = ((x0 + BLOCK).min(w), (y0 + BLOCK).min(h));
            let full = |ink: &Ink| (y0..y1).map(|y| ink.px[y * w + x0..y * w + x1].iter().filter(|&&p| p > 90).count()).sum::<usize>() * 2 > (x1 - x0) * (y1 - y0);
            full(a) || full(b)
        })
        .collect();
    let compared = |x: usize, y: usize| (edge..w - edge).contains(&x) && (edge..h - edge).contains(&y) && !picture[y / BLOCK * cols + x / BLOCK];

    let mut off = vec![0u8; w * h];
    off.par_chunks_exact_mut(w).enumerate().filter(|(y, _)| (edge..h - edge).contains(y)).for_each(|(y, row)| {
        let mut least = vec![i32::MAX; w];
        let mut columns = vec![0i32; w];
        for (dx, dy) in [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1), (-1, -1), (1, -1), (-1, 1), (1, 1)] {
            for (x, c) in columns.iter_mut().enumerate().take(w - 1).skip(1) {
                *c = (y - 1..=y + 1).map(|v| a.px[v * w + x] as i32 - b.px[(v as i32 + dy) as usize * w + (x as i32 + dx) as usize] as i32).sum();
            }
            for x in 2..w - 2 {
                least[x] = least[x].min((columns[x - 1] + columns[x] + columns[x + 1]).abs());
            }
        }
        (edge..w - edge).for_each(|x| row[x] = (least[x] / 9) as u8);
    });
    let soft = |x: usize, y: usize| ((y - 1..=y + 1).map(|v| off[v * w + x - 1..=v * w + x + 1].iter().map(|&p| p as u32).sum::<u32>()).sum::<u32>() / 9) as u8;
    let off = by_rows(w, h, |x, y| if compared(x, y) { soft(x, y) } else { 0 });

    let inked = (0..w * h).filter(|&i| a.px[i].max(b.px[i]) > 150 && compared(i % w, i / w));
    let usual = brightness(inked.map(|i| off[i]), 0.97) as f32;
    let least = (usual * 2.7).clamp(48.0, 100.0) as u8;

    let mut open: Vec<bool> = off.iter().map(|&v| v > least).collect();
    let mut out = Vec::new();
    for start in 0..open.len() {
        if !std::mem::take(&mut open[start]) {
            continue;
        }
        let first = out.len();
        out.push((start % w, start / w));
        let mut next = first;
        while next < out.len() {
            let (x, y) = out[next];
            next += 1;
            for v in y - 1..=y + 1 {
                for u in x - 1..=x + 1 {
                    if std::mem::take(&mut open[v * w + u]) {
                        out.push((u, v));
                    }
                }
            }
        }
        if out.len() - first < 3 || dust(a, b, &out[first..]) {
            out.truncate(first);
        }
    }
    out
}

/// A speck with nothing around it. One next to a letter may be a point or a comma.
fn dust(a: &Ink, b: &Ink, piece: &[(usize, usize)]) -> bool {
    const SPECK: usize = 6;
    const NEAR: usize = 6;
    let bounds = |of: fn(&(usize, usize)) -> usize| (piece.iter().map(of).min().unwrap_or(0), piece.iter().map(of).max().unwrap_or(0));
    let ((x0, x1), (y0, y1)) = (bounds(|p| p.0), bounds(|p| p.1));
    if x1 - x0 >= SPECK || y1 - y0 >= SPECK {
        return false;
    }
    let shared = |x: usize, y: usize| a.px[y * a.w + x].min(b.px[y * a.w + x]) > 120;
    let around = (y0.saturating_sub(NEAR)..(y1 + NEAR + 1).min(a.h)).flat_map(|y| (x0.saturating_sub(NEAR)..(x1 + NEAR + 1).min(a.w)).map(move |x| (x, y)));
    around.filter(|&(x, y)| shared(x, y)).count() < 5
}

/// The ink with the darkest strokes of each area made black: one scan may be paler.
fn even(ink: &Ink) -> Vec<u8> {
    let (w, h) = (ink.w, ink.h);
    let darkest = Grid::new(w, h, |r| {
        let all = (r[1]..r[3]).step_by(2).flat_map(|y| (r[0]..r[2]).map(move |x| y * w + x));
        [brightness(all.map(|i| ink.px[i]).filter(|&p| p > 50), 0.8).max(90) as f32, 0.0]
    });
    by_rows(w, h, |x, y| (ink.px[y * w + x] as f32 * 255.0 / darkest.at(x as f32, y as f32)[0]).min(255.0) as u8)
}
