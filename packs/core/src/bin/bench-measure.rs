#![forbid(unsafe_code)]

use bench_core_instruments::{LineSeries, PALETTE, finite_json, solve_linear, write_line_plot};
use bench_protocol::{Request, done, fail, out};
use image::{Rgb, RgbImage};
use serde_json::{Map, Value, json};
use std::f64::consts::{PI, SQRT_2};
use std::fmt::Write as FmtWrite;

// ---------------------------------------------------------------------------------------------
// Complex arithmetic & FFT (radix-2 + Bluestein for arbitrary lengths)

#[derive(Clone, Copy, Debug, Default)]
struct C64 {
    re: f64,
    im: f64,
}

impl C64 {
    #[inline]
    fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }
    #[inline]
    fn from_polar(r: f64, th: f64) -> Self {
        Self { re: r * th.cos(), im: r * th.sin() }
    }
    #[inline]
    fn conj(self) -> Self {
        Self { re: self.re, im: -self.im }
    }
    #[inline]
    fn norm_sqr(self) -> f64 {
        self.re * self.re + self.im * self.im
    }
    #[inline]
    fn norm(self) -> f64 {
        self.re.hypot(self.im)
    }
    #[inline]
    fn arg(self) -> f64 {
        self.im.atan2(self.re)
    }
    #[inline]
    fn sqrt(self) -> Self {
        let r = self.norm();
        let th = self.arg();
        Self::from_polar(r.sqrt(), 0.5 * th)
    }
}

impl std::ops::Add for C64 {
    type Output = Self;
    #[inline]
    fn add(self, o: Self) -> Self {
        Self { re: self.re + o.re, im: self.im + o.im }
    }
}
impl std::ops::Sub for C64 {
    type Output = Self;
    #[inline]
    fn sub(self, o: Self) -> Self {
        Self { re: self.re - o.re, im: self.im - o.im }
    }
}
impl std::ops::Mul for C64 {
    type Output = Self;
    #[inline]
    fn mul(self, o: Self) -> Self {
        Self { re: self.re * o.re - self.im * o.im, im: self.re * o.im + self.im * o.re }
    }
}
impl std::ops::Div for C64 {
    type Output = Self;
    #[inline]
    fn div(self, o: Self) -> Self {
        let d = o.norm_sqr();
        Self { re: (self.re * o.re + self.im * o.im) / d, im: (self.im * o.re - self.re * o.im) / d }
    }
}

fn fft_pow2(a: &mut [C64], inverse: bool) {
    let n = a.len();
    if n <= 1 {
        return;
    }
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            a.swap(i, j);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2usize;
    while len <= n {
        let half = len >> 1;
        let ang = sign * 2.0 * PI / (len as f64);
        let wlen = C64::new(ang.cos(), ang.sin());
        let mut i = 0;
        while i < n {
            let mut w = C64::new(1.0, 0.0);
            for k in 0..half {
                let u = a[i + k];
                let v = a[i + k + half] * w;
                a[i + k] = u + v;
                a[i + k + half] = u - v;
                w = w * wlen;
            }
            i += len;
        }
        len <<= 1;
    }
    if inverse {
        let inv_n = 1.0 / (n as f64);
        for x in a.iter_mut() {
            x.re *= inv_n;
            x.im *= inv_n;
        }
    }
}

fn fft(input: &[C64], inverse: bool) -> Vec<C64> {
    let n = input.len();
    if n <= 1 {
        return input.to_vec();
    }
    if n.is_power_of_two() {
        let mut out = input.to_vec();
        fft_pow2(&mut out, inverse);
        return out;
    }
    // Bluestein's algorithm for arbitrary N
    let m = (2 * n - 1).next_power_of_two();
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut chirp = Vec::with_capacity(n);
    for k in 0..n {
        let k2 = ((k as u128 * k as u128) % (2 * n as u128)) as f64;
        let ang = sign * PI * k2 / (n as f64);
        chirp.push(C64::new(ang.cos(), ang.sin()));
    }
    let mut a = vec![C64::default(); m];
    let mut b = vec![C64::default(); m];
    for k in 0..n {
        a[k] = input[k] * chirp[k];
    }
    b[0] = chirp[0].conj();
    for k in 1..n {
        let c = chirp[k].conj();
        b[k] = c;
        b[m - k] = c;
    }
    fft_pow2(&mut a, false);
    fft_pow2(&mut b, false);
    for k in 0..m {
        a[k] = a[k] * b[k];
    }
    fft_pow2(&mut a, true);
    let scale = if inverse { 1.0 / (n as f64) } else { 1.0 };
    let mut out = Vec::with_capacity(n);
    for k in 0..n {
        let v = a[k] * chirp[k];
        out.push(C64::new(v.re * scale, v.im * scale));
    }
    out
}

fn rfft(x: &[f64]) -> Vec<C64> {
    let c: Vec<C64> = x.iter().map(|&v| C64::new(v, 0.0)).collect();
    let f = fft(&c, false);
    f[..=(x.len() / 2)].to_vec()
}

fn irfft(spec: &[C64], n: usize) -> Vec<f64> {
    let mut full = vec![C64::default(); n];
    let half = n / 2;
    for k in 0..=half.min(spec.len() - 1) {
        full[k] = spec[k];
    }
    for k in 1..half {
        full[n - k] = spec[k].conj();
    }
    if n % 2 == 1 && half < spec.len() {
        full[n - half] = spec[half].conj();
    }
    let out = fft(&full, true);
    out.into_iter().map(|v| v.re).collect()
}

fn hilbert(x: &[f64]) -> Vec<C64> {
    let n = x.len();
    let c: Vec<C64> = x.iter().map(|&v| C64::new(v, 0.0)).collect();
    let mut f = fft(&c, false);
    let mut h = vec![0.0; n];
    if n % 2 == 0 {
        h[0] = 1.0;
        h[n / 2] = 1.0;
        for v in &mut h[1..(n / 2)] {
            *v = 2.0;
        }
    } else {
        h[0] = 1.0;
        for v in &mut h[1..((n + 1) / 2)] {
            *v = 2.0;
        }
    }
    for (fk, &hk) in f.iter_mut().zip(h.iter()) {
        fk.re *= hk;
        fk.im *= hk;
    }
    fft(&f, true)
}

// ---------------------------------------------------------------------------------------------
// Deterministic PRNG (SplitMix64 + Box-Muller) for synthetic signals

struct Rng {
    state: u64,
    spare: Option<f64>,
}

impl Rng {
    fn new(seed: u64) -> Self {
        Self { state: seed.wrapping_add(0x9E37_79B9_7F4A_7C15), spare: None }
    }
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn next_f64(&mut self) -> f64 {
        ((self.next_u64() >> 11) as f64) * (1.0 / ((1u64 << 53) as f64))
    }
    fn standard_normal(&mut self) -> f64 {
        if let Some(s) = self.spare.take() {
            return s;
        }
        let u1 = self.next_f64().max(1e-300);
        let u2 = self.next_f64();
        let r = (-2.0 * u1.ln()).sqrt();
        let th = 2.0 * PI * u2;
        self.spare = Some(r * th.sin());
        r * th.cos()
    }
}

// ---------------------------------------------------------------------------------------------
// Butterworth bandpass filter (order 4 -> 4 SOS sections), sosfilt, sosfiltfilt

