//! The little arithmetic the models need: a matrix kernel, an eight-lane FFT, ln, exp, dot. AVX2 when the processor has it.
use std::sync::LazyLock;

/// Runs a body compiled for AVX2 where there is AVX2, else as it is.
macro_rules! fast {
    ($(#[$m:meta])* $v:vis fn $n:ident($($a:ident : $t:ty),* $(,)?) $(-> $r:ty)? $body:block) => {
        $(#[$m])*
        $v fn $n($($a: $t),*) $(-> $r)? {
            #[inline(always)]
            fn body($($a: $t),*) $(-> $r)? $body
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx2,fma")]
                fn wide($($a: $t),*) $(-> $r)? { body($($a),*) }
                // SAFETY: only where the processor has both.
                if $crate::math::avx2() { return unsafe { wide($($a),*) }; }
            }
            body($($a),*)
        }
    };
}
pub(crate) use fast;

pub fn avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        static HAS: LazyLock<bool> = LazyLock::new(|| is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma") && !(cfg!(test) && std::env::var_os("RUNE_NO_AVX2").is_some()));
        return *HAS;
    }
    #[allow(unreachable_code)]
    false
}

/// Natural logarithm of a positive number, to float precision (Cephes), without a branch.
#[inline(always)]
pub fn ln(x: f32) -> f32 {
    let i = x.to_bits();
    let e = (i.wrapping_sub(0x3f35_04f3) as i32) >> 23;
    let f = f32::from_bits(i.wrapping_sub((e as u32) << 23)) - 1.0;
    let e = e as f32;
    let z = f * f;
    let mut p = 7.037_683_6e-2f32;
    for c in [-1.151_461e-1, 1.167_699_9e-1, -1.242_014_1e-1, 1.424_932_3e-1, -1.666_805_8e-1, 2.000_071_5e-1, -2.499_999_4e-1, 3.333_333e-1] { p = p * f + c; }
    f + (p * f * z + e * -2.121_944_4e-4 - 0.5 * z) + e * 0.693_359_4
}
#[inline(always)]
pub fn exp(x: f32) -> f32 {
    let x = x.clamp(-87.0, 88.0);
    const ROUND: f32 = 12_582_912.0;
    let n = (x * std::f32::consts::LOG2_E + ROUND) - ROUND;
    let x = x - n * 0.693_359_4 + n * 2.121_944_4e-4;
    let mut p = 1.987_569_1e-4f32;
    for c in [1.398_199_9e-3, 8.333_452e-3, 4.166_579_6e-2, 1.666_666_5e-1, 0.5] { p = p * x + c; }
    (1.0 + x + x * x * p) * f32::from_bits(((n as i32 + 127) as u32) << 23)
}
#[inline(always)]
pub fn sigmoid(x: f32) -> f32 { 1.0 / (1.0 + exp(-x)) }
#[inline(always)]
pub fn tanh(x: f32) -> f32 { 1.0 - 2.0 / (exp(2.0 * x) + 1.0) }

fast! { pub fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut s = [0f32; 32];
    let (x, y) = (a.chunks_exact(32), b.chunks_exact(32));
    let rest: f32 = x.remainder().iter().zip(y.remainder()).map(|(a, b)| a * b).sum();
    for (x, y) in x.zip(y) { for i in 0..32 { s[i] += x[i] * y[i]; } }
    s.iter().sum::<f32>() + rest
} }

/// A dense layer or a convolution: `out[o] = bias[o] + Σ taps, inputs: weight · input`, for many places in one go.
pub struct Dense {
    inputs: usize,
    outputs: usize,
    taps: usize,
    /// Outputs worked out together, in eights.
    v: usize,
    /// Block of `v*8` outputs, then tap, then input, then output.
    w: Vec<f32>,
    b: Vec<f32>,
}

