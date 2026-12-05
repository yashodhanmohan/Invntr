//! The same maths on every machine.
//!
//! `f64::sin`, `exp`, `powf` and the other transcendental functions call the C maths library of
//! the operating system, and those libraries do not agree in the last digit: measured on macOS
//! (arm64) against Linux (x86-64), 24 of 28 function families gave different bits somewhere in
//! 200,000 arguments. Square roots, sums, products and quotients are the same everywhere, so the
//! maths library is what makes an instrument's readings differ between two labs.
//!
//! This crate defines the C names themselves (`sin`, `cos`, `exp`, `pow`, `hypot`, ...) on top of
//! `libm`, a pure-Rust library that computes the same bits on every platform. A program that
//! links it has every such call, its own and its libraries', answered here and not by the
//! operating system. [`anchor`] must be called once (the instrument protocol does it when it
//! reads a request) so that the linker keeps these definitions.
//!
//! The `libm` version is pinned exactly: a new version may round differently, and that would be a
//! change in every instrument's readings.

#![allow(unsafe_code, clippy::missing_safety_doc)]

macro_rules! one {
    ($($name:ident = $f:path),* $(,)?) => { $( #[unsafe(no_mangle)] pub extern "C" fn $name(x: f64) -> f64 { $f(x) } )* };
}
macro_rules! two {
    ($($name:ident = $f:path),* $(,)?) => { $( #[unsafe(no_mangle)] pub extern "C" fn $name(x: f64, y: f64) -> f64 { $f(x, y) } )* };
}
macro_rules! one_f32 {
    ($($name:ident = $f:path),* $(,)?) => { $( #[unsafe(no_mangle)] pub extern "C" fn $name(x: f32) -> f32 { $f(x) } )* };
}
macro_rules! two_f32 {
    ($($name:ident = $f:path),* $(,)?) => { $( #[unsafe(no_mangle)] pub extern "C" fn $name(x: f32, y: f32) -> f32 { $f(x, y) } )* };
}

one!(
    sin = libm::sin, cos = libm::cos, tan = libm::tan, asin = libm::asin, acos = libm::acos, atan = libm::atan,
    sinh = libm::sinh, cosh = libm::cosh, tanh = libm::tanh, asinh = libm::asinh, acosh = libm::acosh, atanh = libm::atanh,
    exp = libm::exp, expm1 = libm::expm1,
    log = libm::log, log2 = libm::log2, log10 = libm::log10, log1p = libm::log1p,
    cbrt = libm::cbrt, tgamma = libm::tgamma, lgamma = libm::lgamma, erf = libm::erf, erfc = libm::erfc,
);
two!(pow = libm::pow, atan2 = libm::atan2, hypot = libm::hypot, fmod = libm::fmod);
one_f32!(
    sinf = libm::sinf, cosf = libm::cosf, tanf = libm::tanf, asinf = libm::asinf, acosf = libm::acosf, atanf = libm::atanf,
    sinhf = libm::sinhf, coshf = libm::coshf, tanhf = libm::tanhf, expf = libm::expf,
    expm1f = libm::expm1f, logf = libm::logf, log2f = libm::log2f, log10f = libm::log10f, log1pf = libm::log1pf, cbrtf = libm::cbrtf,
);
two_f32!(powf = libm::powf, atan2f = libm::atan2f, hypotf = libm::hypotf, fmodf = libm::fmodf);

// Names a compiler substitutes for combinations of the above. Each is defined as the plain
// combination, so the substitution changes nothing.

/// Sine and cosine at once, as glibc names it: `void sincos(double, double *, double *)`. The two
/// results are taken as `&mut f64`, which a C caller's non-null pointers are; the only caller is
/// code the compiler writes itself when a program asks for both `sin(x)` and `cos(x)`.
#[unsafe(no_mangle)]
pub extern "C" fn sincos(x: f64, s: &mut f64, c: &mut f64) {
    *s = libm::sin(x);
    *c = libm::cos(x);
}
#[unsafe(no_mangle)]
pub extern "C" fn sincosf(x: f32, s: &mut f32, c: &mut f32) {
    *s = libm::sinf(x);
    *c = libm::cosf(x);
}

#[repr(C)]
pub struct SinCos {
    pub sin: f64,
    pub cos: f64,
}
#[repr(C)]
pub struct SinCosF {
    pub sin: f32,
    pub cos: f32,
}
/// Sine and cosine at once, as Apple's library names it.
#[unsafe(no_mangle)]
pub extern "C" fn __sincos_stret(x: f64) -> SinCos {
    SinCos { sin: libm::sin(x), cos: libm::cos(x) }
}
#[unsafe(no_mangle)]
pub extern "C" fn __sincosf_stret(x: f32) -> SinCosF {
    SinCosF { sin: libm::sinf(x), cos: libm::cosf(x) }
}
#[unsafe(no_mangle)]
pub extern "C" fn __sinpi(x: f64) -> f64 {
    libm::sin(core::f64::consts::PI * x)
}
#[unsafe(no_mangle)]
pub extern "C" fn __cospi(x: f64) -> f64 {
    libm::cos(core::f64::consts::PI * x)
}
#[unsafe(no_mangle)]
pub extern "C" fn __sincospi_stret(x: f64) -> SinCos {
    SinCos { sin: libm::sin(core::f64::consts::PI * x), cos: libm::cos(core::f64::consts::PI * x) }
}

// Powers of 10 and of 2. A compiler may turn `pow(10.0, x)` into `exp10(x)` and `pow(2.0, x)` into
// `exp2(x)`, and it does so on some machines and not on others (measured: `10f64.powf(x)` gave
// different bits on macOS arm64 and Linux x86-64 while `exp10` and `pow` were separate functions).
// So both spellings are one function here: whichever the compiler picks, the answer is `pow`'s.
#[unsafe(no_mangle)]
pub extern "C" fn exp10(x: f64) -> f64 {
    libm::pow(10.0, x)
}
#[unsafe(no_mangle)]
pub extern "C" fn __exp10(x: f64) -> f64 {
    libm::pow(10.0, x)
}
#[unsafe(no_mangle)]
pub extern "C" fn exp2(x: f64) -> f64 {
    libm::pow(2.0, x)
}
#[unsafe(no_mangle)]
pub extern "C" fn exp10f(x: f32) -> f32 {
    libm::powf(10.0, x)
}
#[unsafe(no_mangle)]
pub extern "C" fn __exp10f(x: f32) -> f32 {
    libm::powf(10.0, x)
}
#[unsafe(no_mangle)]
pub extern "C" fn exp2f(x: f32) -> f32 {
    libm::powf(2.0, x)
}

/// Keeps every definition above in the program: call it once. Returns nothing of interest.
pub fn anchor() -> usize {
    let one: [extern "C" fn(f64) -> f64; 28] = [
        sin, cos, tan, asin, acos, atan, sinh, cosh, tanh, asinh, acosh, atanh, exp, exp2, exp10, expm1, log, log2, log10, log1p, cbrt, tgamma, lgamma, erf, erfc, __sinpi, __cospi, __exp10,
    ];
    let two: [extern "C" fn(f64, f64) -> f64; 3] = [pow, atan2, hypot];
    let one_f: [extern "C" fn(f32) -> f32; 19] = [sinf, cosf, tanf, asinf, acosf, atanf, sinhf, coshf, tanhf, expf, exp2f, exp10f, expm1f, logf, log2f, log10f, log1pf, cbrtf, __exp10f];
    let two_f: [extern "C" fn(f32, f32) -> f32; 3] = [powf, atan2f, hypotf];
    let mut k = 0usize;
    for f in one {
        k = k.wrapping_add(std::hint::black_box(f as *const () as usize));
    }
    for f in two {
        k = k.wrapping_add(std::hint::black_box(f as *const () as usize));
    }
    for f in one_f {
        k = k.wrapping_add(std::hint::black_box(f as *const () as usize));
    }
    for f in two_f {
        k = k.wrapping_add(std::hint::black_box(f as *const () as usize));
    }
    k = k.wrapping_add(std::hint::black_box(sincos as *const () as usize)).wrapping_add(std::hint::black_box(sincosf as *const () as usize));
    k = k.wrapping_add(std::hint::black_box(__sincos_stret as *const () as usize)).wrapping_add(std::hint::black_box(__sincosf_stret as *const () as usize));
    k.wrapping_add(std::hint::black_box(__sincospi_stret as *const () as usize))
}