#[derive(Clone, Copy)]
struct Sos {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

fn butter4_bandpass_sos(lo: f64, hi: f64, fs: f64) -> Vec<Sos> {
    let w_lo = 2.0 * fs * (PI * lo / fs).tan();
    let w_hi = 2.0 * fs * (PI * hi / fs).tan();
    let bw = w_hi - w_lo;
    let w0 = (w_lo * w_hi).sqrt();

    // 4th-order analog Butterworth lowpass poles in upper half-plane (k=0,1 -> angles 5pi/8, 7pi/8)
    let mut s_poles_uhp = Vec::new();
    for k in 0..2 {
        let ang = PI * (2 * k + 5) as f64 / 8.0;
        let p = C64::new(ang.cos(), ang.sin());
        let half_p = C64::new(0.5 * bw * p.re, 0.5 * bw * p.im);
        let disc = (half_p * half_p - C64::new(w0 * w0, 0.0)).sqrt();
        s_poles_uhp.push(half_p + disc);
        s_poles_uhp.push(half_p - disc);
    }

    let two_fs = C64::new(2.0 * fs, 0.0);
    let mut sections = Vec::with_capacity(4);
    for sp in s_poles_uhp {
        let zp = (two_fs + sp) / (two_fs - sp);
        sections.push(Sos {
            b0: 1.0,
            b1: 0.0,
            b2: -1.0,
            a1: -2.0 * zp.re,
            a2: zp.norm_sqr(),
        });
    }

    // Normalize gain at center digital frequency w_c = 2 * atan(w0 / (2*fs))
    let wc = 2.0 * (w0 / (2.0 * fs)).atan();
    let z_inv = C64::from_polar(1.0, -wc);
    let z_inv2 = z_inv * z_inv;
    let mut h_tot = C64::new(1.0, 0.0);
    for s in &sections {
        let num = C64::new(s.b0, 0.0) + C64::new(s.b1, 0.0) * z_inv + C64::new(s.b2, 0.0) * z_inv2;
        let den = C64::new(1.0, 0.0) + C64::new(s.a1, 0.0) * z_inv + C64::new(s.a2, 0.0) * z_inv2;
        h_tot = h_tot * (num / den);
    }
    let g_sec = (1.0 / h_tot.norm()).powf(0.25);
    for s in &mut sections {
        s.b0 *= g_sec;
        s.b1 *= g_sec;
        s.b2 *= g_sec;
    }
    sections
}

fn sosfilt(sos: &[Sos], x: &[f64]) -> Vec<f64> {
    let mut y = x.to_vec();
    for s in sos {
        let (mut z1, mut z2) = (0.0, 0.0);
        for v in y.iter_mut() {
            let xn = *v;
            let yn = s.b0 * xn + z1;
            z1 = s.b1 * xn - s.a1 * yn + z2;
            z2 = s.b2 * xn - s.a2 * yn;
            *v = yn;
        }
    }
    y
}

fn sosfiltfilt(sos: &[Sos], x: &[f64]) -> Vec<f64> {
    let n = x.len();
    let padlen = (3 * (2 * sos.len() + 1)).min(n - 1);
    let mut ext = Vec::with_capacity(n + 2 * padlen);
    for i in (1..=padlen).rev() {
        ext.push(2.0 * x[0] - x[i]);
    }
    ext.extend_from_slice(x);
    for i in 1..=padlen {
        ext.push(2.0 * x[n - 1] - x[n - 1 - i]);
    }
    let mut y = sosfilt(sos, &ext);
    y.reverse();
    y = sosfilt(sos, &y);
    y.reverse();
    y[padlen..padlen + n].to_vec()
}

// ---------------------------------------------------------------------------------------------
// Exact FOH discrete oscillator via 4x4 matrix exponential (identical to scipy.signal.lsim)

fn mat4_mul(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut c = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            let mut s = 0.0;
            for k in 0..4 {
                s += a[i][k] * b[k][j];
            }
            c[i][j] = s;
        }
    }
    c
}

fn expm4(m: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut norm = 0.0f64;
    for row in &m {
        let rs: f64 = row.iter().map(|v| v.abs()).sum();
        norm = norm.max(rs);
    }
    let s = if norm > 0.25 { (norm / 0.25).log2().ceil() as u32 } else { 0 };
    let scale = 0.5f64.powi(s as i32);
    let mut a = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            a[i][j] = m[i][j] * scale;
        }
    }
    let mut res = [[0.0; 4]; 4];
    let mut term = [[0.0; 4]; 4];
    for i in 0..4 {
        res[i][i] = 1.0;
        term[i][i] = 1.0;
    }
    for k in 1..=16 {
        term = mat4_mul(&term, &a);
        let inv_k = 1.0 / (k as f64);
        for i in 0..4 {
            for j in 0..4 {
                term[i][j] *= inv_k;
                res[i][j] += term[i][j];
            }
        }
    }
    for _ in 0..s {
        res = mat4_mul(&res, &res);
    }
    res
}

fn oscillator(a: &[f64], fs: f64, fn_hz: f64, zeta: f64, gain: f64) -> Vec<f64> {
    let wn = 2.0 * PI * fn_hz;
    let dt = 1.0 / fs;
    let m = [
        [0.0, dt, 0.0, 0.0],
        [-wn * wn * dt, -2.0 * zeta * wn * dt, -dt, 0.0],
        [0.0, 0.0, 0.0, dt],
        [0.0, 0.0, 0.0, 0.0],
    ];
    let e = expm4(m);
    let n = a.len();
    let mut y = Vec::with_capacity(n);
    let (mut z, mut zd) = (0.0, 0.0);
    for k in 0..n {
        let ak = a[k];
        let zdd = -ak - 2.0 * zeta * wn * zd - wn * wn * z;
        y.push(ak + gain * zdd);
        if k + 1 < n {
            let sk = (a[k + 1] - ak) * fs;
            let nz = e[0][0] * z + e[0][1] * zd + e[0][2] * ak + e[0][3] * sk;
            let nzd = e[1][0] * z + e[1][1] * zd + e[1][2] * ak + e[1][3] * sk;
            z = nz;
            zd = nzd;
        }
    }
    y
}

fn rel_frf(f: f64, fn_hz: f64, zeta: f64, gain: f64) -> C64 {
    let wn = 2.0 * PI * fn_hz;
    let w = 2.0 * PI * f;
    C64::new(-gain, 0.0) / C64::new(wn * wn - w * w, 2.0 * zeta * wn * w)
}

// ---------------------------------------------------------------------------------------------
// Savitzky-Golay order 1 (deriv 0 and deriv 1), unwrap, median, std, lock_in

fn unwrap_phase(ang: &[f64]) -> Vec<f64> {
    let mut out = Vec::with_capacity(ang.len());
    if ang.is_empty() {
        return out;
    }
    out.push(ang[0]);
    let mut offset = 0.0;
    for i in 1..ang.len() {
        let mut d = ang[i] - ang[i - 1];
        if d > PI {
            offset -= 2.0 * PI;
        } else if d < -PI {
            offset += 2.0 * PI;
        }
        let _ = &mut d;
        out.push(ang[i] + offset);
    }
    out
}

fn linear_fit_line(ys: &[f64]) -> (f64, f64) {
    // Fit y = intercept + slope * idx for idx = 0..n
    let n = ys.len() as f64;
    let xm = 0.5 * (n - 1.0);
    let ym = ys.iter().sum::<f64>() / n;
    let mut num = 0.0;
    let mut den = 0.0;
    for (i, &y) in ys.iter().enumerate() {
        let dx = i as f64 - xm;
        num += dx * (y - ym);
        den += dx * dx;
    }
    let slope = if den > 0.0 { num / den } else { 0.0 };
    let intercept = ym - slope * xm;
    (intercept, slope)
}

fn savgol_order1_smooth(x: &[f64], win: usize) -> Vec<f64> {
    let n = x.len();
    let w = (win | 1).min(if n % 2 == 1 { n } else { n.saturating_sub(1) }).max(1);
    if w <= 1 || n < w {
        return x.to_vec();
    }
    let m = w / 2;
    let mut out = vec![0.0; n];
    // Interior via prefix sums
    let mut pref = Vec::with_capacity(n + 1);
    pref.push(0.0);
    let mut acc = 0.0;
    for &v in x {
        acc += v;
        pref.push(acc);
    }
    let inv_w = 1.0 / (w as f64);
    for i in m..(n - m) {
        out[i] = (pref[i + m + 1] - pref[i - m]) * inv_w;
    }
    // Left and right edges via order-1 polynomial fit (matches scipy mode='interp')
    let (ic_l, sl_l) = linear_fit_line(&x[..w]);
    for i in 0..m {
        out[i] = ic_l + sl_l * (i as f64);
    }
    let (ic_r, sl_r) = linear_fit_line(&x[n - w..]);
    for i in (n - m)..n {
        out[i] = ic_r + sl_r * ((i - (n - w)) as f64);
    }
    out
}

fn savgol_order1_deriv(x: &[f64], win: usize, delta: f64) -> Vec<f64> {
    let n = x.len();
    let w = (win | 1).min(if n % 2 == 1 { n } else { n.saturating_sub(1) }).max(3);
    let m = w / 2;
    let denom = ((m as f64) * ((m + 1) as f64) * ((2 * m + 1) as f64) / 3.0) * delta;
    let mut out = vec![0.0; n];

    let mut wsum = 0.0;
    let mut dsum = 0.0;
    for i in m..(n - m) {
        if (i - m) % 1024 == 0 {
            wsum = 0.0;
            dsum = 0.0;
            for k in -(m as isize)..=(m as isize) {
                let v = x[(i as isize + k) as usize];
                wsum += v;
                dsum += (k as f64) * v;
            }
        } else {
            let x_out = x[i - 1 - m];
            let x_in = x[i + m];
            dsum = dsum + ((m + 1) as f64) * x_out - wsum + (m as f64) * x_in;
            wsum = wsum - x_out + x_in;
        }
        out[i] = dsum / denom;
    }
    let (_, sl_l) = linear_fit_line(&x[..w]);
    for i in 0..m {
        out[i] = sl_l / delta;
    }
    let (_, sl_r) = linear_fit_line(&x[n - w..]);
    for i in (n - m)..n {
        out[i] = sl_r / delta;
    }
    out
}

fn mean(x: &[f64]) -> f64 {
    if x.is_empty() { 0.0 } else { x.iter().sum::<f64>() / (x.len() as f64) }
}

fn std_pop(x: &[f64]) -> f64 {
    if x.is_empty() {
        return 0.0;
    }
    let m = mean(x);
    let v = x.iter().map(|&v| (v - m) * (v - m)).sum::<f64>() / (x.len() as f64);
    v.sqrt()
}

