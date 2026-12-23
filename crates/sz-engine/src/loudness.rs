//! Stereo BS.1770 K weighting followed by a sliding three-second energy sum.
//! Storage and filter design are finished before publishing the graph.
use sz_protocol::SampleRate;

#[derive(Clone, Copy, Debug)]
struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
    z1: f64,
    z2: f64,
}
impl Biquad {
    fn new(rate: f64, shelf: bool) -> Self {
        let (hz, q) = if shelf {
            (1_681.974_450_955_533, 0.707_175_236_955_419_6)
        } else {
            (38.135_470_876_024_44, 0.500_327_037_323_877_3)
        };
        let k = (std::f64::consts::PI * hz / rate).tan();
        let d = 1.0 + k / q + k * k;
        let (b0, b1, b2) = if shelf {
            let high = 10_f64.powf(3.999_843_853_973_347 / 20.0);
            let middle = high.powf(0.499_666_774_154_541_6);
            (
                (high + middle * k / q + k * k) / d,
                2.0 * (k * k - high) / d,
                (high - middle * k / q + k * k) / d,
            )
        } else {
            (1.0, -2.0, 1.0)
        };
        Self {
            b0,
            b1,
            b2,
            a1: 2.0 * (k * k - 1.0) / d,
            a2: (1.0 - k / q + k * k) / d,
            z1: 0.0,
            z2: 0.0,
        }
    }
    fn sample(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.z1;
        self.z1 = self.b1 * x - self.a1 * y + self.z2;
        self.z2 = self.b2 * x - self.a2 * y;
        y
    }
}
#[derive(Debug)]
pub(super) struct Loudness {
    left: (Biquad, Biquad),
    right: (Biquad, Biquad),
    history: Vec<f32>,
    /// How much of `history` this measurement has written; older entries are stale.
    filled: usize,
    pos: usize,
    sum: f64,
    scale: f64,
}
impl Loudness {
    pub(super) fn new(rate: SampleRate) -> Self {
        let hz = f64::from(rate.hz());
        let pair = (Biquad::new(hz, true), Biquad::new(hz, false));
        Self {
            left: pair,
            right: pair,
            history: vec![0.0; 3 * rate.hz() as usize],
            filled: 0,
            pos: 0,
            sum: 0.0,
            scale: 1.0 / (3.0 * hz),
        }
    }
    /// Forgets the measurement without touching the history, so it is cheap on the audio thread.
    pub(super) fn stop(&mut self) {
        if self.filled == 0 {
            return;
        }
        for (a, b) in [&mut self.left, &mut self.right] {
            (a.z1, a.z2, b.z1, b.z2) = (0.0, 0.0, 0.0, 0.0);
        }
        (self.filled, self.pos, self.sum) = (0, 0, 0.0);
    }

    /// Mean power over the last three seconds, or `None` until three seconds have been measured.
    #[allow(clippy::cast_possible_truncation)]
    pub(super) fn power(&mut self, left: &[f32], right: &[f32]) -> Option<f32> {
        let window = self.history.len();
        for (&l, &r) in left.iter().zip(right) {
            let a = self.left.1.sample(self.left.0.sample(f64::from(l)));
            let b = self.right.1.sample(self.right.0.sample(f64::from(r)));
            let energy = (a * a + b * b) as f32;
            if let Some(old) = self.history.get_mut(self.pos) {
                if self.filled == window {
                    self.sum -= f64::from(*old);
                } else {
                    self.filled += 1;
                }
                self.sum += f64::from(energy);
                *old = energy;
            }
            self.pos += 1;
            if self.pos == window {
                self.pos = 0;
            }
        }
        (self.filled == window).then(|| (self.sum.max(0.0) * self.scale) as f32)
    }
}
#[test]
#[allow(clippy::cast_precision_loss)]
fn reference_tone_and_expiry() {
    let mut meter = Loudness::new(SampleRate::HZ_48000);
    let wave: Vec<_> = (0..143_999)
        .map(|i| (std::f32::consts::TAU * (i % 48) as f32 / 48.0).sin() * 0.1)
        .collect();
    assert_eq!(meter.power(&wave, &wave), None);
    let full = meter.power(&[0.0], &[0.0]);
    assert!(full.is_some_and(|p| (-0.691 + 10.0 * p.log10() + 20.0).abs() < 0.1));
    let zeros = vec![0.0; 150_000];
    assert!(meter.power(&zeros, &zeros).is_some_and(|p| p < 1e-12));
    // Stopping leaves nothing behind for the next measurement.
    meter.power(&wave, &wave);
    meter.stop();
    assert_eq!(meter.power(&[0.0], &[0.0]), None);
    assert!(meter.power(&zeros, &zeros).is_some_and(|p| p < 1e-12));
}
