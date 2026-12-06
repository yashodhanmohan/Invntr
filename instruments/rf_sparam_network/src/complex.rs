use serde_json::{json, Value};
use std::f64::consts::PI;
use std::ops::{Add, Div, Mul, Neg, Sub};

/// Double-precision complex number.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct C64 {
    pub re: f64,
    pub im: f64,
}

impl C64 {
    pub const ZERO: C64 = C64 { re: 0.0, im: 0.0 };
    pub const ONE: C64 = C64 { re: 1.0, im: 0.0 };
    pub const I: C64 = C64 { re: 0.0, im: 1.0 };

    #[inline]
    pub const fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }

    #[inline]
    pub const fn from_re(re: f64) -> Self {
        Self { re, im: 0.0 }
    }

    #[inline]
    pub fn from_polar_rad(mag: f64, rad: f64) -> Self {
        Self {
            re: mag * libm::cos(rad),
            im: mag * libm::sin(rad),
        }
    }

    #[inline]
    pub fn from_polar_deg(mag: f64, deg: f64) -> Self {
        Self::from_polar_rad(mag, deg * PI / 180.0)
    }

    #[inline]
    pub fn conj(self) -> Self {
        Self {
            re: self.re,
            im: -self.im,
        }
    }

    #[inline]
    pub fn norm_sq(self) -> f64 {
        self.re * self.re + self.im * self.im
    }

    #[inline]
    pub fn abs(self) -> f64 {
        libm::hypot(self.re, self.im)
    }

    #[inline]
    pub fn arg_rad(self) -> f64 {
        libm::atan2(self.im, self.re)
    }

    #[inline]
    pub fn arg_deg(self) -> f64 {
        let d = self.arg_rad() * 180.0 / PI;
        if d.abs() < 1e-12 { 0.0 } else { d }
    }

    #[inline]
    pub fn is_finite(self) -> bool {
        self.re.is_finite() && self.im.is_finite()
    }

    #[inline]
    pub fn scale(self, s: f64) -> Self {
        Self {
            re: self.re * s,
            im: self.im * s,
        }
    }

    pub fn cosh(self) -> Self {
        Self {
            re: libm::cosh(self.re) * libm::cos(self.im),
            im: libm::sinh(self.re) * libm::sin(self.im),
        }
    }

    pub fn sinh(self) -> Self {
        Self {
            re: libm::sinh(self.re) * libm::cos(self.im),
            im: libm::cosh(self.re) * libm::sin(self.im),
        }
    }

    pub fn inv(self) -> Result<Self, String> {
        let n2 = self.norm_sq();
        if !n2.is_finite() || n2 < 1e-30 {
            return Err("division by zero in complex inversion".into());
        }
        Ok(Self {
            re: self.re / n2,
            im: -self.im / n2,
        })
    }

    pub fn checked_div(self, rhs: Self) -> Result<Self, String> {
        // Smith's algorithm avoids overflow/underflow for large/small magnitudes.
        let r_abs = rhs.re.abs();
        let i_abs = rhs.im.abs();
        if r_abs == 0.0 && i_abs == 0.0 {
            return Err("division by zero in complex division".into());
        }
        let out = if r_abs >= i_abs {
            let t = rhs.im / rhs.re;
            let denom = rhs.re + rhs.im * t;
            Self {
                re: (self.re + self.im * t) / denom,
                im: (self.im - self.re * t) / denom,
            }
        } else {
            let t = rhs.re / rhs.im;
            let denom = rhs.im + rhs.re * t;
            Self {
                re: (self.re * t + self.im) / denom,
                im: (self.im * t - self.re) / denom,
            }
        };
        if !out.is_finite() {
            return Err("non-finite result in complex division".into());
        }
        Ok(out)
    }

    /// Snap real/imaginary parts whose magnitude is `< 1e-12 * max(scale, |self|)` to `0.0`.
    #[inline]
    pub fn snap(self, scale: f64) -> Self {
        let s = scale.abs().max(self.abs());
        Self {
            re: snap_zero(self.re, s),
            im: snap_zero(self.im, s),
        }
    }

    pub fn to_json_scaled(self, scale: f64) -> Value {
        let c = self.snap(scale);
        let mag = snap_zero(c.abs(), scale.abs().max(c.abs()));
        let deg = if mag == 0.0 {
            0.0
        } else {
            snap_zero(c.arg_deg(), 1.0)
        };
        json!({
            "re": c.re,
            "im": c.im,
            "mag": mag,
            "deg": deg,
        })
    }

    pub fn to_json(self) -> Value {
        self.to_json_scaled(self.abs())
    }
}

#[inline]
pub fn clean_zero(x: f64) -> f64 {
    if x == 0.0 { 0.0 } else { x }
}

/// Snap values with `|x| < 1e-12 * |scale|` to `0.0`, and normalize `-0.0` to `0.0`.
#[inline]
pub fn snap_zero(x: f64, scale: f64) -> f64 {
    let thresh = 1e-12 * scale.abs();
    if x == 0.0 || (thresh > 0.0 && x.abs() < thresh) {
        0.0
    } else {
        x
    }
}

