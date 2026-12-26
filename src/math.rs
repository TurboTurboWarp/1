//! 三角関数・剰余など。TurboWarp と同じ丸め。
use std::f64::consts::PI;

// 末尾ビットまで TurboWarp と揃えるため、超越関数はブラウザの Math.* を使う
#[link(wasm_import_module = "math")]
extern "C" {
    #[link_name = "sin"] fn js_sin(x: f64) -> f64;
    #[link_name = "cos"] fn js_cos(x: f64) -> f64;
    #[link_name = "tan"] fn js_tan(x: f64) -> f64;
    #[link_name = "atan2"] fn js_atan2(y: f64, x: f64) -> f64;
    #[link_name = "pow"] fn js_pow(x: f64, y: f64) -> f64;
}
pub fn msin(x: f64) -> f64 { unsafe { js_sin(x) } }
pub fn mcos(x: f64) -> f64 { unsafe { js_cos(x) } }
pub fn mtan(x: f64) -> f64 { unsafe { js_tan(x) } }
pub fn atan2(y: f64, x: f64) -> f64 { unsafe { js_atan2(y, x) } }
pub fn pow(x: f64, y: f64) -> f64 { unsafe { js_pow(x, y) } }

/// JS の Math.round (0.49999999999999994 と -0 も正しく扱う)
#[inline]
pub fn round(n: f64) -> f64 {
    let f = n.floor();
    let r = if n - f >= 0.5 { f + 1.0 } else { f };
    if r == 0.0 { r.copysign(n) } else { r }
}

const SIZE: usize = 1024;
const QUARTER: usize = 256;
const RAD: f64 = PI / 180.0;
const S3: f64 = RAD * RAD * RAD / 6.0;
const C2: f64 = RAD * RAD / 2.0;
const C4: f64 = RAD * RAD * RAD * RAD / 24.0;
const MAGIC: f64 = 6755399441055744.0;
static mut SIN: [f64; SIZE + QUARTER] = [0.0; SIZE + QUARTER];

pub fn init() {
    for i in 0..SIZE + QUARTER {
        unsafe { SIN[i] = msin(i as f64 * PI * 2.0 / SIZE as f64) * 1e10 }
    }
}

fn round10(n: f64) -> f64 {
    if n.abs() < 1000.0 {
        let s = n * 1e10;
        let r = (s + MAGIC) - MAGIC;
        if (s - r).abs() < 0.499 { return if r == 0.0 { 0f64.copysign(n) } else { r / 1e10 } }
    }
    if !n.is_finite() || n.abs() >= 1e21 { return n }
    format!("{:.10}", n).parse().unwrap()
}

#[inline(always)]
fn table(a: f64) -> (f64, f64, f64) {
    let step = (a * (SIZE as f64 / 360.0) + MAGIC) - MAGIC;
    let i = (step as i32 & (SIZE as i32 - 1)) as usize;
    unsafe { (SIN[i], SIN[i + QUARTER], a - step * (360.0 / SIZE as f64)) }
}

pub fn sin(a: f64) -> f64 {
    if a.abs() < 3600.0 {
        let (s, c, x) = table(a);
        let x2 = x * x;
        let v = s * (1.0 - x2 * (C2 - x2 * C4)) + c * x * (RAD - x2 * S3);
        let r = (v + MAGIC) - MAGIC;
        if (v - r).abs() < 0.4995 && r != 0.0 { return r / 1e10 }
    }
    if a == 0.0 { return 0.0 }
    round10(msin(PI * a / 180.0))
}
pub fn cos(a: f64) -> f64 {
    if a.abs() < 3600.0 {
        let (s, c, x) = table(a);
        let x2 = x * x;
        let v = c * (1.0 - x2 * (C2 - x2 * C4)) - s * x * (RAD - x2 * S3);
        let r = (v + MAGIC) - MAGIC;
        if (v - r).abs() < 0.4995 && r != 0.0 { return r / 1e10 }
    }
    round10(mcos(PI * a / 180.0))
}
pub fn tan(a: f64) -> f64 {
    if a == 0.0 { return 0.0 }
    let b = fmod(a, 360.0);
    if b == 90.0 || b == -270.0 { return f64::INFINITY }
    if b == -90.0 || b == 270.0 { return f64::NEG_INFINITY }
    round10(mtan(PI * b / 180.0))
}

/// C の fmod (常に正確)
#[inline]
pub fn fmod(a: f64, b: f64) -> f64 {
    let (x, y) = (a.abs(), b.abs());
    if x < y { return a }
    // 変換が要る値を含む式は、まず NaN のまま計算してみる
    if x != x || y != y { return f64::NAN }
    // 2^64 未満の整数どうし
    if x < 18446744073709551616.0 && y >= 1.0 {
        let (m, n) = (x as u64, y as u64);
        if m as f64 == x && n as f64 == y { return ((m % n) as f64).copysign(a) }
    }
    fmod_slow(a, x, y)
}
fn fmod_slow(a: f64, x: f64, y: f64) -> f64 {
    let (p, q) = (x.to_bits(), y.to_bits());
    let (e, g) = ((p >> 52) as i32, (q >> 52) as i32);
    if e == 0 || g == 0 || e == 2047 || g == 2047 || x != x || y != y { return libm::fmod(a, y) }
    const M: u64 = (1 << 52) - 1;
    let (mut m, n) = (p & M | 1 << 52, q & M | 1 << 52);
    // x = m * 2^(e-1075), y = n * 2^(g-1075)。指数の差を11ビットずつ消化する
    let mut d = e - g;
    m %= n;
    while d > 0 && m != 0 { let k = d.min(11); m = (m << k) % n; d -= k }
    // m < n < 2^53 なので m も 2^(g-1075) も正確に表せる
    let r = if g > 53 { m as f64 * f64::from_bits(((g - 52) as u64) << 52) } else { return libm::fmod(a, y) };
    r.copysign(a)
}
/// Scratch の mod
pub fn modulo(a: f64, b: f64) -> f64 {
    let r = fmod(a, b);
    if r / b < 0.0 { r + b } else { r }
}

/// ToInt32
pub fn to_i32(n: f64) -> i32 {
    if n.abs() < 9.2e18 { n as i64 as i32 }
    else if n.is_finite() { fmod(n, 4294967296.0) as i64 as i32 }
    else { 0 }
}

