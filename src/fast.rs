//! native 版 (デスクトップ) だけの、よく呼ばれる関数の速い道。中身は native/src/gen.cpp が作品のコードの中へ展開する。
//! どれも、同じ名前の普通の関数と結果が同じで、当てはまらないときはそちらを呼ぶ。展開されるので短く保ち、重いところは別の関数にする
use super::*;

#[inline(never)]
fn far_goto(t: &mut Target, x: f64, y: f64) { set_xy(t, x, y) }
#[inline(never)]
fn far_down(t: u32) { pen_down(t) }
#[inline(never)]
fn far_color(t: u32, v: V) { pen_color(t, v) }
#[inline(never)]
fn far_num(v: V) -> f64 { to_num(v) }
#[inline(never)]
fn far_letter(i: i32, s: V) -> V { letter(i, s) }
#[inline(never)]
fn far_eq(a: V, b: V) -> i32 { eq_str(a, b) as i32 }
#[inline(never)]
fn far_length(v: V) -> u32 { length(v) }

#[inline(always)]
fn ink(p: &mut Pen, c: u32, a: f32) { unsafe { v128_store(p.ink.as_mut_ptr() as *mut v128, u32x4((p.size as f32).to_bits(), 0, c, a.to_bits())) } }

/// 特別なことが無ければ動かす
#[inline(always)]
fn go(t: &mut Target, x: f64, y: f64) {
    let r = rt();
    if t.odd() || r.cfg.fencing && !crate::draw::within(t, x, y) { return far_goto(t, x, y) }
    let to = f64x2(x, y);
    if t.pen.down { if !r.pen.quick(&t.pen, t.xy(), to) { return far_goto(t, x, y) } } else if t.visible != 0 { r.flags.redraw = true }
    unsafe { v128_store(&mut t.x as *mut f64 as *mut v128, to) }
    disturb(t);
}

/// to_num。数字だけの短い文字列なら、その場で読む
#[inline(always)]
pub fn read(v: V) -> f64 {
    let x = v & 0xFFFF_FFFF_FFFF;
    if tag(v) != T_INL { return far_num(v) }
    let pad = (x | 1).leading_zeros() & !7;
    let d = (x << pad).wrapping_sub(0x3030_3030_3030_3030 << pad);
    if (d.wrapping_add(0x7676_7676_7676_7676) | d) & 0x8080_8080_8080_8080 != 0 { return far_num(v) }
    let d = d.wrapping_mul(10).wrapping_add(d >> 8);
    let (a, b) = (d & 0x0000_00FF_0000_00FF, d >> 16 & 0x0000_00FF_0000_00FF);
    (a.wrapping_mul(0x000F_4240_0000_0064).wrapping_add(b.wrapping_mul(0x0000_2710_0000_0001)) >> 32) as u32 as f64
}