fn median(vals: &[f64]) -> f64 {
    let mut s = vals.to_vec();
    s.sort_by(f64::total_cmp);
    let n = s.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 { s[n / 2] } else { 0.5 * (s[n / 2 - 1] + s[n / 2]) }
}

fn hanning_interior(len: usize) -> Vec<f64> {
    // np.hanning(len + 2)[1:-1]
    let m = (len + 1) as f64;
    (1..=len).map(|i| 0.5 * (1.0 - (2.0 * PI * (i as f64) / m).cos())).collect()
}

fn lock_in(x: &[f64], theta: &[f64], w: Option<&[f64]>) -> C64 {
    let owned;
    let wgt = match w {
        Some(slice) => slice,
        None => {
            owned = hanning_interior(x.len());
            &owned
        }
    };
    let mut sum_w = 0.0;
    let mut acc = C64::default();
    for ((&xi, &ti), &wi) in x.iter().zip(theta.iter()).zip(wgt.iter()) {
        sum_w += wi;
        let wx = wi * xi;
        acc.re += wx * ti.cos();
        acc.im -= wx * ti.sin();
    }
    C64::new(2.0 * acc.re / sum_w, 2.0 * acc.im / sum_w)
}

fn base_phase(sig: &[f64], fs: f64, lo: f64, hi: f64, win_s: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let sos = butter4_bandpass_sos(lo, hi, fs);
    let bf = sosfiltfilt(&sos, sig);
    let an = hilbert(&bf);
    let ang: Vec<f64> = an.iter().map(|c| c.arg()).collect();
    let th = unwrap_phase(&ang);
    let n = (((win_s * fs) as usize / 2) * 2 + 1).max(5);
    let mut finst = savgol_order1_deriv(&th, n, 1.0 / fs);
    let inv_2pi = 1.0 / (2.0 * PI);
    for f in &mut finst {
        *f *= inv_2pi;
    }
    (th, finst, bf)
}

// ---------------------------------------------------------------------------------------------
// Welch PSD & CSD

fn welch_csd(b: &[f64], y: &[f64], fs: f64, nperseg: usize, noverlap: usize) -> (Vec<f64>, Vec<f64>, Vec<C64>, Vec<f64>, usize) {
    let n = b.len();
    let step = nperseg - noverlap;
    // Periodic Hann window (scipy default for welch/csd)
    let win: Vec<f64> = (0..nperseg)
        .map(|k| 0.5 * (1.0 - (2.0 * PI * (k as f64) / (nperseg as f64)).cos()))
        .collect();
    let win_pow: f64 = win.iter().map(|&w| w * w).sum();
    let nfreq = nperseg / 2 + 1;
    let mut pbb = vec![0.0; nfreq];
    let mut pyy = vec![0.0; nfreq];
    let mut pby = vec![C64::default(); nfreq];
    let mut xb = vec![0.0; nperseg];
    let mut xy = vec![0.0; nperseg];
    let mut count = 0usize;
    let mut start = 0usize;
    while start + nperseg <= n {
        let mb = mean(&b[start..start + nperseg]);
        let my = mean(&y[start..start + nperseg]);
        for k in 0..nperseg {
            xb[k] = (b[start + k] - mb) * win[k];
            xy[k] = (y[start + k] - my) * win[k];
        }
        let fb = rfft(&xb);
        let fy = rfft(&xy);
        for k in 0..nfreq {
            pbb[k] += fb[k].norm_sqr();
            pyy[k] += fy[k].norm_sqr();
            pby[k] = pby[k] + fb[k].conj() * fy[k];
        }
        count += 1;
        start += step;
    }
    let scale = 1.0 / ((count as f64) * fs * win_pow);
    let last_double = if nperseg % 2 == 0 { nfreq - 1 } else { nfreq };
    for k in 0..nfreq {
        let fac = if k > 0 && k < last_double { 2.0 * scale } else { scale };
        pbb[k] *= fac;
        pyy[k] *= fac;
        pby[k].re *= fac;
        pby[k].im *= fac;
    }
    let freqs: Vec<f64> = (0..nfreq).map(|k| (k as f64) * fs / (nperseg as f64)).collect();
    (freqs, pbb, pby, pyy, count)
}

// ---------------------------------------------------------------------------------------------
// Bounded Levenberg-Marquardt for single-mode complex FRF fit

fn fit_single_mode(
    ob: &[f64],
    rb: &[C64],
    p0: [f64; 3],
    lb: [f64; 3],
    ub: [f64; 3],
    x_scale: [f64; 3],
) -> ([f64; 3], f64) {
    let m = ob.len();
    let scale = rb.iter().map(|c| c.norm()).fold(0.0f64, f64::max).max(1e-30);
    let inv_scale = 1.0 / scale;

    let eval_cost = |p: [f64; 3]| -> (f64, Vec<f64>) {
        let w0 = 2.0 * PI * p[0];
        let mut r = Vec::with_capacity(2 * m);
        let mut cost = 0.0;
        for (&w, &obs) in ob.iter().zip(rb.iter()) {
            let d = C64::new(w0 * w0 - w * w, 2.0 * p[1] * w0 * w);
            let diff = C64::new(-p[2], 0.0) / d - obs;
            let rr = diff.re * inv_scale;
            let ri = diff.im * inv_scale;
            cost += rr * rr + ri * ri;
            r.push(rr);
            r.push(ri);
        }
        (0.5 * cost, r)
    };

    let mut p = p0;
    for k in 0..3 {
        p[k] = p[k].clamp(lb[k], ub[k]);
    }
    let (mut cost, mut r) = eval_cost(p);
    let mut lam = 1e-3;

    for _ in 0..100 {
        let w0 = 2.0 * PI * p[0];
        let mut jtj = [[0.0; 3]; 3];
        let mut jtr = [0.0; 3];

        for (i, (&w, _)) in ob.iter().zip(rb.iter()).enumerate() {
            let d = C64::new(w0 * w0 - w * w, 2.0 * p[1] * w0 * w);
            let model = C64::new(-p[2], 0.0) / d;
            let dm_df = (C64::new(-model.re, -model.im) * C64::new(2.0 * PI * 2.0 * w0, 2.0 * PI * 2.0 * p[1] * w)) / d;
            let dm_dz = (C64::new(-model.re, -model.im) * C64::new(0.0, 2.0 * w0 * w)) / d;
            let dm_dg = C64::new(-1.0, 0.0) / d;
            let cols = [
                C64::new(dm_df.re * inv_scale * x_scale[0], dm_df.im * inv_scale * x_scale[0]),
                C64::new(dm_dz.re * inv_scale * x_scale[1], dm_dz.im * inv_scale * x_scale[1]),
                C64::new(dm_dg.re * inv_scale * x_scale[2], dm_dg.im * inv_scale * x_scale[2]),
            ];
            let rr = r[2 * i];
            let ri = r[2 * i + 1];
            for a in 0..3 {
                jtr[a] += cols[a].re * rr + cols[a].im * ri;
                for b in a..3 {
                    let v = cols[a].re * cols[b].re + cols[a].im * cols[b].im;
                    jtj[a][b] += v;
                    if a != b {
                        jtj[b][a] += v;
                    }
                }
            }
        }

        let mut accepted = false;
        for _ in 0..12 {
            let mut a = vec![vec![0.0; 3]; 3];
            let mut b = vec![0.0; 3];
            for i in 0..3 {
                for j in 0..3 {
                    a[i][j] = jtj[i][j];
                }
                a[i][i] += lam * jtj[i][i].max(1e-12);
                b[i] = -jtr[i];
            }
            if let Ok(ds) = solve_linear(a, b) {
                let mut pn = [0.0; 3];
                let mut step_norm = 0.0;
                for k in 0..3 {
                    pn[k] = (p[k] + ds[k] * x_scale[k]).clamp(lb[k], ub[k]);
                    let d = (pn[k] - p[k]) / x_scale[k];
                    step_norm += d * d;
                }
                let (cn, rn) = eval_cost(pn);
                if cn < cost {
                    let rel_imp = (cost - cn) / cost.max(1e-30);
                    p = pn;
                    cost = cn;
                    r = rn;
                    lam = (lam * 0.3).max(1e-12);
                    accepted = true;
                    if step_norm.sqrt() < 1e-12 && rel_imp < 1e-13 {
                        let rms = (2.0 * cost / (2 * m) as f64).sqrt();
                        return (p, rms);
                    }
                    break;
                }
            }
            lam *= 5.0;
        }
        if !accepted {
            break;
        }
    }
    let rms = (2.0 * cost / (2 * m) as f64).sqrt();
    (p, rms)
}

// ---------------------------------------------------------------------------------------------
// Synthetic signals & CSV loading

