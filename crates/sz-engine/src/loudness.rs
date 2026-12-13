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
            pos: 0,
            sum: 0.0,
            scale: 1.0 / (3.0 * hz),
        }
    }
    #[allow(clippy::cast_possible_truncation)]
    pub(super) fn power(&mut self, left: &[f32], right: &[f32]) -> f32 {
        for (&l, &r) in left.iter().zip(right) {
            let a = self.left.1.sample(self.left.0.sample(f64::from(l)));
            let b = self.right.1.sample(self.right.0.sample(f64::from(r)));
            let energy = (a * a + b * b) as f32;
            if let Some(old) = self.history.get_mut(self.pos) {
                self.sum += f64::from(energy) - f64::from(*old);
                *old = energy;
            }
            self.pos += 1;
            if self.pos == self.history.len() {
                self.pos = 0;
            }
        }
        (self.sum.max(0.0) * self.scale) as f32
    }
}
#[test]
#[allow(clippy::cast_precision_loss)]
fn reference_tone_and_expiry() {
    let mut middle = Loudness::new(SampleRate::HZ_48000);
    let wave: Vec<_> = (0..144_000)
        .map(|i| (std::f32::consts::TAU * (i % 48) as f32 / 48.0).sin() * 0.1)
        .collect();
    let power = middle.power(&wave, &wave);
    assert!((-0.691 + 10.0 * power.log10() + 20.0).abs() < 0.1);
    let zeros = vec![0.0; 150_000];
    assert!(middle.power(&zeros, &zeros) < 1e-12);
}