impl Dense {
    /// `w` as ONNX has it: outputs × inputs × taps. `outputs` is a multiple of `v * 8`.
    pub fn new(inputs: usize, outputs: usize, taps: usize, v: usize, w: &[f32], b: Vec<f32>) -> Dense {
        assert!(w.len() == inputs * outputs * taps && b.len() == outputs && outputs % (v * 8) == 0 && matches!(v, 1..=4 | 8));
        let mut p = Vec::with_capacity(w.len());
        for block in (0..outputs).step_by(v * 8) { for t in 0..taps { for i in 0..inputs { for o in block..block + v * 8 { p.push(w[(o * inputs + i) * taps + t]); } } } }
        Dense { inputs, outputs, taps, v, w: p, b }
    }

    /// `n` places: place `p` reads `inputs` numbers at `p * step + taps[t]` for each tap and writes `outputs` ones at `p * self.outputs`.
    pub fn run(&self, x: &[f32], taps: &[usize], step: usize, n: usize, out: &mut [f32]) {
        assert!(n > 0 && taps.len() == self.taps && out.len() >= n * self.outputs);
        assert!(taps.iter().all(|t| t + (n - 1) * step + self.inputs <= x.len()));
        let most = match self.v { 1..=3 => 4, 4 => 2, _ => 1 };
        for (k, w) in self.w.chunks_exact(self.taps * self.inputs * self.v * 8).enumerate() {
            let first = k * self.v * 8;
            let b = &self.b[first..first + self.v * 8];
            let mut p = 0;
            while p < n {
                let now = match n - p { l if l >= most => most, 2 | 3 if most > 2 => 2, _ => 1 };
                // SAFETY: the asserts above cover every place, tap and input read, and every output written.
                unsafe {
                    let (x, o) = (x.as_ptr().add(p * step), out.as_mut_ptr().add(p * self.outputs + first));
                    let a = Args { x, taps, step, inputs: self.inputs, w: w.as_ptr(), b: b.as_ptr(), o, stride: self.outputs };
                    match (self.v, now) {
                        (1, 4) => a.go::<1, 4>(), (1, 2) => a.go::<1, 2>(), (1, 1) => a.go::<1, 1>(),
                        (2, 4) => a.go::<2, 4>(), (2, 2) => a.go::<2, 2>(), (2, 1) => a.go::<2, 1>(),
                        (3, 4) => a.go::<3, 4>(), (3, 2) => a.go::<3, 2>(), (3, 1) => a.go::<3, 1>(),
                        (4, 2) => a.go::<4, 2>(), (4, 1) => a.go::<4, 1>(),
                        _ => a.go::<8, 1>(),
                    }
                }
                p += now;
            }
        }
    }
}

struct Args<'a> { x: *const f32, taps: &'a [usize], step: usize, inputs: usize, w: *const f32, b: *const f32, o: *mut f32, stride: usize }
impl Args<'_> {
    #[inline(always)]
    unsafe fn go<const V: usize, const P: usize>(&self) {
        #[cfg(target_arch = "x86_64")]
        if avx2() { return unsafe { self.wide::<V, P>() }; }
        unsafe { self.plain::<V, P>() }
    }
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2,fma")]
    unsafe fn wide<const V: usize, const P: usize>(&self) {
        use std::arch::x86_64::*;
        unsafe {
            let mut acc = [[_mm256_setzero_ps(); V]; P];
            for a in &mut acc { for (v, a) in a.iter_mut().enumerate() { *a = _mm256_loadu_ps(self.b.add(v * 8)); } }
            let mut w = self.w;
            for &t in self.taps {
                let mut x = self.x.add(t);
                for _ in 0..self.inputs {
                    let mut ws = [_mm256_setzero_ps(); V];
                    for (v, y) in ws.iter_mut().enumerate() { *y = _mm256_loadu_ps(w.add(v * 8)); }
                    for (p, a) in acc.iter_mut().enumerate() {
                        let k = _mm256_broadcast_ss(&*x.add(p * self.step));
                        for (a, y) in a.iter_mut().zip(&ws) { *a = _mm256_fmadd_ps(k, *y, *a); }
                    }
                    w = w.add(V * 8);
                    x = x.add(1);
                }
            }
            for (p, a) in acc.iter().enumerate() { for (v, a) in a.iter().enumerate() { _mm256_storeu_ps(self.o.add(p * self.stride + v * 8), *a); } }
        }
    }
    unsafe fn plain<const V: usize, const P: usize>(&self) {
        unsafe {
            for p in 0..P {
                let mut acc = [[0f32; 8]; V];
                for (v, a) in acc.iter_mut().enumerate() { *a = *self.b.add(v * 8).cast(); }
                let mut w = self.w;
                for &t in self.taps {
                    for i in 0..self.inputs {
                        let k = *self.x.add(t + p * self.step + i);
                        for (v, a) in acc.iter_mut().enumerate() { let y: [f32; 8] = *w.add(v * 8).cast(); for l in 0..8 { a[l] += k * y[l]; } }
                        w = w.add(V * 8);
                    }
                }
                for (v, a) in acc.iter().enumerate() { *self.o.add(p * self.stride + v * 8).cast() = *a; }
            }
        }
    }
}

