//! The scope's picture: where each sample pair lands, and a trail that fades over time.

use crate::stereo::mid_side;

/// The loudest zoom auto-zoom will reach, in dB.
pub const MAX_ZOOM_DB: f32 = 36.0;

/// Where a sample pair lands on the scope, with the centre at (0, 0): mid up, side across, so
/// left alone runs along the upper-left diagonal and right alone along the upper-right one.
/// Samples within full scale stay inside the diamond |x| + |y| ≤ 1: full-scale mono reaches
/// (0, ±1) and full-scale out-of-phase reaches (±1, 0).
pub fn lissajous(left: f32, right: f32) -> (f32, f32) {
    let (mid, side) = mid_side(left, right);
    (-side, mid)
}

/// The polar view: the same point folded into the upper half, since a sample and its negative
/// sit in the same direction. In-phase content points up, one channel alone points along its
/// diagonal, and out-of-phase content points sideways.
pub fn polar(left: f32, right: f32) -> (f32, f32) {
    let (x, y) = lissajous(left, right);
    if y < 0.0 {
        (-x, -y)
    } else {
        (x, y)
    }
}

/// How much of the trail is left after `dt` seconds, for a trail that fades to about a third
/// (1/e) in `persistence` seconds.
pub fn fade(dt: f32, persistence: f32) -> f32 {
    if persistence <= 0.0 {
        0.0
    } else {
        (-dt / persistence).exp()
    }
}

/// The zoom in dB that makes `peak` (the largest coordinate drawn recently) fill 90% of the
/// scope, never zooming out past 0 dB or in past [`MAX_ZOOM_DB`].
pub fn auto_zoom_db(peak: f32) -> f32 {
    if peak <= 0.0 {
        return MAX_ZOOM_DB;
    }
    (20.0 * (0.9 / peak).log10()).clamp(0.0, MAX_ZOOM_DB)
}

/// A square grid of brightness that samples are drawn into and that fades every frame.
pub struct Trail {
    size: usize,
    cells: Vec<f32>,
}

impl Trail {
    pub fn new(size: usize) -> Self {
        Self { size, cells: vec![0.0; size * size] }
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn cells(&self) -> &[f32] {
        &self.cells
    }

    pub fn clear(&mut self) {
        self.cells.fill(0.0);
    }

    pub fn fade(&mut self, keep: f32) {
        for cell in &mut self.cells {
            *cell *= keep;
        }
    }

    /// Adds `amount` at (x, y), each from -1 to 1 with y up, split between the four nearest
    /// cells so slow movement looks smooth. Points outside are dropped.
    pub fn splat(&mut self, x: f32, y: f32, amount: f32) {
        let n = self.size as f32;
        let fx = (x * 0.5 + 0.5) * (n - 1.0);
        let fy = (0.5 - y * 0.5) * (n - 1.0);
        if !(0.0..n - 1.0).contains(&fx) || !(0.0..n - 1.0).contains(&fy) {
            return;
        }
        let (ix, iy) = (fx as usize, fy as usize);
        let (tx, ty) = (fx - ix as f32, fy - iy as f32);
        let i = iy * self.size + ix;
        self.cells[i] += amount * (1.0 - tx) * (1.0 - ty);
        self.cells[i + 1] += amount * tx * (1.0 - ty);
        self.cells[i + self.size] += amount * (1.0 - tx) * ty;
        self.cells[i + self.size + 1] += amount * tx * ty;
    }

    /// Draws a line from `a` to `b`, as splats about a cell apart, so fast movement stays a line
    /// instead of scattered dots. Each cell it crosses gets about `amount`, like an
    /// oscilloscope's beam, so a long line isn't dimmer than a short one.
    pub fn line(&mut self, a: (f32, f32), b: (f32, f32), amount: f32) {
        let cells = ((b.0 - a.0).hypot(b.1 - a.1) * 0.5 * self.size as f32).ceil();
        let steps = (cells as usize).clamp(1, 2 * self.size);
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            self.splat(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, amount);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-5
    }

    #[test]
    fn mono_is_vertical_and_reaches_the_top_at_full_scale() {
        assert!(close(lissajous(1.0, 1.0), (0.0, 1.0)));
        assert!(close(lissajous(-0.5, -0.5), (0.0, -0.5)));
    }

    #[test]
    fn one_channel_alone_lies_on_its_diagonal() {
        assert!(close(lissajous(1.0, 0.0), (-0.5, 0.5)));
        assert!(close(lissajous(0.0, 1.0), (0.5, 0.5)));
    }

    #[test]
    fn out_of_phase_is_horizontal() {
        assert!(close(lissajous(1.0, -1.0), (-1.0, 0.0)));
    }

    #[test]
    fn polar_folds_into_the_upper_half() {
        assert!(close(polar(-1.0, -1.0), (0.0, 1.0)));
        let (x, y) = polar(-1.0, 0.0);
        assert!(x < 0.0 && y > 0.0, "{x}, {y}");
    }

    #[test]
    fn the_trail_fades_to_a_third_in_the_persistence_time() {
        assert!((fade(0.2, 0.2) - (-1.0f32).exp()).abs() < 1e-6);
        assert_eq!(fade(0.016, 0.0), 0.0);
    }

    #[test]
    fn auto_zoom_fills_the_scope_within_limits() {
        assert!((auto_zoom_db(0.09) - 20.0).abs() < 1e-3);
        assert_eq!(auto_zoom_db(1.5), 0.0);
        assert_eq!(auto_zoom_db(0.0), MAX_ZOOM_DB);
    }

    #[test]
    fn a_splat_keeps_its_total_brightness() {
        let mut trail = Trail::new(64);
        trail.splat(0.123, -0.456, 2.0);
        let total: f32 = trail.cells().iter().sum();
        assert!((total - 2.0).abs() < 1e-5);
        trail.fade(0.5);
        let total: f32 = trail.cells().iter().sum();
        assert!((total - 1.0).abs() < 1e-5);
    }

    #[test]
    fn a_line_lights_each_cell_it_crosses_about_equally() {
        let mut trail = Trail::new(64);
        trail.line((-0.9, 0.0), (0.9, 0.0), 1.0);
        let lit = trail.cells().iter().filter(|&&c| c > 0.0).count();
        assert!(lit > 50, "lit {lit} cells");
        let total: f32 = trail.cells().iter().sum();
        // About one cell's worth for each of the ~57 cells crossed.
        assert!((50.0..65.0).contains(&total), "total {total}");
    }

    #[test]
    fn points_outside_are_dropped() {
        let mut trail = Trail::new(16);
        trail.splat(1.5, 0.0, 1.0);
        assert!(trail.cells().iter().all(|&c| c == 0.0));
    }
}