impl Add for C64 {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self {
            re: self.re + rhs.re,
            im: self.im + rhs.im,
        }
    }
}

impl Sub for C64 {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self {
            re: self.re - rhs.re,
            im: self.im - rhs.im,
        }
    }
}

impl Mul for C64 {
    type Output = Self;
    #[inline]
    fn mul(self, rhs: Self) -> Self {
        Self {
            re: self.re * rhs.re - self.im * rhs.im,
            im: self.re * rhs.im + self.im * rhs.re,
        }
    }
}

impl Div for C64 {
    type Output = Self;
    #[inline]
    fn div(self, rhs: Self) -> Self {
        self.checked_div(rhs).unwrap_or(C64::new(f64::NAN, f64::NAN))
    }
}

impl Neg for C64 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self {
            re: -self.re,
            im: -self.im,
        }
    }
}

/// 2x2 complex matrix [[m11, m12], [m21, m22]].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat2 {
    pub m11: C64,
    pub m12: C64,
    pub m21: C64,
    pub m22: C64,
}

impl Mat2 {
    pub const IDENTITY: Mat2 = Mat2 {
        m11: C64::ONE,
        m12: C64::ZERO,
        m21: C64::ZERO,
        m22: C64::ONE,
    };

    #[inline]
    pub const fn new(m11: C64, m12: C64, m21: C64, m22: C64) -> Self {
        Self { m11, m12, m21, m22 }
    }

    #[inline]
    pub const fn diag(d1: C64, d2: C64) -> Self {
        Self {
            m11: d1,
            m12: C64::ZERO,
            m21: C64::ZERO,
            m22: d2,
        }
    }

    #[inline]
    pub fn det(self) -> C64 {
        self.m11 * self.m22 - self.m12 * self.m21
    }

    #[inline]
    pub fn add(self, rhs: Self) -> Self {
        Self {
            m11: self.m11 + rhs.m11,
            m12: self.m12 + rhs.m12,
            m21: self.m21 + rhs.m21,
            m22: self.m22 + rhs.m22,
        }
    }

    #[inline]
    pub fn sub(self, rhs: Self) -> Self {
        Self {
            m11: self.m11 - rhs.m11,
            m12: self.m12 - rhs.m12,
            m21: self.m21 - rhs.m21,
            m22: self.m22 - rhs.m22,
        }
    }

    #[inline]
    pub fn mul(self, rhs: Self) -> Self {
        Self {
            m11: self.m11 * rhs.m11 + self.m12 * rhs.m21,
            m12: self.m11 * rhs.m12 + self.m12 * rhs.m22,
            m21: self.m21 * rhs.m11 + self.m22 * rhs.m21,
            m22: self.m21 * rhs.m12 + self.m22 * rhs.m22,
        }
    }

    #[inline]
    pub fn conj_transpose(self) -> Self {
        Self {
            m11: self.m11.conj(),
            m12: self.m21.conj(),
            m21: self.m12.conj(),
            m22: self.m22.conj(),
        }
    }

    pub fn inv(self, context: &str) -> Result<Self, String> {
        let d = self.det();
        if !d.is_finite() || d.abs() < 1e-14 {
            return Err(format!("singular 2x2 matrix during {context} (|det| < 1e-14)"));
        }
        Ok(Self {
            m11: self.m22.checked_div(d)?,
            m12: (-self.m12).checked_div(d)?,
            m21: (-self.m21).checked_div(d)?,
            m22: self.m11.checked_div(d)?,
        })
    }

    pub fn frobenius_norm(self) -> f64 {
        (self.m11.norm_sq() + self.m12.norm_sq() + self.m21.norm_sq() + self.m22.norm_sq()).sqrt()
    }

    /// Passivity matrix E = I - S^dagger S (Hermitian): returns (lambda_min, lambda_max, unitarity_err).
    pub fn passivity_metrics(self) -> (f64, f64, f64) {
        let s_dag_s = self.conj_transpose().mul(self);
        let e = Self::IDENTITY.sub(s_dag_s);
        let a = e.m11.re;
        let d = e.m22.re;
        let c_sq = e.m12.norm_sq();
        let tr = a + d;
        let disc = ((a - d) * (a - d) + 4.0 * c_sq).sqrt();
        let lam_min = 0.5 * (tr - disc);
        let lam_max = 0.5 * (tr + disc);
        let unitarity_err = e.frobenius_norm();
        (lam_min, lam_max, unitarity_err)
    }

    /// Snap matrix entries relative to `max(self.frobenius_norm(), floor_scale)`.
    pub fn snap(self, floor_scale: f64) -> Self {
        let scale = self.frobenius_norm().max(floor_scale.abs());
        Self {
            m11: self.m11.snap(scale),
            m12: self.m12.snap(scale),
            m21: self.m21.snap(scale),
            m22: self.m22.snap(scale),
        }
    }

