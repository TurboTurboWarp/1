//! 描画対象の変形・外接矩形・当たり判定。scratch-render と同じ式・同じ精度 (f32保存) で計算する。
use crate::rt::*;
use std::arch::wasm32::*;
use std::f64::consts::PI;

pub struct Skin {
    pub w: f64, pub h: f64, pub cx: f32, pub cy: f32, pub svg: bool, pub max_scale: f64,
    pub cur_scale: f64, // 当たり判定用に読み込んだ解像度 (0=未読込)
    pub want: f64,      // これまでに要求された最大解像度
    pub iw: i32, pub ih: i32, pub px: u32,
    /// 描画リストに入れたことのある解像度 (mip の指数) の集合
    shown: u32,
}
impl Skin {
    /// 使われる解像度を覚える (当たり判定用の絵は、これまでの最大の解像度で読む)
    #[inline]
    pub fn need(&mut self, k: f64) { if self.svg { self.want = most(self.want, k) } }
    pub fn empty() -> Skin { Skin { w: 0.0, h: 0.0, cx: 0.0, cy: 0.0, svg: false, max_scale: 1.0, cur_scale: 0.0, want: 0.0, iw: 0, ih: 0, px: 0, shown: 0 } }
    /// この解像度で描画リストに入るのは初めてか
    pub fn first(&mut self, mip: f64) -> bool {
        if !self.svg { return false }
        let bit = 1 << ((mip.to_bits() >> 52) as i32 - 1023 + 8).clamp(0, 31);
        let new = self.shown & bit == 0;
        self.shown |= bit;
        new
    }
    fn mip(&self, s: [f32; 2]) -> f64 {
        let m = (s[0].abs()).max(s[1].abs()) as f64;
        let r = (m / 100.0).min(self.max_scale);
        2f64.powi((r.log2().ceil() as i32 + 8).max(0) - 8)
    }
}

pub struct Draw {
    pub pos: [f32; 2], pub dir: f64, pub scale: [f32; 2], pub m: [f32; 6], pub inv: [f32; 6],
    /// dirty: 形が変わった, moved: 位置だけ変わった
    pub dirty: bool, pub moved: bool, pub inv_dirty: bool,
    /// 形だけで決まる値: 中心のずれ・外接矩形の半分・真っ直ぐで等倍か・要る解像度
    off: [f64; 2], half: [f64; 2], pub plain: bool, pub mip: f64, pub big: f32,
    pub ext: [f64; 4], // pos からの相対 AABB [左,右,下,上] (近似。フェンスの早期判定用)
    pub ext_ok: bool,
    pub rot: (f64, f32, f32), // 直前の向きと cos, sin
    pub hull: Vec<(f64, f64)>, pub hull_dirty: bool,
}
impl Draw {
    pub fn new() -> Draw { Draw { pos: [0.0; 2], dir: 90.0, scale: [100.0; 2], m: [0.0; 6], inv: [0.0; 6], dirty: true, moved: true, inv_dirty: true, off: [0.0; 2], half: [0.0; 2], plain: false, mip: 0.0, big: 0.0, ext: [0.0; 4], ext_ok: false, rot: (f64::NAN, 0.0, 0.0), hull: Vec::new(), hull_dirty: true } }
    pub fn changed(&mut self) { self.dirty = true; self.inv_dirty = true }
    pub fn reshaped(&mut self) { self.changed(); self.ext_ok = false }
}

