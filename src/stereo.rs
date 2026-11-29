//! What runs on the audio thread: the monitor modes, the stereo meters and the ring of samples
//! the scope draws from. Everything allocates in `new()`, so the per-sample paths are safe on the
//! audio thread.

use nice_plug::prelude::Enum;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// Energy below this counts as silence, so the ratios never divide by zero.
const ENERGY_FLOOR: f32 = 1e-10;

/// Mid and side of a stereo pair, scaled so a mono signal's mid equals each channel.
pub fn mid_side(left: f32, right: f32) -> (f32, f32) {
    (0.5 * (left + right), 0.5 * (left - right))
}

/// What the plugin sends to its output. The scope and meters always show the input.
#[derive(Enum, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Monitor {
    #[id = "stereo"]
    #[name = "Stereo"]
    Stereo,
    #[id = "left"]
    #[name = "Left"]
    Left,
    #[id = "right"]
    #[name = "Right"]
    Right,
    #[id = "mid"]
    #[name = "Mid"]
    Mid,
    #[id = "side"]
    #[name = "Side"]
    Side,
}

impl Monitor {
    /// The output pair for one input pair. Every mode but Stereo plays one signal on both
    /// channels, so it can be heard on its own.
    pub fn apply(self, left: f32, right: f32) -> (f32, f32) {
        let (mid, side) = mid_side(left, right);
        let mono = match self {
            Monitor::Stereo => return (left, right),
            Monitor::Left => left,
            Monitor::Right => right,
            Monitor::Mid => mid,
            Monitor::Side => side,
        };
        (mono, mono)
    }
}

/// Running stereo measurements: peaks of left, right, mid and side, and the energies behind the
/// correlation, width and balance.
pub struct StereoMeter {
    /// How much of the running means each sample keeps, from the integration time.
    keep: f32,
    /// Running means of L², R², L·R, M² and S².
    ll: f32,
    rr: f32,
    lr: f32,
    mm: f32,
    ss: f32,
    /// The highest absolute sample of L, R, M and S since the last `take_peaks()`.
    peaks: [f32; 4],
}

/// One reading of a [`StereoMeter`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    /// From 1 for mono through 0 for unrelated channels to -1 for one channel inverted.
    pub correlation: f32,
    /// Side energy over mid energy, as a fraction: 0 for mono, 1 when the side is as loud as
    /// the mid (unrelated channels of equal level), above 1 when the side is louder.
    pub width: f32,
    /// Left energy over right energy in dB: positive leans left.
    pub balance_db: f32,
}

impl StereoMeter {
    /// `seconds` is the integration time of the correlation, width and balance.
    pub fn new(sample_rate: f32, seconds: f32) -> Self {
        Self {
            keep: (-1.0 / (sample_rate * seconds)).exp(),
            ll: 0.0,
            rr: 0.0,
            lr: 0.0,
            mm: 0.0,
            ss: 0.0,
            peaks: [0.0; 4],
        }
    }

    pub fn reset(&mut self) {
        self.ll = 0.0;
        self.rr = 0.0;
        self.lr = 0.0;
        self.mm = 0.0;
        self.ss = 0.0;
        self.peaks = [0.0; 4];
    }

    pub fn push(&mut self, left: f32, right: f32) {
        let (mid, side) = mid_side(left, right);
        let k = self.keep;
        let blend = |mean: &mut f32, x: f32| *mean = k * *mean + (1.0 - k) * x;
        blend(&mut self.ll, left * left);
        blend(&mut self.rr, right * right);
        blend(&mut self.lr, left * right);
        blend(&mut self.mm, mid * mid);
        blend(&mut self.ss, side * side);
        for (peak, x) in self.peaks.iter_mut().zip([left, right, mid, side]) {
            *peak = peak.max(x.abs());
        }
    }

    /// The peaks of L, R, M and S since the last call, as gains, and starts over.
    pub fn take_peaks(&mut self) -> [f32; 4] {
        std::mem::take(&mut self.peaks)
    }