fn sweep_phase(fs: f64, n: usize, f0: f64, f1: f64, rate: f64, order: &str) -> (Vec<f64>, Vec<f64>, Vec<f64>, f64) {
    let half = (f1 - f0).abs() / rate;
    let mut t = Vec::with_capacity(n);
    let mut f = Vec::with_capacity(n);
    let mut th = Vec::with_capacity(n);
    for i in 0..n {
        let ti = (i as f64) / fs;
        t.push(ti);
        if order == "updown" {
            if ti < half {
                f.push(f0 + rate * ti);
                th.push(2.0 * PI * (f0 * ti + 0.5 * rate * ti * ti));
            } else {
                let tt = ti - half;
                f.push(f1 - rate * tt);
                th.push(2.0 * PI * (f0 * half + 0.5 * rate * half * half + f1 * tt - 0.5 * rate * tt * tt));
            }
        } else if ti < half {
            f.push(f1 - rate * ti);
            th.push(2.0 * PI * (f1 * ti - 0.5 * rate * ti * ti));
        } else {
            let tt = ti - half;
            f.push(f0 + rate * tt);
            th.push(2.0 * PI * (f1 * half - 0.5 * rate * half * half + f0 * tt + 0.5 * rate * tt * tt));
        }
    }
    (t, f, th, half)
}

struct Truth {
    signal: String,
    fn_hz: f64,
    zeta: f64,
    gain: f64,
}

fn generate_synthetic(s: &Map<String, Value>) -> (Vec<f64>, Vec<f64>, Vec<f64>, f64, Truth) {
    let fs = s.get("fs_Hz").and_then(Value::as_f64).unwrap_or(1024.0);
    let fn_hz = s.get("f_n_Hz").and_then(Value::as_f64).unwrap_or(13.3);
    let zeta = s.get("zeta").and_then(Value::as_f64).unwrap_or(0.014);
    let gain = s.get("gain").and_then(Value::as_f64).unwrap_or(1.0);
    let seed = s.get("seed").and_then(Value::as_u64).unwrap_or(1);
    let noise = s.get("noise_rms_mps2").and_then(Value::as_f64).unwrap_or(0.0);
    let sig = s.get("signal").and_then(Value::as_str).unwrap_or("");
    let mut rng = Rng::new(seed);

    let (a, mut y) = match sig {
        "random" => {
            let dur = s.get("duration_s").and_then(Value::as_f64).unwrap_or(100.0);
            let n = (dur * fs) as usize;
            let (lo, hi) = s
                .get("band_Hz")
                .and_then(Value::as_array)
                .filter(|v| v.len() == 2)
                .map(|v| (v[0].as_f64().unwrap_or(2.0), v[1].as_f64().unwrap_or(30.0)))
                .unwrap_or((2.0, 30.0));
            let sos = butter4_bandpass_sos(lo, hi, fs);
            let w: Vec<f64> = (0..(n + 8192)).map(|_| rng.standard_normal()).collect();
            let mut a = sosfilt(&sos, &w)[8192..].to_vec();
            let lvl = s.get("level_rms_mps2").and_then(Value::as_f64).unwrap_or(0.3);
            let sd = std_pop(&a);
            let fac = lvl / sd;
            for v in &mut a {
                *v *= fac;
            }
            let y = oscillator(&a, fs, fn_hz, zeta, gain);
            (a, y)
        }
        "chirp" => {
            let f0 = s.get("f0_Hz").and_then(Value::as_f64).unwrap_or(10.0);
            let f1 = s.get("f1_Hz").and_then(Value::as_f64).unwrap_or(16.0);
            let rate = s.get("rate_Hz_per_min").and_then(Value::as_f64).unwrap_or(1.17) / 60.0;
            let order = s.get("order").and_then(Value::as_str).unwrap_or("updown");
            let n = (2.0 * (f1 - f0).abs() / rate * fs) as usize;
            let (_, _, th, _) = sweep_phase(fs, n, f0, f1, rate, order);
            let amp = s.get("amp_mps2").and_then(Value::as_f64).unwrap_or(0.17);
            let a: Vec<f64> = th.iter().map(|&v| amp * v.sin()).collect();
            let y = oscillator(&a, fs, fn_hz, zeta, gain);
            (a, y)
        }
        "envelope" => {
            let f0 = s.get("f0_Hz").and_then(Value::as_f64).unwrap_or(12.0);
            let f1 = s.get("f1_Hz").and_then(Value::as_f64).unwrap_or(15.0);
            let rate = s.get("rate_Hz_per_min").and_then(Value::as_f64).unwrap_or(1.17) / 60.0;
            let n = (2.0 * (f1 - f0).abs() / rate * fs) as usize;
            let (t, f, th, half) = sweep_phase(fs, n, f0, f1, rate, "updown");
            let ju = s.get("jump_up_Hz").and_then(Value::as_f64).unwrap_or_else(|| fail("synthetic.jump_up_Hz missing", None));
            let jd = s.get("jump_down_Hz").and_then(Value::as_f64).unwrap_or_else(|| fail("synthetic.jump_down_Hz missing", None));
            let dhi = s.get("d_hi_mm").and_then(Value::as_f64).unwrap_or(1.0);
            let dlo = s.get("d_lo_mm").and_then(Value::as_f64).unwrap_or(0.3);
            let amp = s.get("amp_mps2").and_then(Value::as_f64).unwrap_or(0.12);
            let phase = s.get("phase_rad").and_then(Value::as_f64).unwrap_or(-1.0);
            let mut a = Vec::with_capacity(n);
            let mut y = Vec::with_capacity(n);
            for i in 0..n {
                let d = if t[i] < half {
                    if f[i] < ju { dhi } else { dlo }
                } else if f[i] > jd {
                    dlo
                } else {
                    dhi
                } / 1000.0;
                let ai = amp * th[i].sin();
                let w = 2.0 * PI * f[i];
                a.push(ai);
                y.push(ai - d * w * w * (th[i] + phase).sin());
            }
            (a, y)
        }
        "steps" => {
            let freq = s.get("freq_Hz").and_then(Value::as_f64).unwrap_or(13.0);
            let levels: Vec<f64> = s
                .get("levels_mps2")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_f64).collect())
                .unwrap_or_else(|| vec![0.05, 0.1, 0.2, 0.4]);
            let ls = s.get("level_s").and_then(Value::as_f64).unwrap_or(10.0);
            let ramp = s.get("ramp_s").and_then(Value::as_f64).unwrap_or(0.2);
            let n = ((levels.len() as f64) * ls * fs) as usize;
            let mut a = Vec::with_capacity(n);
            for i in 0..n {
                let ti = (i as f64) / fs;
                let k = ((ti / ls).floor() as usize).min(levels.len() - 1);
                let prev = if k > 0 { levels[k - 1] } else { 0.0 };
                let t0 = (k as f64) * ls;
                let frac = ((ti - t0) / ramp).clamp(0.0, 1.0);
                let env = prev + (levels[k] - prev) * frac;
                a.push(env * SQRT_2 * (2.0 * PI * freq * ti).sin());
            }
            let y = oscillator(&a, fs, fn_hz, zeta, gain);
            (a, y)
        }
        _ => fail("synthetic.signal must be random, chirp, envelope or steps", None),
    };
    if noise > 0.0 {
        for v in &mut y {
            *v += noise * rng.standard_normal();
        }
    }
    let t: Vec<f64> = (0..a.len()).map(|i| (i as f64) / fs).collect();
    (t, a, y, fs, Truth { signal: sig.to_string(), fn_hz, zeta, gain })
}

fn load_signals(req: &Map<String, Value>, warnings: &mut Vec<String>) -> (Vec<f64>, Vec<f64>, Vec<f64>, f64, Option<Truth>) {
    if let Some(s) = req.get("synthetic").and_then(Value::as_object) {
        let (t, b, y, fs, tr) = generate_synthetic(s);
        return (t, b, y, fs, Some(tr));
    }
    let path = req.get("data").and_then(Value::as_str).unwrap_or_else(|| {
        fail(
            "give data: a CSV of the time series (\"@rNNNN/01_random.csv\" from bench import), or synthetic",
            Some("columns time, base acceleration and response acceleration; name them with time_column, base_column, response_column"),
        )
    });
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| fail(&format!("cannot read data file: {e}"), None));
    let mut lines = text.lines();
    let header_line = lines.next().unwrap_or_else(|| fail("the file is empty", None));
    let head: Vec<&str> = header_line.split(',').map(str::trim).collect();
    let cols = [
        req.get("time_column").and_then(Value::as_str).unwrap_or("time_s"),
        req.get("base_column").and_then(Value::as_str).unwrap_or("acc_base_ms2"),
        req.get("response_column").and_then(Value::as_str).unwrap_or("acc_tip_ms2"),
    ];
    let mut idx = [0usize; 3];
    for (k, &c) in cols.iter().enumerate() {
        idx[k] = head.iter().position(|&h| h == c).unwrap_or_else(|| {
            fail(
                &format!("the file has no column {c:?}; it has: {}", head.join(", ")),
                Some("set time_column, base_column and response_column"),
            )
        });
    }
    let (mut t, mut b, mut y) = (Vec::new(), Vec::new(), Vec::new());
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parts: Vec<&str> = trimmed.split(',').collect();
        if parts.len() <= idx[0].max(idx[1]).max(idx[2]) {
            continue;
        }
        let tv: f64 = parts[idx[0]].trim().parse().unwrap_or(f64::NAN);
        let bv: f64 = parts[idx[1]].trim().parse().unwrap_or(f64::NAN);
        let yv: f64 = parts[idx[2]].trim().parse().unwrap_or(f64::NAN);
        if !tv.is_finite() || !bv.is_finite() || !yv.is_finite() {
            fail("the file holds values that are not numbers", None);
        }
        t.push(tv);
        b.push(bv);
        y.push(yv);
    }
    if t.len() < 1000 {
        fail("the file holds fewer than 1000 samples", None);
    }
    let dt: Vec<f64> = t.windows(2).map(|w| w[1] - w[0]).collect();
    let fs = 1.0 / median(&dt);
    let max_dev = dt.iter().map(|&d| (d * fs - 1.0).abs()).fold(0.0f64, f64::max);
    if max_dev > 1e-3 {
        warnings.push("the time step is not uniform to 0.1 %: the median step is used".into());
    }
    (t, b, y, fs, None)
}