/// a が NaN なら b。f64::max / min は関数の呼び出しになり遅い
#[inline(always)]
fn most(a: f64, b: f64) -> f64 { if a > b { a } else { b } }
#[inline(always)]
fn least(a: f64, b: f64) -> f64 { if a < b { a } else { b } }
#[derive(Clone, Copy, Debug)]
pub struct Rect { pub l: f64, pub r: f64, pub b: f64, pub t: f64 }
impl Rect {
    pub fn snap(self) -> Rect { Rect { l: self.l.floor(), r: self.r.ceil(), b: self.b.floor(), t: self.t.ceil() } }
    pub fn hits(&self, o: &Rect) -> bool { self.l <= o.r && o.l <= self.r && self.t >= o.b && o.t >= self.b }
    pub fn and(self, o: Rect) -> Rect { Rect { l: self.l.max(o.l), r: self.r.min(o.r), b: self.b.max(o.b), t: self.t.min(o.t) } }
    pub fn or(self, o: Rect) -> Rect { Rect { l: self.l.min(o.l), r: self.r.max(o.r), b: self.b.min(o.b), t: self.t.max(o.t) } }
    /// 画面内に切り詰める (フェンス無効なら画面外の判定も許す)
    pub fn clamp_stage(self) -> Rect {
        let c = &rt().cfg;
        if !c.fencing { return self }
        let (w, h) = (c.hw, c.hh);
        Rect { l: least(most(self.l, -w), w), r: most(least(self.r, w), -w), b: least(most(self.b, -h), h), t: most(least(self.t, h), -h) }
    }
    pub fn empty(&self) -> bool { self.r == self.l || self.t == self.b }
}

pub fn skin_of(t: &Target) -> &'static mut Skin { &mut rt().skins[rt().sprites[t.sprite as usize].costumes[t.costume as usize].skin as usize] }

#[inline]
pub fn transform(d: &mut Draw, s: &Skin) {
    if d.dirty { reshape(d, s) } else if !d.moved { return }
    // 2つの数はまとめて読み書きする。別々に書いてすぐまとめて読むと、CPU が待たされる
    unsafe {
        let p = f64x2_promote_low_f32x4(v128_load64_zero(d.pos.as_ptr() as *const u64));
        v128_store64_lane::<0>(f32x4_demote_f64x2_zero(f64x2_add(v128_load(d.off.as_ptr() as *const v128), p)), d.m.as_mut_ptr().add(4) as *mut u64);
    }
    d.moved = false;
}
#[inline(never)]
fn reshape(d: &mut Draw, s: &Skin) {
    if d.rot.0 != d.dir {
        let rot = (270.0 - d.dir) * PI / 180.0;
        d.rot = (d.dir, crate::math::mcos(rot) as f32, crate::math::msin(rot) as f32);
    }
    let (c, sn) = (d.rot.1 as f64, d.rot.2 as f64);
    let (r00, r01, r10, r11) = (c, sn, -sn, c);
    let (s0, s1) = (d.scale[0] as f64, d.scale[1] as f64);
    let a0 = ((s.cx as f64 - s.w / 2.0) * s0 / 100.0) as f32 as f64;
    let a1 = ((s.cy as f64 - s.h / 2.0) * s1 / 100.0 * -1.0) as f32 as f64;
    let k0 = (s.w * s0 / 100.0) as f32 as f64;
    let k1 = (s.h * s1 / 100.0) as f32 as f64;
    d.m = [(k0 * r00) as f32, (k0 * r01) as f32, (k1 * r10) as f32, (k1 * r11) as f32, 0.0, 0.0];
    d.off = [r00 * a0 + r10 * a1, r01 * a0 + r11 * a1];
    d.half = [(0.5 * d.m[0] as f64).abs() + (0.5 * d.m[2] as f64).abs(), (0.5 * d.m[1] as f64).abs() + (0.5 * d.m[3] as f64).abs()];
    d.plain = crate::math::fmod(d.dir, 90.0) == 0.0 && d.scale.iter().all(|x| x.abs() > 99.0 && x.abs() < 101.0);
    d.mip = s.mip(d.scale);
    d.big = d.scale[0].abs().max(d.scale[1].abs());
    d.dirty = false;
}
/// 画面での位置 (高品質ペンでなければ整数に丸める)
#[inline(always)]
pub fn at(p: v128) -> v128 {
    if rt().cfg.hq { return f32x4_demote_f64x2_zero(p) }
    let f = f64x2_floor(p);
    f32x4_demote_f64x2_zero(f64x2_add(f, v128_and(f64x2_ge(f64x2_sub(p, f), f64x2_splat(0.5)), f64x2_splat(1.0))))
}
/// 位置を x, y に合わせる。動くたびにやると高くつくので、変形後の形が要る直前に呼ぶ
#[inline]
pub fn place(t: &mut Target) -> &mut Draw {
    let (p, d) = (at(t.xy()), &mut t.draw);
    unsafe {
        let was = d.pos.as_mut_ptr() as *mut u64;
        if i64x2_extract_lane::<0>(p) as u64 != was.read_unaligned() { v128_store64_lane::<0>(p, was); d.moved = true; d.inv_dirty = true }
    }
    d
}
pub fn aabb(t: &mut Target) -> Rect { let s = skin_of(t); aabb_of(t, s) }
#[inline]
pub fn aabb_of(t: &mut Target, s: &Skin) -> Rect {
    let d = place(t);
    transform(d, s);
    let ([x, y], px, py) = (d.half, d.m[4] as f64, d.m[5] as f64);
    Rect { l: -x + px, r: x + px, b: -y + py, t: y + py }
}
fn inverse(d: &mut Draw, s: &Skin) {
    transform(d, s);
    if !d.inv_dirty { return }
    let m = d.m.map(|x| x as f64);
    let k = 1.0 / (m[0] * m[3] - m[2] * m[1]);
    d.inv = [(k * m[3]) as f32, (-k * m[1]) as f32, (-k * m[2]) as f32, (k * m[0]) as f32,
        (k * (m[2] * m[5] - m[4] * m[3])) as f32, (k * (m[4] * m[1] - m[0] * m[5])) as f32];
    d.inv_dirty = false;
}