ex! {
    fast_goto(t: T, x: f64, y: f64) { go(tg(t), x, y) }
    fast_goto_raw(t: T, x: f64, y: f64) { go(tg(t), x, y) }
    fast_pen_down(t: T) {
        let p = tg(t);
        p.pen.down = true;
        if !rt().pen.quick(&p.pen, p.xy(), p.xy()) { far_down(t) }
    }
    fast_pen_up(t: T) { tg(t).pen.down = false }
    fast_pen_size(t: T, s: f64) { tg(t).pen.resize(s) }
    fast_pen_color(t: T, v: V) {
        let p = &mut tg(t).pen;
        let n = f(v);
        // 印の付いた値も NaN なので、ここで外れる
        if !(n.abs() < 9.2e18) { return far_color(t, v) }
        let n = n as i64 as u32;
        if (n >> 24).wrapping_add(1) & 255 > 1 { return thin(p, n) } // 不透明度が 0 (無指定) でも 255 でもない
        let key = 1 << 31 | n & 0xFF_FFFF;
        // 前と同じ色なら、変わるものが無い
        if p.col == key && p.tra == 0.0 { return }
        p.col = key; p.tra = 0.0;
        ink(p, known(key), 1.0)
    }
    // 前もって分かっている、不透明な色。c: key を変換したもの
    fast_pen_ink(t: T, key: u32, c: u32) {
        let p = &mut tg(t).pen;
        p.col = key; p.tra = 0.0;
        ink(p, c, 1.0)
    }
    // k: 0 色, 1 鮮やかさ, 2 明るさ, 3 透明度
    fast_pen_param(t: T, k: u32, v: f64, add: i32) {
        let p = &mut tg(t).pen;
        let base = |x: f64| v + if add != 0 { x } else { 0.0 };
        let clamp = |v: f64| js_min(js_max(v, 0.0), 100.0);
        if k == 3 {
            // 透明度だけなら、色はそのまま
            p.tra = clamp(base(p.tra));
            return tint(p, p.ink[2].to_bits() & 0xFF_FFFF)
        }
        p.settle();
        match k { 0 => p.hue = wrap(base(p.hue), 0.0, 100.0), 1 => p.sat = clamp(base(p.sat)), _ => p.bri = clamp(base(p.bri)) }
        let c = shade(p);
        tint(p, c)
    }
    fast_tonum(v: V) -> f64 { read(v) }
    fast_length(v: V) -> f64 { (if tag(v) == T_INL { (64 - ((v << 16) >> 16).leading_zeros() + 7) / 8 } else { far_length(v) }) as f64 }
    fast_letter(i: f64, s: V) -> V {
        let i = crate::math::to_i32(i);
        if tag(s) != T_INL { return far_letter(i, s) }
        let k = (i as u32).wrapping_sub(1);
        if k < 6 { EMPTY | (s >> (k * 8)) & 255 } else { EMPTY }
    }
    fast_eq_s(a: V, b: V) -> i32 {
        if a == b { return 1 }
        // 埋め込み文字列どうしなら、大文字と小文字の違いのビットのほかが違えば等しくない
        if tag(a) == T_INL && tag(b) == T_INL && (a ^ b) & !0x2020_2020_2020 != 0 { return 0 }
        far_eq(a, b)
    }
}
#[inline(always)]
fn tint(p: &mut Pen, c: u32) { if p.tra == 0.0 { ink(p, c, 1.0) } else { far_tint(p, c) } }
/// pen_apply。3色をまとめて計算する
#[inline(never)]
fn far_tint(p: &mut Pen, c: u32) { let a = 1.0 - p.tra / 100.0; ink(p, c | fix(c, a) << 24, a as f32) }
/// 半透明の色 (上から不透明度, RGB)
#[inline(never)]
fn thin(p: &mut Pen, n: u32) {
    let (key, tra) = (1 << 31 | n & 0xFF_FFFF, 100.0 * (1.0 - (n >> 24) as f64 / 255.0));
    if p.col == key && p.tra == tra { return }
    p.col = key; p.tra = tra;
    far_tint(p, known(key))
}
/// ink_fix と同じ (不透明なら 0)
#[inline(always)]
fn fix(c: u32, a: f64) -> u32 {
    if a == 1.0 { return 0 }
    // 下から [R, G, B, 0]
    let c = u32x4_extend_low_u16x8(u16x8_extend_low_u8x16(u32x4(c, 0, 0, 0)));
    let (k, a2) = (f64x2_splat(255.0), f64x2_splat(a));
    let up = |c: v128| f32x4_demote_f64x2_zero(f64x2_mul(f64x2_div(f64x2_convert_low_i32x4(c), k), a2));
    let want = i32x4_shuffle::<0, 1, 4, 5>(up(c), up(i32x4_shuffle::<2, 3, 2, 3>(c, c)));
    let got = f32x4_mul(f32x4_div(f32x4_convert_i32x4(c), f32x4_splat(255.0)), f32x4_splat(a as f32));
    let d = i32x4_max(i32x4_min(i32x4_sub(want, got), i32x4_splat(2)), i32x4_splat(-3));
    let d = i32x4_add(d, v128_and(i32x4_shr(d, 31), i32x4_splat(6)));
    (i32x4_extract_lane::<0>(d) + 6 * i32x4_extract_lane::<1>(d) + 36 * i32x4_extract_lane::<2>(d)) as u32
}