fn num(req: &Map<String, Value>, key: &str, default: Option<f64>, positive: bool, min: Option<f64>, max: Option<f64>) -> Option<f64> {
    let v = match req.get(key) {
        Some(Value::Null) | None => default?,
        Some(val) => val.as_f64().unwrap_or_else(|| fail(&format!("{key} must be a number, got {val}"), None)),
    };
    if positive && !(v > 0.0) {
        fail(&format!("{key} must be above 0, got {v}"), None);
    }
    if let Some(mn) = min
        && v < mn
    {
        fail(&format!("{key} must be at least {mn}, got {v}"), None);
    }
    if let Some(mx) = max
        && v > mx
    {
        fail(&format!("{key} must be at most {mx}, got {v}"), None);
    }
    Some(v)
}

struct Panel {
    series: Vec<LineSeries>,
    logy: bool,
}

fn render_panels(panels: &[Panel]) {
    if panels.is_empty() {
        return;
    }
    let w = 800u32;
    let ph = 280u32;
    let mut full = RgbImage::from_pixel(w, ph * (panels.len() as u32), Rgb([255, 255, 255]));
    let tmp = out("_panel_tmp.png");
    for (idx, p) in panels.iter().enumerate() {
        write_line_plot(&tmp, w, ph, &p.series, p.logy);
        if let Ok(img) = image::open(&tmp) {
            let rgb = img.to_rgb8();
            let y0 = (idx as u32) * ph;
            for py in 0..ph.min(rgb.height()) {
                for px in 0..w.min(rgb.width()) {
                    full.put_pixel(px, y0 + py, *rgb.get_pixel(px, py));
                }
            }
        }
    }
    let _ = std::fs::remove_file(&tmp);
    let _ = full.save(out("plot.png"));
}