pub fn effect_uniform(i: usize, x: f64) -> f64 {
    match i {
        0 => crate::math::fmod(x / 200.0, 1.0),
        1 => ((x + 100.0) / 100.0).max(0.0),
        2 => -x * PI / 180.0,
        3 => x.abs() / 10.0,
        4 => crate::math::round((x.abs() + 10.0) / 10.0).min(512.0).max(1.0),
        5 => x.min(100.0).max(-100.0) / 100.0,
        _ => 1.0 - x.min(100.0).max(0.0) / 100.0,
    }
}
#[inline]
pub fn effect_bits(e: &[f64; 7]) -> u32 {
    // ほとんどの絵は効果を使わない
    let at = |i: usize| unsafe { v128_load(e.as_ptr().add(i) as *const v128) };
    if !v128_any_true(v128_or(v128_or(at(0), at(2)), v128_or(at(4), at(5)))) { return 0 }
    (0..7).filter(|&i| e[i] != 0.0 && e[i] == e[i]).map(|i| 1 << i).sum()
}

fn warp_point(e: &[f64; 7], bits: u32, s: &Skin, p: &mut [f32; 2]) {
    let u = |i| effect_uniform(i, e[i]);
    if bits & 16 != 0 { let k = u(4); for q in p.iter_mut() { *q = crate::math::fmod(k * *q as f64, 1.0) as f32 } }
    if bits & 8 != 0 {
        let k = u(3);
        let (tx, ty) = (s.w / k, s.h / k);
        p[0] = (((p[0] as f64 * tx).floor() + 0.5) / tx) as f32;
        p[1] = (((p[1] as f64 * ty).floor() + 0.5) / ty) as f32;
    }
    if bits & 4 != 0 {
        let (x, y) = (p[0] as f64 - 0.5, p[1] as f64 - 0.5);
        let w = (1.0 - (x * x + y * y).sqrt() / 0.5).max(0.0);
        let a = u(2) * w * w;
        let (sn, c) = (crate::math::msin(a), crate::math::mcos(a));
        p[0] = (c * x + sn * y + 0.5) as f32;
        p[1] = (-sn * x + c * y + 0.5) as f32;
    }
    if bits & 2 != 0 {
        let (x, y) = ((p[0] as f64 - 0.5) / 0.5, (p[1] as f64 - 0.5) / 0.5);
        let l = (x * x + y * y).sqrt();
        let r = crate::math::pow(l.min(1.0), u(1)) * l.max(1.0);
        p[0] = (0.5 + r * (x / l) * 0.5) as f32;
        p[1] = (0.5 + r * (y / l) * 0.5) as f32;
    }
}

