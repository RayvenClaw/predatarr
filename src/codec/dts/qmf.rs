//! The 32-band synthesis filter bank of C.3.6 and the LFE interpolation of C.3.7.

use std::sync::OnceLock;

use super::tables::{LFE_FIR_64, LFE_FIR_128, QMF_LOSSY, QMF_PERFECT};

/// The cosine modulation of `PreCalCosMod`: two 16 x 16 matrices and two rows of 16 output gains.
struct Cos {
    a: [[f32; 16]; 16],
    b: [[f32; 16]; 16],
    sum: [f32; 16],
    diff: [f32; 16],
}

fn cos_tables() -> &'static Cos {
    static COS: OnceLock<Cos> = OnceLock::new();
    COS.get_or_init(|| {
        use std::f64::consts::PI;
        let mut c = Cos { a: [[0.0; 16]; 16], b: [[0.0; 16]; 16], sum: [0.0; 16], diff: [0.0; 16] };
        for k in 0..16 {
            for i in 0..16 {
                c.a[k][i] = (((2 * i + 1) * (2 * k + 1)) as f64 * PI / 64.0).cos() as f32;
                c.b[k][i] = ((i * (2 * k + 1)) as f64 * PI / 32.0).cos() as f32;
            }
            c.sum[k] = (0.25 / (2.0 * ((2 * k + 1) as f64 * PI / 128.0).cos())) as f32;
            c.diff[k] = (-0.25 / (2.0 * ((2 * k + 1) as f64 * PI / 128.0).sin())) as f32;
        }
        c
    })
}

/// The history of one channel's synthesis: the last 512 modulated values and the half of the output that
/// overlaps into the next 32 samples.
#[derive(Clone)]
pub(super) struct Qmf {
    x: [f32; 512],
    z: [f32; 32],
}

impl Qmf {
    pub(super) const fn new() -> Qmf {
        Qmf { x: [0.0; 512], z: [0.0; 32] }
    }

    /// One sample of each of the 32 subbands in, 32 output samples out. `perfect` picks the filter (FILTS).
    pub(super) fn synth(&mut self, sub: &[f32; 32], perfect: bool, out: &mut [f32; 32]) {
        let c = cos_tables();
        let coef = if perfect { &QMF_PERFECT } else { &QMF_LOSSY };
        // The newest 32 values go to the front.
        self.x.copy_within(0..480, 32);
        let mut odd = [0f32; 16];
        let mut even = [0f32; 16];
        for i in 0..16 {
            even[i] = sub[2 * i] + sub[2 * i + 1];
            odd[i] = if i > 0 { sub[2 * i] + sub[2 * i - 1] } else { sub[0] };
        }
        for k in 0..16 {
            let mut a = 0f32;
            let mut b = 0f32;
            for i in 0..16 {
                a += even[i] * c.a[k][i];
                b += odd[i] * c.b[k][i];
            }
            self.x[k] = c.sum[k] * (a + b);
            self.x[31 - k] = c.diff[k] * (a - b);
        }
        let mut next = [0f32; 32];
        for i in 0..32 {
            let k = 31 - i;
            let (mut now, mut later) = (self.z[i], 0f32);
            for j in (0..512).step_by(64) {
                now += coef[i + j] * (self.x[i + j] - self.x[j + k]);
                later += coef[32 + i + j] * (-self.x[i + j] - self.x[j + k]);
            }
            out[i] = now;
            next[i] = later;
        }
        self.z = next;
    }
}

/// D.8's column for interpolation by 128 as ffmpeg's decoder, and so real encoders, read it: in the
/// upper half of every 128 coefficients, the entries run backwards within each group of four. Measured
/// with a stream whose only LFE energy is in one sample (the printed order gives the right values for the
/// first 64 outputs of a block and wrong ones for the next 64); the 64-fold column needs no change.
fn lfe_128() -> &'static [f32; 512] {
    static FIR: OnceLock<[f32; 512]> = OnceLock::new();
    FIR.get_or_init(|| {
        let mut c = LFE_FIR_128;
        for i in 0..512 {
            if i % 128 >= 64 {
                c[i] = LFE_FIR_128[(i & !3) + 3 - (i & 3)];
            }
        }
        c
    })
}

/// The LFE channel's decimated samples of the frames before (the newest last).
#[derive(Clone)]
pub(super) struct Lfe {
    history: [f32; 8],
}

impl Lfe {
    pub(super) const fn new() -> Lfe {
        Lfe { history: [0.0; 8] }
    }

    /// Interpolates `samples` decimated samples by `factor` (64 or 128) into `out`, which holds
    /// `samples * factor` values.
    pub(super) fn interpolate(&mut self, samples: &[f32], factor: usize, out: &mut [f32]) {
        let coef: &[f32; 512] = if factor == 64 { &LFE_FIR_64 } else { lfe_128() };
        let taps = 512 / factor;
        for (d, &s) in samples.iter().enumerate() {
            self.history.copy_within(1..8, 0);
            self.history[7] = s;
            for (k, o) in out[d * factor..(d + 1) * factor].iter_mut().enumerate() {
                let mut acc = 0f32;
                for j in 0..taps {
                    acc += self.history[7 - j] * coef[k + j * factor];
                }
                *o = acc;
            }
        }
    }
}