/// convert の答えを表から引く。当たり外れが混ざると、分岐の読み違いの方が高く付くので、4回に3回は当たる間だけ使う
#[inline(never)]
fn known(key: u32) -> u32 {
    static mut SCORE: i32 = 0;
    unsafe {
        if AWAY > 0 { AWAY -= 1; return through(key) }
        let e = &mut (*(&raw mut COLORS))[(key.wrapping_mul(0x9E37_79B1) >> 22) as usize];
        if (*e >> 32) as u32 == key { SCORE = (SCORE + 1).min(64); return *e as u32 }
        SCORE -= 3;
        if SCORE < -64 { AWAY = 4096; SCORE = 0 }
        let c = through(key);
        *e = (key as u64) << 32 | c as u64;
        c
    }
}
/// convert と同じ
#[inline(never)]
fn through(key: u32) -> u32 {
    static N: [f64; 256] = { let mut t = [0.0; 256]; let mut i = 0; while i < 256 { t[i] = i as f64 / 255.0; i += 1 } t };
    let c = [key >> 16 & 255, key >> 8 & 255, key & 255];
    let (lo, hi) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    if lo == hi { return convert(key) }
    let n = c.map(|x| N[x as usize]);
    let (x, v) = (N[lo as usize], N[hi as usize]);
    let k = ((c[0] != lo) as usize) * (1 + (c[1] != lo) as usize);
    const NEXT: [(u8, u8, f64); 3] = [(1, 2, 3.0), (2, 0, 5.0), (0, 1, 1.0)];
    let (a, b, i) = NEXT[k];
    let d = v - x;
    let h = (i - (n[a as usize] - n[b as usize]) / d) * 60.0;
    let h = if h == 360.0 { 0.0 } else { h };
    let h = h / 360.0 * 100.0 * 360.0 / 100.0;
    let h = if h >= 360.0 { h - 360.0 } else { h };
    mix_in(h, (d / v * 100.0 / 100.0).min(1.0), (v * 100.0 / 100.0).min(1.0))
}
/// to_rgb と pack をまとめたもの。色はばらばらに来るので、分岐を作らない
#[inline(never)]
fn shade(p: &mut Pen) -> u32 { mix(p.hue * 360.0 / 100.0, p.sat / 100.0, p.bri / 100.0) }
fn mix(h: f64, s: f64, v: f64) -> u32 {
    if !(h >= 0.0 && h < 360.0) { return pack(to_rgb(h, s, v)) }
    let (s, v) = (s.min(1.0).max(0.0), v.min(1.0).max(0.0));
    mix_in(h, s, v)
}
#[inline(always)]
fn mix_in(h: f64, s: f64, v: f64) -> u32 {
    let h = h / 60.0;
    let i = h as u32;
    let f = h - i as f64;
    let g = if i & 1 == 1 { f } else { 1.0 - f };
    let q = |x: f64| (x * 255.0) as u32;
    // 番号ごとの、最大・最小・間の色を置く場所
    const AT: [[u8; 3]; 8] = [[0, 16, 8], [8, 16, 0], [8, 0, 16], [16, 0, 8], [16, 8, 0], [0, 8, 16], [0, 16, 8], [0, 16, 8]];
    let at = AT[i as usize & 7];
    q(v) << at[0] | q(v * (1.0 - s)) << at[1] | q(v * (1.0 - s * g)) << at[2]
}
/// 検査用: 全ての色で through が convert と同じか。違った数を返す
#[no_mangle]
extern "C" fn check_through() -> u32 { (0..1u32 << 24).filter(|&k| through(1 << 31 | k) != convert(1 << 31 | k)).count() as u32 }
/// 検査用: mix が to_rgb と、fix が ink_fix と同じか。違った数を返す
#[no_mangle]
extern "C" fn check_mix(n: u32) -> u32 {
    let mut x = 0x1234_5678_9ABC_DEFFu64;
    let mut r = || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x };
    let mut one = |top: f64| { let k = r(); match k % 5 { 0 => (k >> 8) as f64 % 101.0 * top / 100.0, 1 => (k >> 8) as f64 % 1001.0 * top / 1000.0, 2 => [0.0, -0.0, top, f64::NAN, f64::INFINITY, -1.0, top + 1.0, top * (1.0 - f64::EPSILON)][(k >> 8) as usize & 7], _ => (k >> 11) as f64 / (1u64 << 53) as f64 * top } };
    (0..n).filter(|_| {
        let (h, s, v) = (one(360.0), one(1.0), one(1.0));
        let c = pack(to_rgb(h, s, v));
        let a = one(1.0);
        mix(h, s, v) != c || a >= 0.0 && a < 1.0 && fix(c, a) != ink_fix([c & 255, c >> 8 & 255, c >> 16].map(|x| x as f64), a)
    }).count() as u32
}
/// 定数の色: (1<<31 | RGB, 変換した色)。不透明でなければ None
pub fn const_ink(v: V) -> Option<(u32, u32)> {
    let c = if is_hex(v) { hex(v).unwrap_or([0; 3]) } else { let n = crate::math::to_i32(to_num(v)) as u32; if (n >> 24).wrapping_add(1) & 255 > 1 { return None } [(n >> 16) as u8, (n >> 8) as u8, n as u8] };
    let key = 1 << 31 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
    Some((key, convert(key)))
}