/// 当たり判定に使う一つの描画対象
pub struct Item { d: *mut Draw, s: *mut Skin, e: [f64; 7], bits: u32, nearest: bool, pre: bool }

pub fn load_silhouette(id: u32, s: &mut Skin) {
    if s.want == 0.0 { s.want = 1.0 }
    if s.cur_scale >= s.want { return }
    unsafe {
        let mut dim = [0u32; 2];
        if s.px != 0 { free(s.px, s.iw as u32 * s.ih as u32 * 4) }
        s.px = js_load_skin(id, s.want, dim.as_mut_ptr() as u32);
        s.iw = dim[0] as i32; s.ih = dim[1] as i32;
    }
    s.cur_scale = s.want;
}

pub fn skin_id(t: &Target) -> u32 { rt().sprites[t.sprite as usize].costumes[t.costume as usize].skin }
pub fn prepare(t: &mut Target) -> Item {
    let id = skin_id(t);
    let s = skin_of(t);
    inverse(place(t), s);
    let bits = effect_bits(&t.effects);
    s.need(t.draw.mip);
    load_silhouette(id, s);
    let near = !s.svg || (bits & 30 == 0 && t.draw.plain);
    Item { d: &mut t.draw, s, e: t.effects, bits, nearest: near, pre: false }
}
/// 描くときの解像度を覚える。先に place で位置を合わせておく
pub fn note_drawn(t: &mut Target) { let s = skin_of(t); transform(&mut t.draw, s); s.need(t.draw.mip) }

impl Item {
    fn local(&self, x: f64, y: f64) -> [f32; 2] {
        let m = unsafe { (*self.d).inv }.map(|x| x as f64);
        let mut p = [(0.5 - (x * m[0] + y * m[2] + m[4])) as f32, ((x * m[1] + y * m[3] + m[5]) + 0.5) as f32];
        for q in &mut p { if (*q as f64).abs() < 1e-6 { *q = 0.0 } }
        if self.bits != 0 && p.iter().all(|&q| q >= 0.0 && q < 1.0) { warp_point(&self.e, self.bits, unsafe { &*self.s }, &mut p) }
        p
    }
    fn alpha(&self, x: i32, y: i32) -> bool {
        let s = unsafe { &*self.s };
        if x >= s.iw || y >= s.ih || x < 0 || y < 0 || s.px == 0 { return false }
        unsafe { *((s.px + ((y * s.iw + x) * 4 + 3) as u32) as *const u8) > 0 }
    }
    fn touch_local(&self, p: [f32; 2], nearest: bool) -> bool {
        let s = unsafe { &*self.s };
        let x = (p[0] as f64 * (s.iw - 1) as f64).floor() as i32;
        let y = (p[1] as f64 * (s.ih - 1) as f64).floor() as i32;
        self.alpha(x, y) || (!nearest && (self.alpha(x + 1, y) || self.alpha(x, y + 1) || self.alpha(x + 1, y + 1)))
    }
    pub fn touch(&self, x: f64, y: f64) -> bool { self.touch_local(self.local(x, y), self.nearest) }
    /// 色 (Uint8Clamped と同じ丸め)
    fn color(&self, x: f64, y: f64, mask: u32) -> [u8; 4] {
        let p = self.local(x, y);
        let s = unsafe { &*self.s };
        if p[0] < 0.0 || p[1] < 0.0 || p[0] > 1.0 || p[1] > 1.0 || s.px == 0 { return [0; 4] }
        let ix = ((p[0] as f64 * (s.iw - 1) as f64).floor() as i32).min(s.iw - 1).max(0);
        let iy = ((p[1] as f64 * (s.ih - 1) as f64).floor() as i32).min(s.ih - 1).max(0);
        let c = unsafe { *((s.px + ((iy * s.iw + ix) * 4) as u32) as *const [u8; 4]) };
        if self.pre { return c }
        let a = c[3] as f64 / 255.0;
        let mut c = [u8c(c[0] as f64 * a), u8c(c[1] as f64 * a), u8c(c[2] as f64 * a), c[3]];
        let bits = self.bits & mask;
        if c[3] == 0 || bits == 0 { return c }
        if bits & 33 != 0 {
            let a = c[3] as f64 / 255.0;
            for i in 0..3 { c[i] = u8c(c[i] as f64 / a) }
            if bits & 1 != 0 {
                let mut h = rgb2hsv(c);
                if h[2] < 0.055 { h = [0.0, 1.0, 0.055] } else if h[1] < 0.09 { h[0] = 0.0; h[1] = 0.09 }
                h[0] += effect_uniform(0, self.e[0]) + 1.0;
                let r = hsv2rgb(h);
                for i in 0..3 { c[i] = u8c(r[i]) }
            }
            if bits & 32 != 0 { let b = effect_uniform(5, self.e[5]) * 255.0; for i in 0..3 { c[i] = u8c(c[i] as f64 + b) } }
            for i in 0..3 { c[i] = u8c(c[i] as f64 * a) }
        }
        if bits & 64 != 0 { let g = effect_uniform(6, self.e[6]); for i in 0..4 { c[i] = u8c(c[i] as f64 * g) } }
        c
    }
}
fn u8c(x: f64) -> u8 { x.max(0.0).min(255.0).round_ties_even() as u8 }
fn rgb2hsv(c: [u8; 4]) -> [f64; 3] {
    let (mut r, mut g, mut b) = (c[0] as f64 / 255.0, c[1] as f64 / 255.0, c[2] as f64 / 255.0);
    let mut k = 0.0;
    if g < b { std::mem::swap(&mut g, &mut b); k = -1.0 }
    if r < g { std::mem::swap(&mut r, &mut g); k = -2.0 / 6.0 - k }
    let ch = r - g.min(b);
    [(k + (g - b) / (6.0 * ch + f64::EPSILON)).abs(), ch / (r + f64::EPSILON), r]
}
fn hsv2rgb(c: [f64; 3]) -> [f64; 3] {
    let (h, s, v) = (c[0].fract(), c[1], c[2]);
    if s == 0.0 { return [v * 255.0 + 0.5; 3] }
    let i = (h * 6.0) as i32;
    let f = h * 6.0 - i as f64;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i { 0 => [v, t, p], 1 => [q, v, p], 2 => [p, v, t], 3 => [p, q, v], 4 => [t, p, v], 5 => [v, p, q], _ => [0.0; 3] }.map(|x| x * 255.0 + 0.5)
}

