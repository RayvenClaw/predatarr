//! The inverse transforms of ATSC A/52:2012 section 7.9.4, in the standard's own steps, and the
//! window (a Kaiser-Bessel derived window, alpha 5).

use std::sync::OnceLock;

type C = (f32, f32);

fn mul(a: C, b: C) -> C {
    (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0)
}

struct Fft {
    rev: Vec<usize>,
    twiddles: Vec<C>,
}

impl Fft {
    fn new(n: usize) -> Fft {
        let bits = n.trailing_zeros();
        let rev = (0..n).map(|i| i.reverse_bits() >> (usize::BITS - bits)).collect();
        let twiddles = (0..n / 2)
            .map(|k| {
                let a = 2.0 * std::f64::consts::PI * k as f64 / n as f64;
                (a.cos() as f32, a.sin() as f32)
            })
            .collect();
        Fft { rev, twiddles }
    }

    /// The complex inverse transform without scaling, in place.
    fn run(&self, z: &mut [C]) {
        let n = z.len();
        for (i, &r) in self.rev.iter().enumerate() {
            if i < r {
                z.swap(i, r);
            }
        }
        let mut size = 2;
        while size <= n {
            let step = n / size;
            for block in z.chunks_exact_mut(size) {
                let (lo, hi) = block.split_at_mut(size / 2);
                for (k, (a, b)) in lo.iter_mut().zip(hi).enumerate() {
                    let t = mul(*b, self.twiddles[k * step]);
                    *b = (a.0 - t.0, a.1 - t.1);
                    *a = (a.0 + t.0, a.1 + t.1);
                }
            }
            size *= 2;
        }
    }
}

struct Tables {
    window: [f32; 256],
    long: Vec<C>,
    short: Vec<C>,
    fft_long: Fft,
    fft_short: Fft,
}

fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    for k in 1..60 {
        term *= (x / (2.0 * f64::from(k))) * (x / (2.0 * f64::from(k)));
        sum += term;
    }
    sum
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let n = 256usize;
        let kaiser: Vec<f64> = (0..=n)
            .map(|i| {
                let r = 2.0 * i as f64 / n as f64 - 1.0;
                bessel_i0(std::f64::consts::PI * 5.0 * (1.0 - r * r).max(0.0).sqrt())
            })
            .collect();
        let total: f64 = kaiser.iter().sum();
        let mut window = [0f32; 256];
        let mut sum = 0.0;
        for (w, k) in window.iter_mut().zip(&kaiser) {
            sum += k;
            *w = (sum / total).sqrt() as f32;
        }
        let turn = |k: usize, by: f64| {
            let a = 2.0 * std::f64::consts::PI * (8 * k + 1) as f64 / by;
            (-a.cos() as f32, -a.sin() as f32)
        };
        Tables {
            window,
            long: (0..128).map(|k| turn(k, 8.0 * 512.0)).collect(),
            short: (0..64).map(|k| turn(k, 4.0 * 512.0)).collect(),
            fft_long: Fft::new(128),
            fft_short: Fft::new(64),
        }
    })
}

#[cfg(test)]
pub(super) fn window() -> &'static [f32; 256] {
    &tables().window
}

/// Steps 2 to 4 of either transform.
fn turn_around(x: &[f32], turn: &[C], fft: &Fft, y: &mut [C]) {
    let n = y.len();
    for (k, z) in y.iter_mut().enumerate() {
        *z = mul((x[2 * n - 2 * k - 1], x[2 * k]), turn[k]);
    }
    fft.run(y);
    for (z, t) in y.iter_mut().zip(turn) {
        *z = mul(*z, *t);
    }
}

/// One block: the 256 coefficients become 256 samples, and `delay` keeps the rest for the next block.
pub(super) fn block(coef: &[f32; 256], short: bool, delay: &mut [f32; 256], pcm: &mut [f32]) {
    let t = tables();
    let w = &t.window;
    let mut x = [0f32; 512];
    if short {
        let mut x1 = [0f32; 128];
        let mut x2 = [0f32; 128];
        for k in 0..128 {
            x1[k] = coef[2 * k];
            x2[k] = coef[2 * k + 1];
        }
        let (mut y1, mut y2) = ([(0f32, 0f32); 64], [(0f32, 0f32); 64]);
        turn_around(&x1, &t.short, &t.fft_short, &mut y1);
        turn_around(&x2, &t.short, &t.fft_short, &mut y2);
        for n in 0..64 {
            x[2 * n] = -y1[n].1 * w[2 * n];
            x[2 * n + 1] = y1[63 - n].0 * w[2 * n + 1];
            x[128 + 2 * n] = -y1[n].0 * w[128 + 2 * n];
            x[129 + 2 * n] = y1[63 - n].1 * w[129 + 2 * n];
            x[256 + 2 * n] = -y2[n].0 * w[255 - 2 * n];
            x[257 + 2 * n] = y2[63 - n].1 * w[254 - 2 * n];
            x[384 + 2 * n] = y2[n].1 * w[127 - 2 * n];
            x[385 + 2 * n] = -y2[63 - n].0 * w[126 - 2 * n];
        }
    } else {
        let mut y = [(0f32, 0f32); 128];
        turn_around(coef, &t.long, &t.fft_long, &mut y);
        for n in 0..64 {
            x[2 * n] = -y[64 + n].1 * w[2 * n];
            x[2 * n + 1] = y[63 - n].0 * w[2 * n + 1];
            x[128 + 2 * n] = -y[n].0 * w[128 + 2 * n];
            x[129 + 2 * n] = y[127 - n].1 * w[129 + 2 * n];
            x[256 + 2 * n] = -y[64 + n].0 * w[255 - 2 * n];
            x[257 + 2 * n] = y[63 - n].1 * w[254 - 2 * n];
            x[384 + 2 * n] = y[n].1 * w[127 - 2 * n];
            x[385 + 2 * n] = -y[127 - n].0 * w[126 - 2 * n];
        }
    }
    for n in 0..256 {
        pcm[n] = 2.0 * (x[n] + delay[n]);
        delay[n] = x[256 + n];
    }
}