fn main() {
    let req = Request::read();
    let kind = req.str("kind").unwrap_or("");
    if kind != "random" && kind != "sweep" && kind != "stepped" {
        fail(
            "kind must be random, sweep or stepped",
            Some("random: a broadband test (H1 and coherence); sweep: a slow sine sweep up and down; stepped: a fixed sine at increasing levels"),
        );
    }
    let mut warnings: Vec<String> = Vec::new();
    let (t, b, y, fs, truth) = load_signals(&req.inputs, &mut warnings);
    let mut values = Map::new();
    values.insert("kind".into(), json!(kind));
    values.insert("samples".into(), json!(t.len()));
    values.insert("sample_rate_Hz".into(), finite_json(fs));
    values.insert("duration_s".into(), finite_json((t.len() as f64) / fs));
    values.insert("base_rms_mps2".into(), finite_json(std_pop(&b)));
    values.insert("response_rms_mps2".into(), finite_json(std_pop(&y)));
    if let Some(tr) = &truth {
        values.insert(
            "synthetic".into(),
            json!({"signal": tr.signal, "f_n_Hz": tr.fn_hz, "zeta": tr.zeta, "gain": tr.gain}),
        );
    }

    let mut panels: Vec<Panel> = Vec::new();

    match kind {
        "random" => {
            let mut nper = num(&req.inputs, "nperseg", Some(32768.0), true, None, None).unwrap() as usize;
            let ov = num(&req.inputs, "overlap", Some(0.75), false, Some(0.0), Some(0.95)).unwrap();
            if nper > t.len() {
                nper = 1usize << ((t.len() as f64).log2().floor() as u32);
                warnings.push(format!("the record is shorter than nperseg: {nper} samples used per segment"));
            }
            let nov = ((nper as f64) * ov) as usize;
            let (f, pbb, pby, pyy, avgs) = welch_csd(&b, &y, fs, nper, nov);
            let nfreq = f.len();
            let mut h_frf = vec![C64::default(); nfreq];
            let mut coh = vec![0.0; nfreq];
            let mut r_frf = vec![C64::default(); nfreq];
            let mut mag = vec![0.0; nfreq];
            let mut om = vec![0.0; nfreq];
            for k in 0..nfreq {
                om[k] = 2.0 * PI * f[k];
                if pbb[k] > 0.0 {
                    h_frf[k] = C64::new(pby[k].re / pbb[k], pby[k].im / pbb[k]);
                    let denom = pbb[k] * pyy[k];
                    coh[k] = if denom > 0.0 { pby[k].norm_sqr() / denom } else { f64::NAN };
                    if om[k] > 0.0 {
                        let d = -(om[k] * om[k]);
                        r_frf[k] = C64::new((h_frf[k].re - 1.0) / d, h_frf[k].im / d);
                        mag[k] = r_frf[k].norm();
                    }
                }
            }
            let lo = num(&req.inputs, "f_lo_Hz", Some(2.0), true, None, None).unwrap();
            let hi = num(&req.inputs, "f_hi_Hz", Some(40.0), true, None, None).unwrap();
            let (s_lo, s_hi) = req
                .inputs
                .get("peak_search_Hz")
                .and_then(Value::as_array)
                .filter(|a| a.len() == 2)
                .map(|a| (a[0].as_f64().unwrap_or(lo), a[1].as_f64().unwrap_or(hi)))
                .unwrap_or((lo, hi));
            let keep_idx: Vec<usize> = (0..nfreq).filter(|&k| f[k] >= lo && f[k] <= hi).collect();
            let srch_idx: Vec<usize> = keep_idx.iter().copied().filter(|&k| f[k] >= s_lo && f[k] <= s_hi).collect();
            if srch_idx.len() < 5 {
                fail(
                    "fewer than 5 frequency bins in the search band",
                    Some("widen peak_search_Hz or f_lo_Hz/f_hi_Hz, or use a shorter nperseg"),
                );
            }
            let i = *srch_idx.iter().max_by(|&&a, &&b| mag[a].total_cmp(&mag[b])).unwrap();
            let df = f[1] - f[0];
            let mut fp = f[i];
            let mut peak = mag[i];
            if i > 0 && i < nfreq - 1 {
                let (a_, b_, c_) = (mag[i - 1], mag[i], mag[i + 1]);
                let den = a_ - 2.0 * b_ + c_;
                if den < 0.0 {
                    let dx = 0.5 * (a_ - c_) / den;
                    fp = f[i] + dx * df;
                    peak = b_ - 0.25 * (a_ - c_) * dx;
                }
            }
            let hp = peak / SQRT_2;
            let mut j = i;
            while j > 0 && mag[j] > hp {
                j -= 1;
            }
            let mut k = i;
            while k < nfreq - 1 && mag[k] > hp {
                k += 1;
            }
            let f1 = if j < i { Some(f[j] + (hp - mag[j]) / (mag[j + 1] - mag[j]) * df) } else { None };
            let f2 = if k > i { Some(f[k - 1] + (mag[k - 1] - hp) / (mag[k - 1] - mag[k]) * df) } else { None };
            let zeta_hp = match (f1, f2) {
                (Some(a), Some(b)) => Some((b - a) / (2.0 * fp)),
                _ => None,
            };
            let halfw = num(&req.inputs, "fit_halfwidth_Hz", None, true, None, None).unwrap_or_else(|| {
                let bw = match (f1, f2) {
                    (Some(a), Some(b)) => 4.0 * (b - a),
                    _ => 1.5,
                };
                bw.max(8.0 * df)
            });
            let band_idx: Vec<usize> = keep_idx
                .iter()
                .copied()
                .filter(|&q| f[q] >= fp - halfw && f[q] <= fp + halfw)
                .collect();
            let ob: Vec<f64> = band_idx.iter().map(|&q| om[q]).collect();
            let rb: Vec<C64> = band_idx.iter().map(|&q| r_frf[q]).collect();
            let z_start = zeta_hp.filter(|&z| z > 0.0).unwrap_or(0.02);
            let g_start = peak * 2.0 * z_start * (2.0 * PI * fp).powi(2);
            let ([fn_fit, z_fit, g_fit], resid) = fit_single_mode(
                &ob,
                &rb,
                [fp, z_start, g_start],
                [fp - halfw, 1e-5, 0.0],
                [fp + halfw, 0.5, f64::INFINITY],
                [1.0, z_start, g_start],
            );
            let be = 1.5 * fs / (nper as f64);
            let br = 2.0 * z_fit * fn_fit;
            let coh_min = band_idx.iter().map(|&q| coh[q]).fold(f64::INFINITY, f64::min);

            values.insert("nperseg".into(), json!(nper));
            values.insert("overlap".into(), finite_json(ov));
            values.insert("averages".into(), json!(avgs));
            values.insert("resolution_Hz".into(), finite_json(df));
            values.insert("peak_frequency_Hz".into(), finite_json(fp));
            values.insert("peak_rel_mm_per_mps2".into(), finite_json(1000.0 * peak));
            values.insert("peak_transmissibility".into(), finite_json(h_frf[i].norm()));
            values.insert("coherence_at_peak".into(), finite_json(coh[i]));
            values.insert("coherence_min_in_fit_band".into(), finite_json(coh_min));
            values.insert("half_power_zeta".into(), zeta_hp.map(finite_json).unwrap_or(Value::Null));
            values.insert("half_power_Hz".into(), json!([f1, f2]));
            values.insert(
                "fit".into(),
                json!({
                    "f_n_Hz": fn_fit,
                    "zeta": z_fit,
                    "gain": g_fit,
                    "band_Hz": [fp - halfw, fp + halfw],
                    "bins": band_idx.len(),
                    "residual_rel": resid
                }),
            );
            values.insert("window_bandwidth_ratio".into(), finite_json(be / br));
            if be / br > 0.35 {
                warnings.push(format!(
                    "the spectral window's bandwidth ({be:.3} Hz) is {:.2} of the resonance's half-power bandwidth ({br:.3} Hz): the peak is smoothed and the damping read high; use a longer nperseg",
                    be / br
                ));
            }
            if coh[i] < 0.9 {
                warnings.push(format!(
                    "coherence at the peak is {:.2}: noise, leakage or a nonlinear response (contact): the H1 is the best linear fit, not the system",
                    coh[i]
                ));
            }

            // Relative displacement in time
            let hpf = num(&req.inputs, "highpass_Hz", Some(3.0), true, None, None).unwrap();
            let gap = num(&req.inputs, "gap_check_mm", Some(0.5), true, None, None).unwrap();
            let r_raw: Vec<f64> = y.iter().zip(b.iter()).map(|(&yi, &bi)| yi - bi).collect();
            let rm = mean(&r_raw);
            let r_zero: Vec<f64> = r_raw.iter().map(|&v| v - rm).collect();
            let mut spec = rfft(&r_zero);
            let n_r = r_zero.len();
            for (q, sq) in spec.iter_mut().enumerate() {
                let fq = (q as f64) * fs / (n_r as f64);
                if fq >= hpf {
                    let d = -(2.0 * PI * fq).powi(2);
                    sq.re /= d;
                    sq.im /= d;
                } else {
                    *sq = C64::default();
                }
            }
            let z_mm: Vec<f64> = irfft(&spec, n_r).into_iter().map(|v| v * 1000.0).collect();
            let z_rms = std_pop(&z_mm);
            let z_peak = z_mm.iter().map(|v| v.abs()).fold(0.0f64, f64::max);
            let beyond = (z_mm.iter().filter(|&&v| v.abs() > gap).count() as f64) / (z_mm.len() as f64);
            values.insert("rel_disp_rms_mm".into(), finite_json(z_rms));
            values.insert("rel_disp_peak_mm".into(), finite_json(z_peak));
            values.insert("gap_check_mm".into(), finite_json(gap));
            values.insert("time_beyond_gap_fraction".into(), finite_json(beyond));
            if let Some(tr) = &truth {
                values.insert("truth_peak_Hz".into(), finite_json(tr.fn_hz * (1.0 - 2.0 * tr.zeta * tr.zeta).sqrt()));
            }

            // Write out/frf.csv
            let mut csv_buf = String::from("frequency_Hz,transmissibility,phase_deg,coherence,rel_mm_per_mps2,rel_phase_deg\n");
            for &q in &keep_idx {
                let _ = writeln!(
                    csv_buf,
                    "{:.6e},{:.8e},{:.6e},{:.6e},{:.8e},{:.6e}",
                    f[q],
                    h_frf[q].norm(),
                    h_frf[q].arg().to_degrees(),
                    coh[q],
                    1000.0 * r_frf[q].norm(),
                    r_frf[q].arg().to_degrees()
                );
            }
            std::fs::write(out("frf.csv"), csv_buf).unwrap_or_else(|e| fail(&format!("cannot write frf.csv: {e}"), None));

            let fx: Vec<f64> = keep_idx.iter().map(|&q| f[q]).collect();
            let my: Vec<f64> = keep_idx.iter().map(|&q| 1000.0 * mag[q]).collect();
            let mody: Vec<f64> = keep_idx
                .iter()
                .map(|&q| 1000.0 * rel_frf(f[q], fn_fit, z_fit, g_fit).norm())
                .collect();
            let cy: Vec<f64> = keep_idx.iter().map(|&q| coh[q]).collect();
            panels.push(Panel {
                series: vec![
                    LineSeries { xs: fx.clone(), ys: my, color: PALETTE[0], dashed: false },
                    LineSeries { xs: fx.clone(), ys: mody, color: PALETTE[1], dashed: true },
                ],
                logy: true,
            });
            panels.push(Panel {
                series: vec![LineSeries { xs: fx, ys: cy, color: PALETTE[2], dashed: false }],
                logy: false,
            });
        }

        "sweep" => {
            let (lo, hi) = req
                .inputs
                .get("bandpass_Hz")
                .and_then(Value::as_array)
                .filter(|a| a.len() == 2)
                .map(|a| (a[0].as_f64().unwrap_or(3.0), a[1].as_f64().unwrap_or(40.0)))
                .unwrap_or((3.0, 40.0));
            let fwin = num(&req.inputs, "freq_window_s", Some(1.0), true, None, None).unwrap();
            let (th, finst, _) = base_phase(&b, fs, lo, hi, fwin);
            let edge = (num(&req.inputs, "edge_s", Some(2.0), false, Some(0.0), None).unwrap() * fs) as usize;
            let n = t.len();
            let sm = if (n as f64) > 40.0 * fs {
                let sw = (((20.0 * fs) as usize / 2) * 2 + 1).max(5);
                savgol_order1_smooth(&finst, sw)
            } else {
                finst.clone()
            };
            let first_up = sm[n / 4] > sm[edge + fs as usize];
            let mut turn = edge;
            for i in edge..(n - edge) {
                if (first_up && sm[i] > sm[turn]) || (!first_up && sm[i] < sm[turn]) {
                    turn = i;
                }
            }
            let order = if first_up { "up then down" } else { "down then up" };
            let up_range = if first_up { edge..turn } else { turn..(n - edge) };
            let dn_range = if first_up { turn..(n - edge) } else { edge..turn };
            let rate = if up_range.len() > 10 {
                let mut sx = 0.0;
                let mut sy = 0.0;
                let cnt = up_range.len() as f64;
                for i in up_range.clone() {
                    sx += t[i];
                    sy += finst[i];
                }
                let xm = sx / cnt;
                let ym = sy / cnt;
                let mut num_ = 0.0;
                let mut den_ = 0.0;
                for i in up_range.clone() {
                    let dx = t[i] - xm;
                    num_ += dx * (finst[i] - ym);
                    den_ += dx * dx;
                }
                Some((num_ / den_) * 60.0)
            } else {
                None
            };
            let bw = num(&req.inputs, "bin_Hz", Some(0.05), true, None, None).unwrap();
            let fmin = finst[edge..(n - edge)].iter().copied().fold(f64::INFINITY, f64::min);
            let fmax = finst[edge..(n - edge)].iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let jr = num(&req.inputs, "jump_ratio", Some(1.25), true, None, None).unwrap();

            struct SweepRow {
                direction: &'static str,
                n: usize,
                freq: f64,
                time_s: f64,
                cycles: f64,
                base_amp: f64,
                base_rms: f64,
                tip_amp: f64,
                rel_amp: f64,
                rel_disp_mm: f64,
                trans: Option<f64>,
                rel_phase_deg: Option<f64>,
            }

            let mut all_rows: Vec<SweepRow> = Vec::new();
            let mut summary = Map::new();
            let mut up_peak_hz = None;
            let mut dn_peak_hz = None;
            let mut jump_up_hz: Value = Value::Null;
            let mut jump_dn_hz: Value = Value::Null;

            let dec = (n / 4000).max(1);
            let tx_dec: Vec<f64> = (0..n).step_by(dec).map(|i| t[i]).collect();
            let fx_dec: Vec<f64> = (0..n).step_by(dec).map(|i| finst[i]).collect();
            panels.push(Panel {
                series: vec![LineSeries { xs: tx_dec, ys: fx_dec, color: PALETTE[0], dashed: false }],
                logy: false,
            });

            for (dir, rng_sl) in [("up", up_range), ("down", dn_range)] {
                if rng_sl.len() < fs as usize {
                    summary.insert(dir.into(), Value::Null);
                    continue;
                }
                let fi = &finst[rng_sl.clone()];
                let thi = &th[rng_sl.clone()];
                let bi = &b[rng_sl.clone()];
                let yi = &y[rng_sl.clone()];
                let ti = &t[rng_sl.clone()];
                let fi_min = fi.iter().copied().fold(f64::INFINITY, f64::min);
                let fi_max = fi.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let e_start = (fi_min / bw).floor() * bw;
                let nbins = (((fi_max + bw) - e_start) / bw).ceil().max(1.0) as usize;
                let mut drow: Vec<SweepRow> = Vec::new();

                for k in 0..nbins {
                    let e0 = e_start + (k as f64) * bw;
                    let e1 = e0 + bw;
                    let min_samples = 8.0 * fs / e0.max(1.0);
                    // Find longest contiguous run in [e0, e1)
                    let mut best_start = 0usize;
                    let mut best_len = 0usize;
                    let mut cur_start = 0usize;
                    let mut cur_len = 0usize;
                    for (idx, &fv) in fi.iter().enumerate() {
                        if fv >= e0 && fv < e1 {
                            if cur_len == 0 {
                                cur_start = idx;
                            }
                            cur_len += 1;
                            if cur_len > best_len {
                                best_len = cur_len;
                                best_start = cur_start;
                            }
                        } else {
                            cur_len = 0;
                        }
                    }
                    if (best_len as f64) < min_samples {
                        continue;
                    }
                    let sl = best_start..(best_start + best_len);
                    let wgt = hanning_interior(best_len);
                    let bb = lock_in(&bi[sl.clone()], &thi[sl.clone()], Some(&wgt));
                    let yy = lock_in(&yi[sl.clone()], &thi[sl.clone()], Some(&wgt));
                    let rr = yy - bb;
                    let wsum: f64 = wgt.iter().sum();
                    let fb: f64 = wgt.iter().zip(&fi[sl.clone()]).map(|(&w, &fv)| w * fv).sum::<f64>() / wsum;
                    let w = 2.0 * PI * fb;
                    let bnorm = bb.norm();
                    let ynorm = yy.norm();
                    let rnorm = rr.norm();
                    let neg_rr_over_b = if bnorm > 0.0 {
                        Some((C64::new(-rr.re, -rr.im) / bb).arg().to_degrees())
                    } else {
                        None
                    };
                    drow.push(SweepRow {
                        direction: dir,
                        n: 0,
                        freq: fb,
                        time_s: mean(&ti[sl]),
                        cycles: (best_len as f64) / fs * fb,
                        base_amp: bnorm,
                        base_rms: bnorm / SQRT_2,
                        tip_amp: ynorm,
                        rel_amp: rnorm,
                        rel_disp_mm: 1000.0 * rnorm / (w * w),
                        trans: if bnorm > 0.0 { Some(ynorm / bnorm) } else { None },
                        rel_phase_deg: neg_rr_over_b,
                    });
                }
                if dir == "down" {
                    drow.sort_by(|a, b| b.freq.total_cmp(&a.freq));
                } else {
                    drow.sort_by(|a, b| a.freq.total_cmp(&b.freq));
                }
                for (idx, r) in drow.iter_mut().enumerate() {
                    r.n = idx + 1;
                }
                if drow.is_empty() {
                    summary.insert(dir.into(), Value::Null);
                    continue;
                }
                let pk = drow.iter().max_by(|a, b| a.rel_disp_mm.total_cmp(&b.rel_disp_mm)).unwrap();
                if dir == "up" {
                    up_peak_hz = Some(pk.freq);
                } else {
                    dn_peak_hz = Some(pk.freq);
                }
                let mut best_jump: Option<(f64, f64, f64, f64)> = None; // (abs_log_ratio, at_Hz, before_mm, after_mm)
                let mut jump_count = 0usize;
                for w in drow.windows(2) {
                    let q = w[1].rel_disp_mm / w[0].rel_disp_mm.max(1e-30);
                    if q > jr || q < 1.0 / jr {
                        jump_count += 1;
                        let score = q.ln().abs();
                        if best_jump.is_none_or(|bj| score > bj.0) {
                            best_jump = Some((score, 0.5 * (w[0].freq + w[1].freq), w[0].rel_disp_mm, w[1].rel_disp_mm));
                        }
                    }
                }
                let med_b = median(&drow.iter().map(|r| r.base_rms).collect::<Vec<_>>());
                let (j_hz, j_from, j_to) = match best_jump {
                    Some((_, at, bef, aft)) => (finite_json(at), finite_json(bef), finite_json(aft)),
                    None => (Value::Null, Value::Null, Value::Null),
                };
                if dir == "up" {
                    jump_up_hz = j_hz.clone();
                } else {
                    jump_dn_hz = j_hz.clone();
                }
                summary.insert(
                    dir.into(),
                    json!({
                        "peak_mm": pk.rel_disp_mm,
                        "peak_Hz": pk.freq,
                        "bins": drow.len(),
                        "from_Hz": drow.first().unwrap().freq,
                        "to_Hz": drow.last().unwrap().freq,
                        "jump_Hz": j_hz,
                        "jump_from_mm": j_from,
                        "jump_to_mm": j_to,
                        "jumps": jump_count,
                        "base_rms_mps2": med_b
                    }),
                );
                panels.push(Panel {
                    series: vec![LineSeries {
                        xs: drow.iter().map(|r| r.freq).collect(),
                        ys: drow.iter().map(|r| r.rel_disp_mm).collect(),
                        color: PALETTE[if dir == "up" { 1 } else { 2 }],
                        dashed: false,
                    }],
                    logy: false,
                });
                all_rows.extend(drow);
            }

            values.insert("order".into(), json!(order));
            values.insert("turnaround_s".into(), finite_json(t[turn]));
            values.insert("f_min_Hz".into(), finite_json(fmin));
            values.insert("f_max_Hz".into(), finite_json(fmax));
            values.insert("sweep_rate_Hz_per_min".into(), rate.map(finite_json).unwrap_or(Value::Null));
            values.insert("up".into(), summary.remove("up").unwrap_or(Value::Null));
            values.insert("down".into(), summary.remove("down").unwrap_or(Value::Null));
            values.insert("bins".into(), json!(all_rows.len()));
            values.insert("bin_Hz".into(), finite_json(bw));
            values.insert("jump_up_Hz".into(), jump_up_hz);
            values.insert("jump_down_Hz".into(), jump_dn_hz);
            let med_all = if all_rows.is_empty() {
                Value::Null
            } else {
                finite_json(median(&all_rows.iter().map(|r| r.base_rms).collect::<Vec<_>>()))
            };
            values.insert("base_rms_mps2".into(), med_all);
            if let (Some(u), Some(d)) = (up_peak_hz, dn_peak_hz) {
                values.insert("peak_mean_Hz".into(), finite_json(0.5 * (u + d)));
            }
            if let Some(lab) = req.inputs.get("label_range_Hz").and_then(Value::as_array)
                && lab.len() == 2
            {
                let l0 = lab[0].as_f64().unwrap_or(fmin);
                let l1 = lab[1].as_f64().unwrap_or(fmax);
                if (fmin - l0).abs() > 0.5 || (fmax - l1).abs() > 0.5 {
                    warnings.push(format!(
                        "the frequency measured from the base runs {fmin:.2} to {fmax:.2} Hz, not the {l0}-{l1} Hz the label gives: the measured one is used"
                    ));
                }
            }
            if !all_rows.is_empty() {
                let bl: Vec<f64> = all_rows.iter().map(|r| r.base_rms).collect();
                let bmin = bl.iter().copied().fold(f64::INFINITY, f64::min);
                let bmax = bl.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let bmed = median(&bl);
                if (bmax - bmin) / bmed > 0.2 {
                    warnings.push(format!(
                        "the base level is not steady across the sweep ({bmin:.3} to {bmax:.3} m/s² RMS): compare per bin, not at one level"
                    ));
                }
            }
            if let Some(pfs) = req.inputs.get("probe_Hz").and_then(Value::as_array) {
                let mut probes = Map::new();
                for pf_val in pfs {
                    let Some(pf) = pf_val.as_f64() else { continue };
                    let pf_str = if pf_val.is_i64() {
                        pf_val.as_i64().unwrap().to_string()
                    } else {
                        format!("{pf}")
                    }
                    .replace('.', "p");
                    for dir in ["up", "down"] {
                        if let Some(r) = all_rows
                            .iter()
                            .filter(|r| r.direction == dir)
                            .min_by(|a, b| (a.freq - pf).abs().total_cmp(&(b.freq - pf).abs()))
                            && (r.freq - pf).abs() <= bw
                        {
                            let mut pm = Map::new();
                            pm.insert("frequency_Hz".into(), finite_json(r.freq));
                            pm.insert("rel_disp_amp_mm".into(), finite_json(r.rel_disp_mm));
                            pm.insert("transmissibility".into(), r.trans.map(finite_json).unwrap_or(Value::Null));
                            pm.insert("base_accel_amp_mps2".into(), finite_json(r.base_amp));
                            if let Some(tr) = &truth
                                && tr.signal == "chirp"
                            {
                                pm.insert(
                                    "truth_rel_disp_amp_mm".into(),
                                    finite_json(1000.0 * rel_frf(r.freq, tr.fn_hz, tr.zeta, tr.gain).norm() * r.base_amp),
                                );
                            }
                            probes.insert(format!("{dir}_{pf_str}"), Value::Object(pm));
                        }
                    }
                }
                if !probes.is_empty() {
                    values.insert("probe".into(), Value::Object(probes));
                }
            }

            let mut csv_buf = String::from("direction,n,frequency_Hz,time_s,cycles,base_accel_amp_mps2,base_accel_rms_mps2,tip_accel_amp_mps2,rel_accel_amp_mps2,rel_disp_amp_mm,transmissibility,rel_phase_deg\n");
            for r in &all_rows {
                let ts = r.trans.map(|v| format!("{v:.8e}")).unwrap_or_default();
                let ps = r.rel_phase_deg.map(|v| format!("{v:.8e}")).unwrap_or_default();
                let _ = writeln!(
                    csv_buf,
                    "{},{},{:.8e},{:.8e},{:.8e},{:.8e},{:.8e},{:.8e},{:.8e},{:.8e},{},{}",
                    r.direction, r.n, r.freq, r.time_s, r.cycles, r.base_amp, r.base_rms, r.tip_amp, r.rel_amp, r.rel_disp_mm, ts, ps
                );
            }
            std::fs::write(out("sweep.csv"), csv_buf).unwrap_or_else(|e| fail(&format!("cannot write sweep.csv: {e}"), None));
        }

        "stepped" => {
            let win = num(&req.inputs, "window_s", Some(0.5), true, None, None).unwrap();
            let chg = num(&req.inputs, "level_change", Some(0.1), true, None, None).unwrap();
            let minlev = num(&req.inputs, "min_level_s", Some(3.0), true, None, None).unwrap();
            let settle = num(&req.inputs, "settle_fraction", Some(0.4), false, Some(0.0), Some(0.9)).unwrap();
            let (lo, hi) = req
                .inputs
                .get("bandpass_Hz")
                .and_then(Value::as_array)
                .filter(|a| a.len() == 2)
                .map(|a| (a[0].as_f64().unwrap_or(3.0), a[1].as_f64().unwrap_or(40.0)))
                .unwrap_or((3.0, 40.0));
            let fwin = num(&req.inputs, "freq_window_s", Some(1.0), true, None, None).unwrap();
            let (th, finst, bf) = base_phase(&b, fs, lo, hi, fwin);
            let nw = (win * fs) as usize;
            let nwin = t.len() / nw;
            let rms: Vec<f64> = (0..nwin).map(|k| std_pop(&bf[k * nw..(k + 1) * nw])).collect();
            let mut segs: Vec<Vec<usize>> = Vec::new();
            let mut cur = vec![0usize];
            for k in 1..nwin {
                let ref_vals: Vec<f64> = cur.iter().map(|&idx| rms[idx]).collect();
                let r_ref = median(&ref_vals);
                if r_ref > 0.0 && (rms[k].max(1e-30) / r_ref).ln().abs() > chg {
                    let nxt = if k + 1 < nwin { rms[k + 1] } else { rms[k] };
                    if (nxt.max(1e-30) / r_ref).ln().abs() > chg {
                        segs.push(cur);
                        cur = vec![k];
                        continue;
                    }
                }
                cur.push(k);
            }
            segs.push(cur);

            let mut steps = Map::new();
            let mut rows = Vec::new();
            let rel_acc: Vec<f64> = y.iter().zip(b.iter()).map(|(&yi, &bi)| yi - bi).collect();

            for sg in segs {
                if (sg.len() as f64) * win < minlev {
                    continue;
                }
                let mut i0 = sg[0] * nw;
                let i1 = ((*sg.last().unwrap() + 1) * nw).min(t.len().saturating_sub((0.5 * fs) as usize));
                i0 += (((i1 - i0) as f64) * settle) as usize;
                if i1 <= i0 || (i1 - i0) < (2.0 * fs) as usize {
                    continue;
                }
                let half = (i1 - i0) / 2;
                let bb = lock_in(&b[i0..i1], &th[i0..i1], None);
                let yy = lock_in(&y[i0..i1], &th[i0..i1], None);
                let rr = yy - bb;
                let fb = mean(&finst[i0..i1]);
                let w = 2.0 * PI * fb;
                let a1 = lock_in(&rel_acc[i0..i0 + half], &th[i0..i0 + half], None).norm();
                let a2 = lock_in(&rel_acc[i0 + half..i1], &th[i0 + half..i1], None).norm();
                let n_ = rows.len() + 1;
                let bnorm = bb.norm();
                let ynorm = yy.norm();
                let rnorm = rr.norm();
                let rel_disp_mm = 1000.0 * rnorm / (w * w);
                let drift_pct = 100.0 * (a2 - a1) / a1.max(1e-30);
                let mut row = Map::new();
                row.insert("level".into(), json!(n_));
                row.insert("start_s".into(), finite_json(t[sg[0] * nw]));
                row.insert("end_s".into(), finite_json(t[i1.min(t.len() - 1)]));
                row.insert("used_from_s".into(), finite_json(t[i0]));
                row.insert("frequency_Hz".into(), finite_json(fb));
                row.insert("base_accel_amp_mps2".into(), finite_json(bnorm));
                row.insert("base_accel_rms_mps2".into(), finite_json(bnorm / SQRT_2));
                row.insert("tip_accel_amp_mps2".into(), finite_json(ynorm));
                row.insert("rel_disp_amp_mm".into(), finite_json(rel_disp_mm));
                row.insert("transmissibility".into(), if bnorm > 0.0 { finite_json(ynorm / bnorm) } else { Value::Null });
                row.insert(
                    "rel_phase_deg".into(),
                    if bnorm > 0.0 {
                        finite_json((C64::new(-rr.re, -rr.im) / bb).arg().to_degrees())
                    } else {
                        Value::Null
                    },
                );
                row.insert("drift_pct".into(), finite_json(drift_pct));
                if let Some(tr) = &truth {
                    row.insert(
                        "truth_rel_disp_amp_mm".into(),
                        finite_json(1000.0 * rel_frf(fb, tr.fn_hz, tr.zeta, tr.gain).norm() * bnorm),
                    );
                }
                if drift_pct.abs() > 2.0 {
                    warnings.push(format!(
                        "level {n_}: the response drifts {drift_pct:.1} % between the halves of the part used: not steady"
                    ));
                }
                steps.insert(format!("l{n_:02}"), Value::Object(row.clone()));
                rows.push(row);
            }
            if rows.is_empty() {
                fail("no steady level found", Some("lower min_level_s or level_change, or check that the file holds a stepped sine"));
            }
            let freqs: Vec<f64> = rows.iter().map(|r| r["frequency_Hz"].as_f64().unwrap()).collect();
            let max_d = rows.iter().map(|r| r["rel_disp_amp_mm"].as_f64().unwrap()).fold(0.0f64, f64::max);
            values.insert("frequency_Hz".into(), finite_json(median(&freqs)));
            values.insert("levels".into(), json!(rows.len()));
            values.insert("steps".into(), Value::Object(steps));
            values.insert("max_rel_disp_mm".into(), finite_json(max_d));

            let cols = [
                "level",
                "start_s",
                "end_s",
                "used_from_s",
                "frequency_Hz",
                "base_accel_amp_mps2",
                "base_accel_rms_mps2",
                "tip_accel_amp_mps2",
                "rel_disp_amp_mm",
                "transmissibility",
                "rel_phase_deg",
                "drift_pct",
            ];
            let mut csv_buf = format!("{}\n", cols.join(","));
            for r in &rows {
                let vals: Vec<String> = cols
                    .iter()
                    .map(|&c| match &r[c] {
                        Value::Number(n) if c == "level" => n.to_string(),
                        Value::Number(n) => format!("{:.8e}", n.as_f64().unwrap()),
                        _ => String::new(),
                    })
                    .collect();
                let _ = writeln!(csv_buf, "{}", vals.join(","));
            }
            std::fs::write(out("steps.csv"), csv_buf).unwrap_or_else(|e| fail(&format!("cannot write steps.csv: {e}"), None));

            let tw: Vec<f64> = (0..nwin).map(|k| (k as f64) * win).collect();
            panels.push(Panel {
                series: vec![LineSeries { xs: tw, ys: rms, color: PALETTE[0], dashed: false }],
                logy: false,
            });
            panels.push(Panel {
                series: vec![LineSeries {
                    xs: rows.iter().map(|r| r["base_accel_rms_mps2"].as_f64().unwrap()).collect(),
                    ys: rows.iter().map(|r| r["rel_disp_amp_mm"].as_f64().unwrap()).collect(),
                    color: PALETTE[1],
                    dashed: false,
                }],
                logy: false,
            });
        }
        _ => unreachable!(),
    }

    render_panels(&panels);
    values.insert("ok".into(), json!(warnings.is_empty()));
    values.insert("warnings".into(), json!(warnings));
    done(Value::Object(values));
}