// ---- 凸包による正確な外接矩形 ----

pub fn fast_bounds(t: &mut Target) -> Rect { let s = skin_of(t); fast_bounds_of(t, s) }
#[inline]
pub fn fast_bounds_of(t: &mut Target, s: &Skin) -> Rect {
    if t.draw.hull_dirty || t.draw.hull.is_empty() { return aabb_of(t, s) }
    hull_rect(t, None)
}
fn hull_rect(t: &mut Target, slice: Option<f64>) -> Rect {
    let s = skin_of(t);
    transform(place(t), s);
    let m = t.draw.m.map(|x| x as f64);
    let (hx, hy) = (1.0 / s.w / 2.0, 1.0 / s.h / 2.0);
    let pts = t.draw.hull.iter().map(|&(x, y)| {
        let a = (0.5 + -x / s.w - hx) as f32 as f64;
        let b = (y / s.h - 0.5 + hy) as f32 as f64;
        ((a * m[0] + b * m[2] + m[4]) as f32 as f64, (a * m[1] + b * m[3] + m[5]) as f32 as f64)
    });
    let max = if slice.is_some() { pts.clone().fold(f64::NEG_INFINITY, |a, p| a.max(p.1)) } else { 0.0 };
    let mut r = Rect { l: f64::INFINITY, r: f64::NEG_INFINITY, b: f64::INFINITY, t: f64::NEG_INFINITY };
    for p in pts {
        if slice.map_or(false, |s| p.1 <= max - s) { continue }
        r.l = least(p.0, r.l); r.r = most(p.0, r.r); r.b = least(p.1, r.b); r.t = most(p.1, r.t);
    }
    r
}
pub fn exact_bounds(t: &mut Target, bubble: bool) -> Rect {
    if t.draw.hull_dirty || t.draw.hull.is_empty() {
        t.draw.hull.clear();
        let s = skin_of(t);
        if t.visible != 0 && s.w > 0.0 && s.h > 0.0 {
            let it = prepare(t);
            let probe = |x: f64, y: f64| {
                let mut p = [(x / s.w) as f32, (y / s.h) as f32];
                warp_point(&it.e, it.bits, s, &mut p);
                it.touch_local(p, false)
            };
            let w = s.w.ceil() as i32;
            let (mut left, mut right): (Vec<(f64, f64)>, Vec<(f64, f64)>) = (Vec::new(), Vec::new());
            let det = |a: (f64, f64), b: (f64, f64), c: (f64, f64)| (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
            for y in 0..s.h.ceil() as i32 {
                let y = y as f64;
                let Some(x) = (0..w).map(|x| x as f64).find(|&x| probe(x, y)) else { continue };
                while left.len() > 1 && det(left[left.len() - 1], left[left.len() - 2], (x, y)) <= 0.0 { left.pop(); }
                left.push((x, y));
                // 幅が半端なら右端の走査位置も半端になる
                let q = ((0..w).map(|i| s.w - 1.0 - i as f64).take_while(|&x| x >= 0.0).find(|&x| probe(x, y)).unwrap_or(x), y);
                while right.len() > 1 && det(right[right.len() - 1], right[right.len() - 2], q) >= 0.0 { right.pop(); }
                right.push(q);
            }
            left.extend(right.into_iter().rev());
            t.draw.hull = left;
        }
        t.draw.hull_dirty = false;
    }
    if t.draw.hull.is_empty() {
        // 見えない・中身が空: 吹き出しは位置だけ、それ以外は変形後の矩形
        if bubble { return Rect { l: t.x, r: t.x, b: t.y, t: t.y } }
        return aabb(t);
    }
    hull_rect(t, if bubble { Some(8.0) } else { None })
}

// ---- 判定 ----

fn touching_bounds(t: &mut Target) -> Option<Rect> {
    let s = skin_of(t);
    if s.w == 0.0 || s.h == 0.0 { return None }
    s.need(1.0);
    let r = fast_bounds(t).clamp_stage().snap();
    if r.empty() { None } else { Some(r) }
}
pub fn touching_point(t: &mut Target, x: f64, y: f64) -> bool {
    if !fast_bounds(t).snap().hits(&Rect { l: x, r: x, b: y, t: y }) { return false }
    prepare(t).touch(x, y)
}
pub fn touching_sprites(t: &mut Target, others: &[*mut Target]) -> bool {
    if t.visible == 0 { return false }
    let Some(b) = touching_bounds(t) else { return false };
    let me = t as *mut Target;
    let mut area: Option<Rect> = None;
    let mut items = Vec::new();
    for &o in others.iter().rev() {
        let o = unsafe { &mut *o };
        if o as *mut Target == me || o.visible == 0 { continue }
        let it = prepare(o);
        let r = fast_bounds(o).snap();
        if b.hits(&r) { let i = b.and(r); area = Some(area.map_or(i, |a| a.or(i))); items.push(it) }
    }
    let Some(a) = area else { return false };
    let it = prepare(t);
    let mut x = a.l;
    while x <= a.r {
        let mut y = a.b;
        while y <= a.t {
            if it.touch(x, y) && items.iter().any(|o| o.touch(x, y)) { return true }
            y += 1.0;
        }
        x += 1.0;
    }
    false
}
pub fn touching_color(t: &mut Target, c: [u8; 3], mask: Option<[u8; 3]>) -> bool {
    let Some(b) = touching_bounds(t) else { return false };
    let me = t as *mut Target;
    let r = rt();
    let mut items = Vec::new();
    let mut area: Option<Rect> = None;
    let mut add = |rect: Rect, it: Item| { let rect = rect.snap(); if b.hits(&rect) { let i = b.and(rect); area = Some(area.map_or(i, |a| a.or(i))); items.push(it) } };
    for &d in r.draw_order.iter().rev() {
        if d & 1 == 1 { continue }
        let o = unsafe { &mut *(d as *mut Target) };
        if o as *mut Target == me || o.visible == 0 { continue }
        let it = prepare(o);
        add(fast_bounds(o), it);
    }
    if r.flags.pen_used {
        if r.flags.pen_dirty {
            r.pen.flush();
            if r.pen_skin.px == 0 { r.pen_skin.px = alloc((r.pen_skin.iw * r.pen_skin.ih * 4) as u32); r.pen_read = None }
            if r.pen_read != Some(r.pen.version) { unsafe { js_pen_read(r.pen_skin.px) } r.pen_read = Some(r.pen.version) }
            r.flags.pen_dirty = false; r.pen.rest();
        }
        inverse(&mut r.pen_draw, &r.pen_skin);
        add(Rect { l: -r.cfg.hw, r: r.cfg.hw, b: -r.cfg.hh, t: r.cfg.hh }, Item { d: &mut r.pen_draw, s: &mut r.pen_skin, e: [0.0; 7], bits: 0, nearest: true, pre: true });
    }
    let stage = unsafe { &mut *r.stage };
    if stage as *mut Target != me { let it = prepare(stage); add(fast_bounds(stage), it) }
    let matches = |a: [u8; 3], b: [u8; 3]| a[0] & 0xF8 == b[0] & 0xF8 && a[1] & 0xF8 == b[1] & 0xF8 && a[2] & 0xF0 == b[2] & 0xF0;
    let a = if matches(c, [255; 3]) { b } else { match area { Some(a) => a, None => return false } };
    let it = prepare(t);
    let mut y = a.b;
    while y <= a.t {
        let mut x = a.l;
        while x <= a.r {
            let hit = match mask {
                Some(m) => { let q = it.color(x, y, !64); q[3] > 0 && (0..3).all(|i| q[i] & 0xFC == m[i] & 0xFC) }
                None => it.touch(x, y),
            };
            if hit {
                let mut out = [0u8; 3];
                let mut blend = 1.0;
                for o in &items {
                    if blend == 0.0 { break }
                    let q = o.color(x, y, !0);
                    for i in 0..3 { out[i] = u8c(out[i] as f64 + q[i] as f64 * blend) }
                    blend *= 1.0 - q[3] as f64 / 255.0;
                }
                for i in 0..3 { out[i] = u8c(out[i] as f64 + 255.0 * blend) }
                if matches(out, c) { return true }
            }
            x += 1.0;
        }
        y += 1.0;
    }
    false
}

/// フェンス処理
#[inline]
pub fn fence(t: &mut Target, x: f64, y: f64) -> (f64, f64) {
    let e = t.draw.ext;
    let c = &rt().cfg;
    let e2 = (16.0 - c.hw, 16.0 - c.hh);
    if t.draw.ext_ok && x + e[1] > e2.0 && x + e[0] < -e2.0 && y + e[3] > e2.1 && y + e[2] < -e2.1 { return (x, y) }
    fence_slow(t, x, y)
}
fn fence_slow(t: &mut Target, mut x: f64, mut y: f64) -> (f64, f64) {
    let r = aabb(t);
    let (px, py) = (t.draw.pos[0] as f64, t.draw.pos[1] as f64);
    t.draw.ext = [r.l - px, r.r - px, r.b - py, r.t - py];
    t.draw.ext_ok = px.abs() < 1e6 && py.abs() < 1e6;
    let (dx, dy) = (x - px, y - py);
    let inset = ((r.r - r.l).abs().min((r.t - r.b).abs()) / 2.0).floor();
    let (w, h) = (rt().cfg.hw, rt().cfg.hh);
    let sx = w - inset.min(15.0);
    if r.r + dx < -sx { x = (px - (sx + r.r)).ceil() } else if r.l + dx > sx { x = (px + (sx - r.l)).floor() }
    let sy = h - inset.min(15.0);
    if r.t + dy < -sy { y = (py - (sy + r.t)).ceil() } else if r.b + dy > sy { y = (py + (sy - r.b)).floor() }
    (x, y)
}