    pub fn to_json_prefixed_scaled(
        self,
        k11: &str,
        k12: &str,
        k21: &str,
        k22: &str,
        floor_scale: f64,
    ) -> Value {
        let scale = self.frobenius_norm().max(floor_scale.abs());
        json!({
            k11: self.m11.to_json_scaled(scale),
            k12: self.m12.to_json_scaled(scale),
            k21: self.m21.to_json_scaled(scale),
            k22: self.m22.to_json_scaled(scale),
        })
    }
}

/// Parse a complex number from JSON:
/// - number `x` -> `x + 0j`
/// - object `{"re": r, "im": i}` (`im` optional, defaults to 0)
/// - object `{"mag": m, "deg": d}` (`deg` optional, defaults to 0)
pub fn parse_complex(v: &Value, name: &str) -> Result<C64, String> {
    if let Some(x) = v.as_f64() {
        if !x.is_finite() {
            return Err(format!("{name}: value must be finite"));
        }
        return Ok(C64::from_re(x));
    }
    let Some(obj) = v.as_object() else {
        return Err(format!(
            "{name}: expected number or object with {{re, im}} or {{mag, deg}}"
        ));
    };
    let has_cart = obj.contains_key("re") || obj.contains_key("im");
    let has_polar = obj.contains_key("mag") || obj.contains_key("deg");
    if has_cart && has_polar {
        return Err(format!(
            "{name}: provide either Cartesian {{re, im}} or polar {{mag, deg}}, not both"
        ));
    }
    if has_polar {
        let mag = obj
            .get("mag")
            .and_then(Value::as_f64)
            .ok_or_else(|| format!("{name}: polar form requires finite numeric 'mag'"))?;
        let deg = match obj.get("deg") {
            Some(dv) => dv
                .as_f64()
                .ok_or_else(|| format!("{name}: 'deg' must be a finite number"))?,
            None => 0.0,
        };
        if !mag.is_finite() || !deg.is_finite() {
            return Err(format!("{name}: polar components must be finite"));
        }
        if mag < 0.0 {
            return Err(format!("{name}: polar magnitude 'mag' must be non-negative"));
        }
        return Ok(C64::from_polar_deg(mag, deg));
    }
    if has_cart {
        let re = match obj.get("re") {
            Some(rv) => rv
                .as_f64()
                .ok_or_else(|| format!("{name}: 're' must be a finite number"))?,
            None => 0.0,
        };
        let im = match obj.get("im") {
            Some(iv) => iv
                .as_f64()
                .ok_or_else(|| format!("{name}: 'im' must be a finite number"))?,
            None => 0.0,
        };
        if !re.is_finite() || !im.is_finite() {
            return Err(format!("{name}: Cartesian components must be finite"));
        }
        return Ok(C64::new(re, im));
    }
    Err(format!(
        "{name}: complex object must specify {{re, im}} or {{mag, deg}}"
    ))
}

/// Parse a 2x2 complex matrix from JSON object accepting either:
/// - `{p11, p12, p21, p22}`
/// - `{s11, s12, s21, s22}` / `{z11..}` / `{y11..}` / `{t11..}`
/// - `{a, b, c, d}` or `{A, B, C, D}`
pub fn parse_mat2(v: &Value, name: &str) -> Result<Mat2, String> {
    let Some(obj) = v.as_object() else {
        return Err(format!("{name}: expected JSON object for 2x2 matrix"));
    };
    let key_sets: &[(&str, &str, &str, &str)] = &[
        ("p11", "p12", "p21", "p22"),
        ("s11", "s12", "s21", "s22"),
        ("z11", "z12", "z21", "z22"),
        ("y11", "y12", "y21", "y22"),
        ("t11", "t12", "t21", "t22"),
        ("a", "b", "c", "d"),
        ("A", "B", "C", "D"),
    ];
    for &(k11, k12, k21, k22) in key_sets {
        if obj.contains_key(k11)
            && obj.contains_key(k12)
            && obj.contains_key(k21)
            && obj.contains_key(k22)
        {
            return Ok(Mat2::new(
                parse_complex(&obj[k11], &format!("{name}.{k11}"))?,
                parse_complex(&obj[k12], &format!("{name}.{k12}"))?,
                parse_complex(&obj[k21], &format!("{name}.{k21}"))?,
                parse_complex(&obj[k22], &format!("{name}.{k22}"))?,
            ));
        }
    }
    Err(format!(
        "{name}: 2x2 matrix must provide all four entries using p11..p22, s11..s22, z11..z22, y11..y22, t11..t22, or a..d"
    ))
}

/// Convert linear power ratio (> 0) to dB.
pub fn lin_to_db(x: f64) -> Option<f64> {
    if x.is_finite() && x > 0.0 {
        Some(10.0 * libm::log10(x))
    } else {
        None
    }
}

/// Convert dB to linear power ratio.
pub fn db_to_lin(db: f64) -> f64 {
    libm::pow(10.0, db / 10.0)
}