    pub fn reading(&self) -> Reading {
        let silent = self.ll + self.rr < ENERGY_FLOOR;
        if silent {
            return Reading { correlation: 1.0, width: 0.0, balance_db: 0.0 };
        }
        let correlation = if self.ll * self.rr > ENERGY_FLOOR * ENERGY_FLOOR {
            (self.lr / (self.ll * self.rr).sqrt()).clamp(-1.0, 1.0)
        } else {
            // One channel is silent: the other has nothing to correlate with.
            0.0
        };
        let width = self.ss / self.mm.max(ENERGY_FLOOR);
        let balance_db = 10.0 * (self.ll.max(ENERGY_FLOOR) / self.rr.max(ENERGY_FLOOR)).log10();
        Reading {
            correlation,
            width: width.min(100.0),
            balance_db: balance_db.clamp(-60.0, 60.0),
        }
    }
}

/// A fixed ring of the latest sample pairs, written by the audio thread and read by the editor
/// without locks. Each pair is packed into one `AtomicU64`, so a pair is never torn.
pub struct SampleRing {
    pairs: Vec<AtomicU64>,
    /// How many pairs have ever been written. The newest is at `(written - 1) % len`.
    written: AtomicUsize,
}

impl SampleRing {
    pub fn new(capacity: usize) -> Self {
        Self {
            pairs: (0..capacity).map(|_| AtomicU64::new(0)).collect(),
            written: AtomicUsize::new(0),
        }
    }

    pub fn capacity(&self) -> usize {
        self.pairs.len()
    }

    /// Adds a pair. Only one thread may write.
    pub fn push(&self, left: f32, right: f32) {
        let n = self.written.load(Ordering::Relaxed);
        let packed = (left.to_bits() as u64) << 32 | right.to_bits() as u64;
        self.pairs[n % self.pairs.len()].store(packed, Ordering::Relaxed);
        self.written.store(n.wrapping_add(1), Ordering::Release);
    }

    pub fn written(&self) -> usize {
        self.written.load(Ordering::Acquire)
    }

    /// Calls `f` with each pair written after the first `from`, oldest first, and returns the
    /// count to pass next time. If more than half the ring was written since, only the newest
    /// half is read, so the writer can't overwrite a pair while it's read.
    pub fn read_since(&self, from: usize, mut f: impl FnMut(f32, f32)) -> usize {
        let to = self.written();
        let newest = self.pairs.len() / 2;
        let start = if to.wrapping_sub(from) > newest { to.wrapping_sub(newest) } else { from };
        let mut n = start;
        while n != to {
            let packed = self.pairs[n % self.pairs.len()].load(Ordering::Relaxed);
            f(f32::from_bits((packed >> 32) as u32), f32::from_bits(packed as u32));
            n = n.wrapping_add(1);
        }
        to
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    const SR: f32 = 48_000.0;

    /// Runs one second of `signal(t)` through a fresh meter.
    fn measure(signal: impl Fn(f32) -> (f32, f32)) -> StereoMeter {
        let mut meter = StereoMeter::new(SR, 0.3);
        for i in 0..SR as usize {
            let (l, r) = signal(i as f32 / SR);
            meter.push(l, r);
        }
        meter
    }

    fn sine(freq: f32, t: f32) -> f32 {
        (TAU * freq * t).sin()
    }

    /// A deterministic white noise in -1..1.
    fn noise(seed: &mut u32) -> f32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        *seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    }

    #[test]
    fn mono_reads_full_correlation_and_no_width() {
        let r = measure(|t| (sine(440.0, t), sine(440.0, t))).reading();
        assert!((r.correlation - 1.0).abs() < 1e-3, "{r:?}");
        assert!(r.width < 1e-3, "{r:?}");
        assert!(r.balance_db.abs() < 0.01, "{r:?}");
    }

    #[test]
    fn an_inverted_channel_reads_minus_one_and_all_side() {
        let r = measure(|t| (sine(440.0, t), -sine(440.0, t))).reading();
        assert!((r.correlation + 1.0).abs() < 1e-3, "{r:?}");
        assert!(r.width > 50.0, "{r:?}");
    }

