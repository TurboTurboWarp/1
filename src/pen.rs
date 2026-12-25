//! ペンへの出力をまとめる。線とスタンプを1本の列に溜め、step の終わりか、ペン画面の画素が要るときに描く。
//! 全消しから始まる列が、いまペン画面に描いてある列と同じなら描き直さない (続きが増えただけなら、増えた分だけ描く)。
//! 画面の外や透明の線は、違っていても絵は同じなので数えない。
//! 全消しせずに毎回同じ列を重ねるときは、重ねても絵が変わらなくなったのを描く側が確かめたら、描くのをやめる。
use crate::memo;
use crate::rt::{self, Flags, Pen};
use std::arch::wasm32::*;

#[link(wasm_import_module = "env")]
extern "C" {
    fn js_pen_lines(ptr: u32, n: u32);
    fn js_pen_clear();
    /// 描画リストと同じ形式の20個の数に、描く範囲 (左 右 下 上) を足した STAMP 個ずつ
    fn js_pen_stamps(items: u32, n: u32);
    /// 全消しせずに同じ列を重ねるのが k 回目。1: もう重ねても絵は変わらない, 2: 重ねた後に js_pen_settle を呼ぶ, 0: 普通に描く
    fn js_pen_again(k: u32) -> u32;
    fn js_pen_settle();
}

/// 線1本 [r, g, b, a, x, y, dx, dy, 太さ, 長さ] / スタンプ1個の数の個数
pub const LINE: usize = 10;
pub const STAMP: usize = 24;
/// これだけ溜まったら、step の途中でも描き始める
const CHUNK: usize = 65536 * LINE;
/// 比べるために覚えておく列の上限
const MAX: usize = CHUNK * 4;

#[derive(Default)]
struct Stream { data: Vec<f32>, runs: Vec<(usize, bool)> } // runs: (始まり, スタンプか)
impl Stream {
    fn clear(&mut self) { self.data.clear(); self.runs.clear() }
    fn starts_with(&self, o: &Stream) -> bool {
        self.data.len() >= o.data.len() && self.runs.len() >= o.runs.len() && self.runs[..o.runs.len()] == o.runs[..] && equal(&self.data, &o.data) == o.data.len()
    }
    /// i 番目の区間の終わり
    fn end(&self, i: usize) -> usize { self.runs.get(i + 1).map_or(self.data.len(), |r| r.0) }
    /// この列をどこまで描けば o を全部描いたのと同じ絵になるか。見えない線は、増えても減っても変わっても同じとみなす
    fn covers(&self, o: &Stream) -> Option<usize> {
        let (mut i, mut j, mut a, mut b) = (0, 0, 0, 0);
        loop {
            while a < self.runs.len() && i == self.end(a) { a += 1 }
            while b < o.runs.len() && j == o.end(b) { b += 1 }
            if b == o.runs.len() { return Some(i) }
            let (p, q) = (self.runs.get(a).map(|r| r.1), o.runs[b].1);
            if p == Some(q) {
                let n = equal(&self.data[i..self.end(a)], &o.data[j..o.end(b)]);
                let n = n - n % if q { STAMP } else { LINE };
                i += n; j += n;
                if n > 0 { continue }
            }
            // ここで違っている。どちらかが見えない線なら飛ばす
            let (u, v) = (p == Some(false) && hidden(&self.data[i..]), !q && hidden(&o.data[j..]));
            if !u && !v { return None }
            if u { i += LINE }
            if v { j += LINE }
        }
    }
    /// at 以降に見えるものがあるか
    fn visible(&self, at: usize) -> bool {
        let mut any = false;
        self.each(at, |stamp, v| any = any || stamp || !v.chunks_exact(LINE).all(hidden));
        any
    }
    /// at 以降を種類ごとに分けて渡す
    fn each(&self, at: usize, mut f: impl FnMut(bool, &[f32])) {
        for (i, &(from, stamp)) in self.runs.iter().enumerate() {
            let (a, b) = (from.max(at), self.runs.get(i + 1).map_or(self.data.len(), |r| r.0));
            if a < b { f(stamp, &self.data[a..b]) }
        }
    }
}
/// 画面の外にあるか、透明な線
fn hidden(l: &[f32]) -> bool {
    let c = &rt::rt().cfg;
    let m = l[8] * 0.5 + 2.0;
    let out = |a: f32, d: f32, half: f64| { let (b, h) = (a + d, half as f32 + m); a < -h && b < -h || a > h && b > h };
    l[3] == 0.0 || out(l[4], l[6], c.hw) || out(l[5], l[7], c.hh)
}
/// 先頭から何個がビット単位で同じか
fn equal(a: &[f32], b: &[f32]) -> usize {
    let (n, p, q) = (a.len().min(b.len()), a.as_ptr() as *const v128, b.as_ptr() as *const v128);
    let mut i = 0;
    while i + 16 <= n {
        let k = i / 4;
        let x = |j: usize| unsafe { v128_xor(v128_load(p.add(k + j)), v128_load(q.add(k + j))) };
        if v128_any_true(v128_or(v128_or(x(0), x(1)), v128_or(x(2), x(3)))) { break }
        i += 16;
    }
    while i < n && a[i].to_bits() == b[i].to_bits() { i += 1 }
    i
}

