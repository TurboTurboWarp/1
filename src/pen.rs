//! ペンへの出力をまとめる。線とスタンプを1本の列に溜め、step の終わりか、ペン画面の画素が要るときに描く。
//! 全消しから始まる列は、いまペン画面に描いてある列をなぞりながら比べ、最後まで同じなら描き直さない (続きが増えただけなら、増えた分だけ描く)。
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

/// 線1本 [x, y, dx, dy, 太さ, 長さ (exact でなければ 0), 色 (8ビットずつの RGB), 不透明度] / スタンプ1個の数の個数
pub const LINE: usize = 8;
pub const STAMP: usize = 24;
/// これだけ溜まったら、step の途中でも描き始める
const CHUNK: usize = 65536 * LINE;
/// 比べるために覚えておく列の上限
const MAX: usize = CHUNK * 4;

#[derive(Default)]
struct Stream { data: Vec<f32>, runs: Vec<(usize, bool)> } // runs: (始まり, スタンプか)
impl Stream {
    fn clear(&mut self) { self.data.clear(); self.runs.clear() }
    /// 始めの n 個だけにする
    fn cut(&mut self, n: usize) { self.data.truncate(n); while self.runs.last().map_or(false, |r| r.0 >= n) { self.runs.pop(); } }
    /// i 番目の区間の終わり
    fn end(&self, i: usize) -> usize { self.runs.get(i + 1).map_or(self.data.len(), |r| r.0) }
    /// from から to までに見えるものがあるか
    fn visible(&self, from: usize, to: usize) -> bool {
        let mut any = false;
        self.each(from, to, |stamp, v| any = any || stamp || !v.chunks_exact(LINE).all(hidden));
        any
    }
    /// from から to までを種類ごとに分けて渡す
    fn each(&self, from: usize, to: usize, mut f: impl FnMut(bool, &[f32])) {
        for (i, &(start, stamp)) in self.runs.iter().enumerate() {
            let (a, b) = (start.max(from), self.end(i).min(to));
            if a < b { f(stamp, &self.data[a..b]) }
        }
    }
    fn draw(&self, from: usize) {
        self.each(from, usize::MAX, |stamp, v| unsafe {
            let p = v.as_ptr() as u32;
            if stamp { js_pen_stamps(p, (v.len() / STAMP) as u32) } else { js_pen_lines(p, (v.len() / LINE) as u32) }
        })
    }
}
/// 画面の外にあるか、透明な線
pub fn hidden(l: &[f32]) -> bool {
    let c = &rt::rt().cfg;
    let m = l[4] * 0.5 + 2.0;
    let out = |a: f32, d: f32, half: f64| { let (b, h) = (a + d, half as f32 + m); a < -h && b < -h || a > h && b > h };
    l[7] == 0.0 || out(l[0], l[2], c.hw) || out(l[1], l[3], c.hh)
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
    /// 次の線を置く場所。end より手前なら、確かめることは何も無くそのまま進める。
    /// 場所が足りない・線を溜めている途中でない・更新要求が降りている・記録中のどれかなら end は 0 で、line_slow を通る。
    /// なぞっている間 (echo) は held の中を指し、end が 0 でも正しい
    at: *mut f32, end: *mut f32,
    /// なぞっている: ここまでの列は、前に描いた held の先頭と同じ絵になる。書かずに、同じかどうかだけを確かめながら進む。
    /// 違うものが来たら、そこから先を上書きする (split)
    echo: bool,
    /// 色を判定に使う作品なので、線の長さも正確に求めて渡す。ほかの作品では 0 にしておき、頂点シェーダーが求める
    pub exact: bool,
    /// なぞっているのが held の何番目の区間か
    run: usize,
    /// 中身の長さは、線を直に書いた分だけ遅れる。使う前に settle を呼ぶ。なぞっている間は使わない
    cur: Stream,
    /// held_ok なら、ペン画面 = 全消し + held
    held: Stream, held_ok: bool,
    /// 1以上なら、ペン画面には held を続けて repeat 回重ねてある (全消しから始まらない列のとき)
    repeat: u32,
    /// もう一度 held を重ねても、ペン画面は変わらない
    calm: bool,
    /// 1つの step で何度も全消しする作品なら 1以上。次の全消しの後に備えて held を残す。/ この step で、控えと違うものを書いた
    spare: u32, spoilt: bool,
    /// 長すぎて、cur は途中からしか残っていない
    cut: bool,
    /// 今の列は全消しから始まる / その全消しをまだ画面に反映していない
    fresh: bool, due: bool,
    /// 全消しから始まる列は、step の終わりではなく画面に出すとき (show) に描く。1度も画面に出ないまま、次の step の全消しで要らなくなることがある
    pub lazy: bool,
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
        Out { at: p, end: p, echo: false, exact: false, run: 0, cur: Stream::default(), held: Stream::default(), held_ok: false, repeat: 0, calm: false, spare: 0, spoilt: false, cut: false, fresh: false, due: false, lazy: false, sent: 0, kind: 0, limit: 0, version: 0, seen: 0, blank: true }
    }
    /// 直に書いた線の分だけ長さを合わせ、次の線からは確かめる道を通らせる
    fn settle(&mut self) {
        if !self.end.is_null() { if !self.echo { let n = self.len(); unsafe { self.cur.data.set_len(n) } } self.end = std::ptr::null_mut() }
    }
    /// 更新要求を降ろしたときに呼ぶ。次の線でまた立てる
    pub fn rest(&mut self) { self.settle() }
    pub fn len(&self) -> usize {
        if self.echo { (self.at as usize - self.held.data.as_ptr() as usize) / 4 }
        else if self.end.is_null() { self.cur.data.len() }
        else { (self.at as usize - self.cur.data.as_ptr() as usize) / 4 }
    }
    /// at 以降に溜めたもの
    pub fn since(&mut self, at: usize, f: impl FnMut(bool, &[f32])) { self.settle(); let n = self.len(); (if self.echo { &self.held } else { &self.cur }).each(at, n, f) }

    /// from から to への線。ペンを使う作品で最も多く通る
    #[inline(always)]
    pub fn line(&mut self, pen: &Pen, from: v128, to: v128) {
        if self.at >= self.end { return self.line_slow(pen, from, to) }
        unsafe {
            let ((a, d), b, p) = (place(pen, from, to), v128_load(pen.ink.as_ptr() as *const v128), self.at as *mut v128);
            if !(self.echo | self.exact) { v128_store(p, a); v128_store(p.add(1), b) }
            // 長さは位置で決まるので、比べるときは要らない
            else if !self.echo { v128_store(p, a); v128_store(p.add(1), i32x4_shuffle::<0, 4, 2, 3>(b, length(d))) }
            else if v128_any_true(v128_or(v128_xor(v128_load(p), a), v128_and(v128_xor(v128_load(p.add(1)), b), i32x4(-1, 0, -1, -1)))) { return self.line_slow(pen, from, to) }
            self.at = self.at.add(LINE)
        }
    }
    /// line のうち、書くか確かめるだけで済むとき。済まなければ、何もせずに false
    #[cfg(feature = "native")]
    #[inline(always)]
    pub fn quick(&mut self, pen: &Pen, from: v128, to: v128) -> bool {
        if self.at >= self.end { return false }
        unsafe {
            let ((a, _), b, p) = (place(pen, from, to), v128_load(pen.ink.as_ptr() as *const v128), self.at as *mut v128);
            if self.echo | self.exact { return self.same(a, b) }
            v128_store(p, a); v128_store(p.add(1), b);
            self.at = self.at.add(LINE)
        }
        true
    }
    /// なぞっている列の次が、同じ線か。同じなら進める
    #[cfg(feature = "native")]
    #[inline(never)]
    unsafe fn same(&mut self, a: v128, b: v128) -> bool {
        let p = self.at as *const v128;
        let ok = self.echo && !v128_any_true(v128_or(v128_xor(v128_load(p), a), v128_and(v128_xor(v128_load(p.add(1)), b), i32x4(-1, 0, -1, -1))));
        if ok { self.at = self.at.add(LINE) }
        ok
    }
    #[inline(never)]
    fn line_slow(&mut self, pen: &Pen, from: v128, to: v128) {
        self.settle();
        let r = rt::rt();
        r.flags = Flags::ALL;
        if r.trace {
            for v in [from, to] { rt::hash_f(f64x2_extract_lane::<0>(v)); rt::hash_f(f64x2_extract_lane::<1>(v)) }
            rt::hash_f(pen.size);
            for v in pen.rgba() { rt::hash_f(v) }
        }
        let mut l = [0.0; LINE];
        let (a, d) = unsafe { place(pen, from, to) };
        unsafe { v128_store(l.as_mut_ptr() as *mut v128, a) }
        l[4..].copy_from_slice(&pen.ink);
        if self.exact { l[5] = f32x4_extract_lane::<0>(length(d)) }
        self.push(1, &l);
        if r.trace { return }
        // 次の線からは速い道を通れるか。more で空になっていたら、次の線も begin から
        if self.echo { if let Some(&(_, false)) = self.held.runs.get(self.run) { self.end = unsafe { self.held.data.as_mut_ptr().add(self.held.end(self.run)) } } }
        else if self.kind == 1 { unsafe {
            let p = self.cur.data.as_mut_ptr();
            self.at = p.add(self.cur.data.len()); self.end = p.add(self.limit);
        } }
    }
    pub fn stamp(&mut self, l: [v128; STAMP / 4]) {
        self.settle();
        // 書く先と比べる先は、どちらも v128 のまま扱う (f32 で書いてすぐ v128 で読むと待たされる。逆も同じ)
        if self.echo {
            let n = self.len();
            if self.held.end(self.run) <= n { self.run += 1 }
            if n + STAMP <= self.held.data.len() && self.held.runs[self.run].1 {
                let p = self.at as *const v128;
                let x = |i: usize| unsafe { v128_xor(v128_load(p.add(i)), l[i]) };
                if !v128_any_true(v128_or(v128_or(v128_or(x(0), x(1)), v128_or(x(2), x(3))), v128_or(x(4), x(5)))) { self.at = unsafe { self.at.add(STAMP) }; return }
            }
            if self.trace(true, unsafe { &*(&l as *const _ as *const [f32; STAMP]) }) { return }
        }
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
    /// 線・スタンプ1個
    #[inline(always)]
    fn push(&mut self, kind: u8, l: &[f32]) {
        if self.echo && self.trace(kind == 2, l) { return }
        if self.kind != kind { self.begin(kind) }
        let d = &mut self.cur.data;
        let n = d.len() + l.len();
        unsafe { std::ptr::copy_nonoverlapping(l.as_ptr(), d.as_mut_ptr().add(n - l.len()), l.len()); d.set_len(n) }
        if n >= self.limit { self.more() }
    }
    /// なぞっているときに l が来た。まだ同じ絵なら進めて true。違ってきたら、なぞるのをやめて false。
    /// 見えない線は、増えても減っても変わっても同じとみなす
    fn trace(&mut self, stamp: bool, l: &[f32]) -> bool {
        let faint = !stamp && hidden(l);
        // 再利用の記録中は、出てきたとおりの列を残す
        let exact = memo::recording();
        loop {
            let n = self.len();
            if n == self.held.data.len() {
                if faint && !exact { return true }
                self.split();
                // 前の分はもう描いてある
                if self.fresh { self.due = false; self.sent = n }
                return false
            }
            while self.held.end(self.run) <= n { self.run += 1 }
            let kind = self.held.runs[self.run].1;
            let old = &mut self.held.data[n..n + if kind { STAMP } else { LINE }];
            if kind == stamp && old.iter().zip(l).enumerate().all(|(i, (a, b))| a.to_bits() == b.to_bits() || !stamp && i == 5) { self.at = unsafe { self.at.add(l.len()) }; return true }
            let gone = !kind && hidden(old);
            if faint && gone { old.copy_from_slice(l); self.at = unsafe { self.at.add(LINE) }; return true }
            if exact || !faint && !gone { self.split(); return false }
            if faint { return true }
            self.at = unsafe { self.at.add(LINE) }
        }
    }
    /// なぞるのをやめ、ここまでを cur にする。前の列の残りは捨てる
    fn split(&mut self) {
        let n = self.len();
        self.echo = false; self.end = std::ptr::null_mut();
        if self.fresh { self.spoilt = true }
        if self.fresh && self.spare > 0 {
            self.cur.clear();
            self.cur.data.extend_from_slice(&self.held.data[..n]);
            self.cur.runs.extend(self.held.runs.iter().filter(|r| r.0 < n));
        } else {
            std::mem::swap(&mut self.cur, &mut self.held);
            self.cur.cut(n);
            self.held_ok = false; self.repeat = 0; self.calm = false;
        }
        // cur の続きから書けるようにする
        let d = &self.cur.data;
        self.limit = d.capacity().saturating_sub(STAMP).min((n / CHUNK + 1) * CHUNK);
        if self.limit < n { self.grow(n + CHUNK / 16) }
        self.kind = self.cur.runs.last().map_or(0, |r| 1 + r.1 as u8);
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
        self.flush();
        if n + CHUNK <= MAX { return self.grow(n + CHUNK) }
        if memo::recording() { memo::log_pen(self, true) }
        self.cur.clear();
        self.reset();
        self.cut = true;
    }
    /// 線・スタンプの列をまとめて足す
    pub fn extend(&mut self, stamp: bool, v: &[f32]) {
        self.settle();
        let (kind, unit) = (1 + stamp as u8, if stamp { STAMP } else { LINE });
        let mut v = v;
        while self.echo && !v.is_empty() {
            let n = self.len();
            while self.run < self.held.runs.len() && self.held.end(self.run) <= n { self.run += 1 }
            if self.held.runs.get(self.run).map_or(false, |r| r.1 == stamp) {
                let k = equal(&self.held.data[n..self.held.end(self.run)], v) / unit * unit;
                self.at = unsafe { self.at.add(k) };
                v = &v[k..];
            }
            if !v.is_empty() && self.trace(stamp, &v[..unit]) { v = &v[unit..] }
        }
        for c in v.chunks(unit * 4096) {
            if self.kind != kind { self.begin(kind) }
            // 場所は STAMP 個しか余らせていないので、足りなければ先に広げる
            let n = self.cur.data.len() + c.len();
            if n > self.limit { self.cur.data.reserve(c.len() + STAMP) }
            self.cur.data.extend_from_slice(c);
            if n >= self.limit { self.more() }
        }
    }
    fn reset(&mut self) {
        self.sent = 0; self.kind = 0; self.fresh = false; self.due = false; self.echo = false;
        self.end = std::ptr::null_mut();
        self.limit = self.cur.data.capacity().saturating_sub(STAMP).min(CHUNK);
    }
    /// held を先頭からなぞり始める
    fn follow(&mut self) { self.echo = true; self.run = 0; self.at = self.held.data.as_mut_ptr() }
    /// 全消し。再利用の記録中なら、先に memo::log_clear を呼ぶこと
    pub fn clear(&mut self) {
        self.settle();
        if self.spoilt { self.spare = 60; self.spoilt = false }
        self.cur.clear(); self.reset();
        self.cut = false; self.fresh = true; self.due = true;
        if self.held_ok { self.follow() }
    }
    /// 溜まっている分を描く
    pub fn flush(&mut self) {
        self.settle();
        if self.echo {
            let n = self.len();
            // 今のペン画面が、ちょうどここまでの絵になっているか
            if if self.fresh { !self.held.visible(n, usize::MAX) } else { !self.held.visible(0, n) } { return }
            self.split();
        }
        if self.due { self.due = false; self.touched(); self.blank = true; unsafe { js_pen_clear() } }
        let n = self.cur.data.len();
        if self.cur.visible(self.sent, n) { self.touched(); self.cur.draw(self.sent) }
        self.sent = n;
    }
    /// step の終わり
    pub fn finish(&mut self) {
        // まだ画面に出さない。次の step が続きを足すなら、合わせて1つの列になる
        if self.lazy && self.fresh { return self.settle() }
        self.close()
    }
    /// 画面に出す前と、ペン画面の画素を外から読む前に呼ぶ
    pub fn show(&mut self) { if self.fresh { self.close() } }
    fn close(&mut self) {
        self.settle();
        let (k, n) = (self.repeat, self.len());
        if self.echo && !self.fresh && (n == 0 || !self.held.visible(n, usize::MAX)) {
            if n > 0 {
                let r = if self.calm { 1 } else { unsafe { js_pen_again(k) } };
                if r != 1 { self.changed(); self.held.draw(0) }
                if r == 2 { unsafe { js_pen_settle() } }
                self.repeat = k + 1; self.calm = r == 1;
            }
        } else {
            self.flush();
            // なぞり終えたなら、控えはそのまま使える
            if !self.echo && !self.cut && (self.fresh || self.version != self.seen) {
                std::mem::swap(&mut self.cur, &mut self.held);
                self.held_ok = self.fresh; self.repeat = !self.fresh as u32; self.calm = false;
            }
        }
        self.cur.clear();
        self.reset();
        self.cut = false; self.spoilt = false; self.spare = self.spare.saturating_sub(1);
        self.seen = self.version;
        if self.repeat > 0 { self.follow() }
    }
    fn changed(&mut self) { self.version += 1; self.blank = false }
    /// ペン画面が、描いた列とは違うものになった
    pub fn touched(&mut self) {
        if self.echo { self.settle(); self.split() }
        self.held_ok = false; self.repeat = 0; self.calm = false; self.changed()
    }
}
/// 線の位置 [x, y, dx, dy] と、f64 の dx, dy
#[inline(always)]
unsafe fn place(pen: &Pen, from: v128, to: v128) -> (v128, v128) {
    let k = v128_load64_splat(&pen.edge as *const f64 as *const u64);
    let (p, q) = (f64x2_add(from, k), f64x2_add(to, k));
    let d = f64x2_sub(q, p);
    (i64x2_shuffle::<0, 2>(f32x4_demote_f64x2_zero(p), f32x4_demote_f64x2_zero(d)), d)
}
/// 線の長さ (f32)。GPU の sqrt は最下位ビットがずれて、縁の画素が ±1 階調変わることがある
#[inline(always)]
fn length(d: v128) -> v128 {
    let e = f64x2_mul(d, d);
    f32x4_demote_f64x2_zero(f64x2_sqrt(f64x2_add(e, i64x2_shuffle::<1, 0>(e, e))))
}