    #[test]
    fn unrelated_channels_read_near_zero_and_full_width() {
        let (mut a, mut b) = (1u32, 0x9e37_79b9u32);
        let mut meter = StereoMeter::new(SR, 0.3);
        for _ in 0..SR as usize {
            meter.push(noise(&mut a), noise(&mut b));
        }
        let r = meter.reading();
        assert!(r.correlation.abs() < 0.1, "{r:?}");
        assert!((r.width - 1.0).abs() < 0.2, "{r:?}");
    }

    #[test]
    fn a_hard_left_signal_reads_balance_left_and_no_correlation() {
        let r = measure(|t| (sine(440.0, t), 0.0)).reading();
        assert_eq!(r.correlation, 0.0);
        assert!(r.balance_db > 50.0, "{r:?}");
        // Hard left is as much side as mid.
        assert!((r.width - 1.0).abs() < 1e-3, "{r:?}");
    }

    #[test]
    fn a_6_db_lean_reads_6_db_of_balance() {
        let r = measure(|t| (sine(440.0, t), 0.5 * sine(440.0, t))).reading();
        assert!((r.balance_db - 6.02).abs() < 0.05, "{r:?}");
        assert!((r.correlation - 1.0).abs() < 1e-3, "{r:?}");
    }

    #[test]
    fn silence_reads_mono_and_centred() {
        let r = measure(|_| (0.0, 0.0)).reading();
        assert_eq!(r, Reading { correlation: 1.0, width: 0.0, balance_db: 0.0 });
    }

    #[test]
    fn peaks_follow_left_right_mid_and_side() {
        let mut meter = measure(|t| (sine(100.0, t), 0.5 * sine(100.0, t)));
        let [l, r, m, s] = meter.take_peaks();
        assert!((l - 1.0).abs() < 1e-3 && (r - 0.5).abs() < 1e-3);
        assert!((m - 0.75).abs() < 1e-3 && (s - 0.25).abs() < 1e-3);
        assert_eq!(meter.take_peaks(), [0.0; 4]);
    }

    #[test]
    fn monitor_modes_solo_each_signal() {
        let (l, r) = (0.8, 0.2);
        assert_eq!(Monitor::Stereo.apply(l, r), (0.8, 0.2));
        assert_eq!(Monitor::Left.apply(l, r), (0.8, 0.8));
        assert_eq!(Monitor::Right.apply(l, r), (0.2, 0.2));
        assert_eq!(Monitor::Mid.apply(l, r), (0.5, 0.5));
        let (s, _) = Monitor::Side.apply(l, r);
        assert!((s - 0.3).abs() < 1e-6);
    }

    #[test]
    fn mid_plus_side_gives_back_left_and_mid_minus_side_right() {
        let (m, s) = mid_side(0.7, -0.1);
        assert!((m + s - 0.7).abs() < 1e-6 && (m - s + 0.1).abs() < 1e-6);
    }

    #[test]
    fn the_ring_hands_over_each_pair_once_in_order() {
        let ring = SampleRing::new(16);
        for i in 0..5 {
            ring.push(i as f32, -(i as f32));
        }
        let mut seen = Vec::new();
        let next = ring.read_since(0, |l, r| seen.push((l, r)));
        assert_eq!(next, 5);
        assert_eq!(seen, (0..5).map(|i| (i as f32, -(i as f32))).collect::<Vec<_>>());
        seen.clear();
        assert_eq!(ring.read_since(next, |l, r| seen.push((l, r))), 5);
        assert!(seen.is_empty());
    }

    #[test]
    fn a_reader_that_fell_behind_gets_the_newest_half() {
        let ring = SampleRing::new(16);
        for i in 0..40 {
            ring.push(i as f32, 0.0);
        }
        let mut seen = Vec::new();
        ring.read_since(0, |l, _| seen.push(l));
        assert_eq!(seen, (32..40).map(|i| i as f32).collect::<Vec<_>>());
    }
}