/// Eight numbers worked on together: eight frames of sound side by side.
pub type L = [f32; 8];
#[inline(always)]
fn add(a: L, b: L) -> L { let mut r = a; for i in 0..8 { r[i] += b[i]; } r }
#[inline(always)]
fn sub(a: L, b: L) -> L { let mut r = a; for i in 0..8 { r[i] -= b[i]; } r }
#[inline(always)]
fn mul(a: L, k: f32) -> L { let mut r = a; for v in &mut r { *v *= k; } r }

/// Eight real FFTs of `2 * half` samples at once, as power spectra.
pub struct Spectra {
    half: usize,
    window: Vec<f32>,
    /// cos, sin of 2πk/(2·half).
    turn: Vec<(f32, f32)>,
    flip: Vec<u16>,
    re: Vec<L>,
    im: Vec<L>,
    /// `half + 1` rows, one lane a frame.
    pub power: Vec<L>,
}
impl Spectra {
    /// `window`: as long as the FFT (a power of two).
    pub fn new(window: Vec<f32>) -> Spectra {
        let half = window.len() / 2;
        assert!(half.is_power_of_two() && window.len() == half * 2);
        let bits = half.trailing_zeros();
        let turn = (0..=half).map(|k| { let a = std::f64::consts::PI * k as f64 / half as f64; (a.cos() as f32, a.sin() as f32) }).collect();
        let flip = (0..half).map(|i| ((i as u32).reverse_bits() >> (32 - bits)) as u16).collect();
        Spectra { half, window, turn, flip, re: vec![[0.0; 8]; half], im: vec![[0.0; 8]; half], power: vec![[0.0; 8]; half + 1] }
    }
    /// The frames starting at `lane * hop` in `x`; `lanes` of them (the other lanes hold nothing of use).
    pub fn run(&mut self, x: &[f32], hop: usize, lanes: usize) {
        assert!((1..=8).contains(&lanes) && x.len() >= (lanes - 1) * hop + self.half * 2);
        spectra(self, x, hop, lanes);
    }
}
fast! { fn spectra(s: &mut Spectra, x: &[f32], hop: usize, lanes: usize) {
    let half = s.half;
    let (re, im) = (&mut s.re[..half], &mut s.im[..half]);
    for lane in 0..lanes {
        let x = &x[lane * hop..][..half * 2];
        for i in 0..half {
            let at = s.flip[i] as usize & (half - 1);
            re[at][lane] = x[2 * i] * s.window[2 * i];
            im[at][lane] = x[2 * i + 1] * s.window[2 * i + 1];
        }
    }
    let mut len = 1;
    while len < half {
        for start in (0..half).step_by(len * 2) {
            for k in 0..len {
                let (c, d) = s.turn[k * (half / len)];
                let (i, j) = (start + k, start + k + len);
                let (xr, xi) = if k == 0 { (re[j], im[j]) } else {
                    (add(mul(re[j], c), mul(im[j], d)), sub(mul(im[j], c), mul(re[j], d)))
                };
                let (ur, ui) = (re[i], im[i]);
                re[i] = add(ur, xr); im[i] = add(ui, xi);
                re[j] = sub(ur, xr); im[j] = sub(ui, xi);
            }
        }
        len *= 2;
    }
    // The even and odd samples' halves put together: X[k] = E[k] + e^(-iπk/half) O[k].
    for k in 0..=half {
        let (a, b) = (k & (half - 1), (half - k) & (half - 1));
        let (c, d) = s.turn[k];
        let mut p = [0f32; 8];
        for l in 0..8 {
            let (er, ei) = (0.5 * (re[a][l] + re[b][l]), 0.5 * (im[a][l] - im[b][l]));
            let (or, oi) = (0.5 * (im[a][l] + im[b][l]), 0.5 * (re[b][l] - re[a][l]));
            let (r, i) = (er + c * or + d * oi, ei + c * oi - d * or);
            p[l] = r * r + i * i;
        }
        s.power[k] = p;
    }
} }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ln_exp_and_friends_are_right() {
        for i in 1..4000 {
            let x = i as f32 * 0.37;
            assert!((ln(x) - x.ln()).abs() <= 2e-6 * x.ln().abs().max(1.0), "{x}");
            let y = (i as f32 - 2000.0) * 0.02;
            assert!((exp(y) / y.exp() - 1.0).abs() < 1e-5, "{y} {} {}", exp(y), y.exp());
            assert!((tanh(y) - y.tanh()).abs() < 1e-6 && (sigmoid(y) - 1.0 / (1.0 + (-y).exp())).abs() < 1e-6);
        }
        assert!((ln(1e-10) + 23.02585).abs() < 1e-4);
        assert!(exp(-1000.0) < 1e-37 && exp(1000.0).is_finite());
    }
    #[test]
    fn spectra_are_a_plain_dft() {
        let n = 64;
        let x: Vec<f32> = (0..n + 7 * 5).map(|i| ((i * i * 7919) % 101) as f32 / 50.0 - 1.0).collect();
        let window: Vec<f32> = (0..n).map(|i| 0.5 - 0.5 * (i as f32 * 0.098).cos()).collect();
        let mut s = Spectra::new(window.clone());
        s.run(&x, 5, 8);
        for lane in 0..8 { for k in 0..=n / 2 {
            let (mut r, mut i) = (0f64, 0f64);
            for t in 0..n { let a = std::f64::consts::TAU * (k * t) as f64 / n as f64; let v = (x[lane * 5 + t] * window[t]) as f64; r += v * a.cos(); i -= v * a.sin(); }
            assert!((s.power[k][lane] as f64 - (r * r + i * i)).abs() < 1e-3, "{lane} {k}");
        } }
    }
    #[test]
    fn a_layer_is_the_plain_sum_with_and_without_avx2() {
        let (inputs, taps) = (5, 3);
        for (outputs, v) in [(24, 3), (16, 2), (32, 4), (128, 8), (8, 1)] {
            let w: Vec<f32> = (0..inputs * outputs * taps).map(|i| ((i * 37) % 19) as f32 - 9.0).collect();
            let b: Vec<f32> = (0..outputs).map(|i| i as f32).collect();
            let x: Vec<f32> = (0..200).map(|i| ((i * 13) % 7) as f32 - 3.0).collect();
            let d = Dense::new(inputs, outputs, taps, v, &w, b.clone());
            let at = [40, 0, 80];
            let mut out = vec![0f32; 7 * outputs];
            d.run(&x, &at, 5, 7, &mut out);
            for p in 0..7 { for o in 0..outputs {
                let want: f32 = b[o] + (0..taps).map(|t| (0..inputs).map(|i| w[(o * inputs + i) * taps + t] * x[at[t] + p * 5 + i]).sum::<f32>()).sum::<f32>();
                assert_eq!(out[p * outputs + o], want, "{outputs} {p} {o}");
            } }
        }
    }
}