pub struct Out {
    /// 次の線を書く場所。end より手前なら、確かめることは何も無くそのまま書ける。
    /// 場所が足りない・線を溜めている途中でない・更新要求が降りている・記録中のどれかなら end は 0 で、add_slow を通る
    at: *mut f32, end: *mut f32,
    /// 中身の長さは、線を直に書いた分だけ遅れる。使う前に settle を呼ぶ
    cur: Stream,
    /// held_ok なら、ペン画面 = 全消し + held
    held: Stream, held_ok: bool,
    /// 1以上なら、ペン画面には held を続けて repeat 回重ねてある (全消しから始まらない列のとき)
    repeat: u32,
    /// もう一度 held を重ねても、ペン画面は変わらない
    calm: bool,
    /// 控え (held) を取るかの見込み。2つの列を交互に使うと、キャッシュから溢れて書くのが遅くなる。
    /// miss: 全消しから始まる列が、続けて何回控えと違ったか / head: 重ねる列の長さと始めの数本
    miss: u32, head: (usize, [u32; LINE * 8]),
    /// 長すぎて、cur は途中からしか残っていない
    cut: bool,
    /// cur は全消しから始まる / その全消しをまだ画面に反映していない
    fresh: bool, due: bool,
    /// cur のうち描き終えたところ
    sent: usize,
    /// 続けて溜めている種類 (0 無し, 1 線, 2 スタンプ)
    kind: u8,
    /// ここまで溜まったら more を呼ぶ。cur には常に limit + STAMP 個の場所がある
    limit: usize,
    /// ペン画面の画素が変わるたびに増える。seen: 前の step の終わりの値
    pub version: u32, seen: u32,
    /// ペン画面に何も描いてない
    pub blank: bool,
}
impl Out {
    pub fn new() -> Self {
        let p = std::ptr::null_mut();
        Out { at: p, end: p, cur: Stream::default(), held: Stream::default(), held_ok: false, repeat: 0, calm: false, miss: 0, head: (0, [0; LINE * 8]), cut: false, fresh: false, due: false, sent: 0, kind: 0, limit: 0, version: 0, seen: 0, blank: true }
    }
    /// 直に書いた線の分だけ長さを合わせ、次の線からは確かめる道を通らせる
    fn settle(&mut self) {
        if !self.end.is_null() { let n = self.len(); unsafe { self.cur.data.set_len(n) } self.end = std::ptr::null_mut() }
    }
    /// 更新要求を降ろしたときに呼ぶ。次の線でまた立てる
    pub fn rest(&mut self) { self.settle() }
    /// from から to への線。ペンを使う作品で最も多く通る
    #[inline(always)]
    pub fn line(&mut self, pen: &Pen, from: v128, to: v128) {
        if self.at >= self.end { return self.line_slow(pen, from, to) }
        unsafe { put(self.at, pen, from, to); self.at = self.at.add(LINE) }
    }
    #[inline(never)]
    fn line_slow(&mut self, pen: &Pen, from: v128, to: v128) {
        self.settle();
        let r = rt::rt();
        r.flags = Flags::ALL;
        if r.trace {
            for v in [from, to] { rt::hash_f(f64x2_extract_lane::<0>(v)); rt::hash_f(f64x2_extract_lane::<1>(v)) }
            for v in [pen.size, pen.c4[0], pen.c4[1], pen.c4[2], pen.c4[3]] { rt::hash_f(v) }
        }
        if self.kind != 1 { self.begin(1) }
        let mut l = [0.0; LINE];
        unsafe { put(l.as_mut_ptr(), pen, from, to) }
        self.push(&l);
        // more で空になっていたら、次の線も begin から
        if self.kind == 1 && !r.trace { unsafe {
            let p = self.cur.data.as_mut_ptr();
            self.at = p.add(self.cur.data.len()); self.end = p.add(self.limit);
        } }
    }
    pub fn stamp(&mut self, l: [v128; STAMP / 4]) { 
        self.settle();
        if self.kind != 2 { self.begin(2) }
        let d = &mut self.cur.data;
        let n = d.len() + STAMP;
        unsafe {
            let p = d.as_mut_ptr().add(n - STAMP) as *mut v128;
            for i in 0..STAMP / 4 { v128_store(p.add(i), l[i]) }
            d.set_len(n);
        }
        if n >= self.limit { self.more() }
    }
    #[inline(always)]
    fn push(&mut self, l: &[f32]) {
        let d = &mut self.cur.data;
        let n = d.len() + l.len();
        unsafe { std::ptr::copy_nonoverlapping(l.as_ptr(), d.as_mut_ptr().add(n - l.len()), l.len()); d.set_len(n) }
        if n >= self.limit { self.more() }
    }
    #[inline(never)]
    fn begin(&mut self, kind: u8) {
        self.cur.runs.push((self.cur.data.len(), kind == 2));
        self.kind = kind;
        if self.limit == 0 { self.grow(CHUNK / 16) }
    }
    fn grow(&mut self, limit: usize) { self.limit = limit; let d = &mut self.cur.data; d.reserve_exact((limit + STAMP).saturating_sub(d.len())) }
    #[inline(never)]
    fn more(&mut self) {
        let n = self.cur.data.len();
        if n < CHUNK { return self.grow((n * 4).min(CHUNK)) }
        // いま描いてある絵と同じ途中なら、最後まで待つ
        if !((self.due && self.held_ok || self.calm && !self.fresh && !self.cut) && self.held.starts_with(&self.cur)) { self.flush() }
        if n + CHUNK <= MAX { return self.grow(n + CHUNK) }
        self.flush();
        if memo::recording() { memo::log_pen(self, true) }
        self.empty();
        self.cut = true;
    }
    /// 線・スタンプの列をまとめて足す
    pub fn extend(&mut self, stamp: bool, v: &[f32]) {
        self.settle();
        for c in v.chunks(if stamp { STAMP } else { LINE } * 4096) {
            let kind = 1 + stamp as u8;
            if self.kind != kind { self.begin(kind) }
            // 場所は STAMP 個しか余らせていないので、足りなければ先に広げる
            let need = self.cur.data.len() + c.len();
            if need > self.limit { self.cur.data.reserve(c.len() + STAMP) }
            self.push(c);
        }
    }
    fn empty(&mut self) {
        self.cur.clear();
        self.sent = 0; self.kind = 0; self.fresh = false; self.due = false;
        self.limit = self.cur.data.capacity().saturating_sub(STAMP).min(CHUNK);
    }
    /// 全消し。再利用の記録中なら、先に memo::log_clear を呼ぶこと
    pub fn clear(&mut self) { self.settle(); self.empty(); self.cut = false; self.fresh = true; self.due = true }
    /// 溜まっている分を描く
    pub fn flush(&mut self) {
        self.settle();
        if self.due {
            self.due = false;
            let n = if self.held_ok { self.cur.covers(&self.held) } else { None };
            self.miss = if n.is_some() { 0 } else { self.miss.wrapping_add(1) };
            if let Some(n) = n { self.sent = n }
            else { self.touched(); self.blank = true; unsafe { js_pen_clear() } }
        }
        if !self.cur.visible(self.sent) { self.sent = self.cur.data.len(); return }
        self.touched();
        self.cur.each(self.sent, |stamp, v| unsafe {
            let p = v.as_ptr() as u32;
            if stamp { js_pen_stamps(p, (v.len() / STAMP) as u32) } else { js_pen_lines(p, (v.len() / LINE) as u32) }
        });
        self.sent = self.cur.data.len();
    }
    /// step の終わり
    pub fn finish(&mut self) {
        self.settle();
        let k = self.repeat;
        if k > 0 && !self.fresh && !self.cut && !self.cur.data.is_empty() && self.cur.data.len() == self.held.data.len() && self.cur.starts_with(&self.held) {
            let r = if self.calm { 1 } else { unsafe { js_pen_again(k) } };
            if r != 1 { self.flush() }
            if r == 2 { unsafe { js_pen_settle() } }
            self.repeat = k + 1; self.calm = r == 1;
        } else {
            self.flush();
            if self.fresh {
                // 違い続けているなら、ときどき確かめるだけにする
                self.held_ok = self.miss < 4 || self.miss % 8 == 0;
                if self.held_ok { std::mem::swap(&mut self.cur, &mut self.held) }
            } else if !self.cut && self.version != self.seen {
                let d = &self.cur.data;
                let mut head = (d.len(), [0; LINE * 8]);
                for (a, b) in head.1.iter_mut().zip(d) { *a = b.to_bits() }
                if head == self.head { std::mem::swap(&mut self.cur, &mut self.held); self.repeat = 1 } else { self.head = head }
            }
        }
        self.empty();
        self.cut = false;
        self.seen = self.version;
    }
    /// ペン画面が、描いた列とは違うものになった
    pub fn touched(&mut self) { self.held_ok = false; self.repeat = 0; self.calm = false; self.version += 1; self.blank = false }
    pub fn len(&self) -> usize { if self.end.is_null() { self.cur.data.len() } else { (self.at as usize - self.cur.data.as_ptr() as usize) / 4 } }
    pub fn since(&mut self, at: usize, f: impl FnMut(bool, &[f32])) { self.settle(); self.cur.each(at, f) }
}
#[inline(always)]
unsafe fn put(at: *mut f32, pen: &Pen, from: v128, to: v128) {
    let k = v128_load64_splat(&pen.edge as *const f64 as *const u64);
    let (p, q) = (f64x2_add(from, k), f64x2_add(to, k));
    let d = f64x2_sub(q, p);
    let e = f64x2_mul(d, d);
    let len = f64x2_sqrt(f64x2_add(e, i64x2_shuffle::<1, 0>(e, e)));
    let at = at as *mut v128;
    v128_store(at, v128_load(pen.rgba.as_ptr() as *const v128));
    v128_store(at.add(1), i64x2_shuffle::<0, 2>(f32x4_demote_f64x2_zero(p), f32x4_demote_f64x2_zero(d)));
    v128_store64_lane::<0>(f32x4_demote_f64x2_zero(v128_load64_lane::<0>(len, &pen.size as *const f64 as *const u64)), at.add(2) as *mut u64);
}
