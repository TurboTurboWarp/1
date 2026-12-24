//! 手続きの結果の再利用。
//! 3Dエンジンの描画のような重い手続きは、視点も物も動いていなければ毎フレーム全く同じ計算をしている。
//! 手続きが読む変数・リスト・引数・スプライトの状態が前回とビット単位で同じなら、本体を実行する代わりに
//! 前回の結果 (書いた変数・リスト・状態・ペンの命令列) を書き戻す。
//! 対象は、することが全て把握できる手続きだけ。乱数・時計・当たり判定・他のスクリプトの起動などを含むものは対象にしない。
use crate::ir::{Args, Block, Ir, E, S};
use crate::list::List;
use crate::rt::{self, Pen, Target};
use crate::value::*;

// ---- 解析 (コンパイル時) ----

#[derive(Clone, Default)]
struct Set(Vec<u64>);
impl Set {
    fn put(&mut self, i: u32) { self.0[i as usize / 64] |= 1 << (i % 64) }
    fn has(&self, i: u32) -> bool { self.0[i as usize / 64] >> (i % 64) & 1 == 1 }
    fn or(&mut self, o: &Set) { for (a, b) in self.0.iter_mut().zip(&o.0) { *a |= b } }
    fn and(&mut self, o: &Set) { for (a, b) in self.0.iter_mut().zip(&o.0) { *a &= b } }
}
/// 手続きのすること。read: 自分で書く前に読むもの, write: 書き得るもの, def: 終わりまでに必ず書くもの
#[derive(Clone)]
struct Does { read: Set, write: Set, def: Set, ok: bool, attr: bool, input: bool, work: bool, others: Vec<u32> }

struct An<'a, 'b> { ir: &'b Ir<'a>, words: usize, done: Vec<Option<Does>>, open: Vec<bool> }
struct Cur { d: Does, def: Set, exit: Option<Set> }

impl An<'_, '_> {
    fn empty(&self) -> Set { Set(vec![0; self.words]) }
    fn does(&mut self, f: u32) -> Does {
        if let Some(d) = &self.done[f as usize] { return d.clone() }
        let d = Does { read: self.empty(), write: self.empty(), def: self.empty(), ok: true, attr: false, input: false, work: false, others: Vec::new() };
        // 再帰する手続きは扱わない
        if self.open[f as usize] { return Does { ok: false, ..d } }
        self.open[f as usize] = true;
        let mut c = Cur { d, def: self.empty(), exit: None };
        self.block(&mut c, self.ir.funcs[f as usize].body);
        if let Some(e) = &c.exit { c.def.and(e) }
        c.d.def = c.def;
        self.done[f as usize] = Some(c.d.clone());
        self.open[f as usize] = false;
        c.d
    }
    fn read(&self, c: &mut Cur, v: u32) { if !c.def.has(v) { c.d.read.put(v) } }
    fn call(&mut self, c: &mut Cur, p: u32) {
        let d = self.does(p);
        for i in 0..self.words { c.d.read.0[i] |= d.read.0[i] & !c.def.0[i] }
        c.d.write.or(&d.write);
        c.def.or(&d.def);
        c.d.ok &= d.ok; c.d.attr |= d.attr; c.d.input |= d.input; c.d.work |= d.work;
        for t in d.others { if !c.d.others.contains(&t) { c.d.others.push(t) } }
    }
    fn args(&mut self, c: &mut Cur, a: Args) { for i in a.0..a.0 + a.1 { self.ex(c, self.ir.args[i as usize]) } }
    fn ex(&mut self, c: &mut Cur, e: u32) {
        match self.ir.ex[e as usize] {
            E::Const(_) | E::Param(_) => {}
            E::Var(v) | E::OfVar(v) | E::ListLen(v) | E::ListText(v) => self.read(c, v),
            E::ListGet(l, x) | E::ListHas(l, x) | E::ListFind(l, x) => { self.read(c, l); self.ex(c, x) }
            E::Bin(_, x, y) => { self.ex(c, x); self.ex(c, y) }
            E::Un(_, x) => self.ex(c, x),
            E::Attr(_) => c.d.attr = true,
            E::OfAttr(t, _) => if !c.d.others.contains(&t) { c.d.others.push(t) },
            E::Rt(r, a) => {
                if is!(r, "mouse_x" | "mouse_y" | "mouse_down" | "key_down") { c.d.input = true }
                else if is!(r, "costume_name") { c.d.attr = true }
                else if !is!(r, "join" | "letter" | "length" | "letter2" | "contains" | "eq_s") { c.d.ok = false }
                self.args(c, a)
            }
            E::Call(..) => c.d.ok = false,
        }
    }
    fn block(&mut self, c: &mut Cur, b: Block) {
        for i in b.a..b.a + b.n {
            if !c.d.ok { return }
            let s = self.ir.st[i as usize];
            let mut body = |me: &mut Self, c: &mut Cur, b: Block| { let d = c.def.clone(); me.block(c, b); c.def = d; c.d.work = true };
            match s {
                S::Set(v, e) => { self.ex(c, e); c.d.write.put(v); c.def.put(v); if self.ir.vars[v as usize].cloud { c.d.ok = false } }
                S::Clear(l) => { c.d.write.put(l); c.def.put(l) }
                S::Add(l, e) | S::Del(l, e) => { self.ex(c, e); self.read(c, l); c.d.write.put(l) }
                S::Ins(l, x, e) | S::Rep(l, x, e) => { self.ex(c, x); self.ex(c, e); self.read(c, l); c.d.write.put(l) }
                S::If(e, x, y) => {
                    self.ex(c, e);
                    let d = c.def.clone();
                    self.block(c, x);
                    let a = std::mem::replace(&mut c.def, d);
                    self.block(c, y);
                    c.def.and(&a);
                }
                S::Repeat(e, b) => { self.ex(c, e); body(self, c, b) }
                S::While(e, b, stuck) => { if stuck { c.d.ok = false } self.ex(c, e); body(self, c, b) }
                S::ForEach(v, e, b) => { self.ex(c, e); c.d.write.put(v); body(self, c, b) }
                S::Call(p, a) => { self.args(c, a); if self.ir.funcs[p as usize].yields { c.d.ok = false } else { self.call(c, p) } }
                S::Return(None) => {
                    match &mut c.exit { Some(e) => e.and(&c.def), None => c.exit = Some(c.def.clone()) }
                    c.def.0.fill(!0); // この先は実行されない
                }
                S::Rt(r, a) => {
                    c.d.attr = true;
                    c.d.ok &= is!(r, "set_visible" | "next_costume" | "set_costume" | "set_size" | "set_size_raw" | "set_effect" | "clear_effects" | "move" | "goto" | "goto_raw" | "set_dir" | "rotation_style"
                        | "pen_clear" | "pen_stamp" | "pen_down" | "pen_up" | "pen_color" | "pen_size" | "pen_size_by" | "pen_param" | "pen_legacy");
                    self.args(c, a)
                }
                _ => c.d.ok = false,
            }
        }
    }
}

/// 再利用を試みる手続き (番号は MEMOS の添字)。返り値: 手続きごとの番号と、その呼び出しを見張る関数か
pub fn choose(ir: &Ir, has_random: bool, targets: &[u32]) -> (Vec<Option<u32>>, Vec<bool>) {
    let nf = ir.funcs.len();
    let (mut memo, mut outer) = (vec![None; nf], vec![false; nf]);
    unsafe { MEMOS = Vec::new() }
    if ir.has_return || has_random { return (memo, outer) }
    let mut an = An { ir, words: ir.vars.len() / 64 + 1, done: vec![None; nf], open: vec![false; nf] };
    // 中断するスクリプトから、非中断のループを通らずに届く手続きを探す。ループの中では呼び出しが多すぎて見張る方が重い
    fn calls(ir: &Ir, b: Block, coro: bool, out: &mut Vec<u32>) {
        for i in b.a..b.a + b.n {
            match ir.st[i as usize] {
                S::Call(p, _) => out.push(p),
                S::If(_, x, y) => { calls(ir, x, coro, out); calls(ir, y, coro, out) }
                S::Repeat(_, x) | S::While(_, x, _) | S::ForEach(_, _, x) if coro => calls(ir, x, coro, out),
                _ => {}
            }
        }
    }
    let mut todo: Vec<u32> = (0..nf as u32).filter(|&f| ir.funcs[f as usize].yields || !ir.funcs[f as usize].proc).collect();
    for &f in &todo { outer[f as usize] = true }
    let mut lists_written = an.empty();
    for s in &ir.st { if let S::Add(l, _) | S::Del(l, _) | S::Clear(l) | S::Ins(l, ..) | S::Rep(l, ..) = *s { lists_written.put(l) } }
    while let Some(f) = todo.pop() {
        let mut cs = Vec::new();
        let fun = &ir.funcs[f as usize];
        calls(ir, fun.body, fun.yields && !fun.warp, &mut cs);
        for p in cs {
            let q = &ir.funcs[p as usize];
            if outer[p as usize] || q.yields { continue }
            outer[p as usize] = true;
            todo.push(p);
            if q.retires || q.nparams > 32 || ir.targets[q.target as usize].cloneable { continue }
            let d = an.does(p);
            if !d.ok || !d.work { continue }
            let word = |v: u32| { let x = &ir.vars[v as usize]; Cell { at: targets[x.target as usize] + x.off, list: x.list, text: x.ty & crate::ir::STR != 0 } };
            let vars = || 0..ir.vars.len() as u32;
            // 必ず書くとは限らないものは、書かれなかったときの値も結果の一部になる
            let mut key: Vec<Cell> = vars().filter(|&v| (d.read.has(v) || d.write.has(v) && !d.def.has(v)) && (!ir.vars[v as usize].list || lists_written.has(v))).map(word).collect();
            key.sort_by_key(|c| c.list);
            let out = vars().filter(|&v| d.write.has(v)).map(word).collect();
            memo[p as usize] = Some(unsafe { (*(&raw const MEMOS)).len() as u32 });
            unsafe { (*(&raw mut MEMOS)).push(Memo {
                target: targets[q.target as usize], nparams: q.nparams as usize, key, out, attr: d.attr, input: d.input,
                others: d.others.iter().map(|&t| targets[t as usize]).collect(),
                rec: None, skip: 0, back: 1, on: false, hits: 0,
            }) }
        }
    }
    (memo, outer)
}

// ---- 実行時 ----

#[derive(Clone, Copy)]
struct Cell { at: u32, list: bool, text: bool }
/// 変数やリストの控え。words に全てつなげて置く
#[derive(Default)]
struct Shot { words: Vec<V>, lens: Vec<u32> }
#[derive(Clone)]
struct Attrs { n: [u64; 5], costume: i32, visible: u32, style: u8, effects: [u64; 7], pen: Pen }
/// ペンへの出力。線・スタンプの数値列か、全消し
pub enum Out { Lines(Vec<f32>), Stamps(Vec<f32>), Clear }
struct Rec {
    args: Vec<V>, key: Shot, attrs: Option<Attrs>, others: Vec<[u64; 6]>, input: u32,
    out: Shot, same: Vec<bool>, end: Option<Attrs>, pen: Vec<Out>, trace: Vec<f64>, redraw: bool, used: bool,
}
pub struct Memo {
    target: u32, nparams: usize, key: Vec<Cell>, out: Vec<Cell>, attr: bool, input: bool, others: Vec<u32>,
    rec: Option<Box<Rec>>, skip: u32, back: u32, on: bool, hits: u32,
}
/// 記録中の手続き
struct Open { id: u32, rec: Box<Rec>, log: usize, trace: usize, t0: f64, redraw: bool, used: bool }

static mut MEMOS: Vec<Memo> = Vec::new();
static mut OPEN: Vec<Open> = Vec::new();
/// 記録中に流れたペン出力。入れ子の記録は同じ列の途中から始まる
static mut LOG: Vec<Out> = Vec::new();
static mut TRACE: Vec<f64> = Vec::new();
/// 記録済みの線・スタンプの、未描画の列の中での位置
static mut SEEN: (usize, usize) = (0, 0);
pub static mut ARGS: [V; 32] = [0; 32];
/// キーやマウスの状態が変わるたびに増える
pub static mut INPUT: u32 = 0;
static mut ENABLED: bool = true;
#[no_mangle]
extern "C" fn memo_enable(on: u32) { unsafe { ENABLED = on != 0 } }
#[no_mangle]
extern "C" fn memo_hits() -> u32 { unsafe { (*(&raw const MEMOS)).iter().map(|m| m.hits).sum() } }

#[inline(always)]
pub fn recording() -> bool { unsafe { !(*(&raw const OPEN)).is_empty() } }
pub fn log_trace(n: f64) { unsafe { (*(&raw mut TRACE)).push(n) } }
/// 溜まっている線・スタンプのうち、まだ控えていない分を控える。描いて空にする直前にも呼ぶ
pub fn log_pen(emptied: bool) {
    unsafe {
        let (l, s) = rt::pending();
        let log = &mut *(&raw mut LOG);
        if l.len() > SEEN.0 { log.push(Out::Lines(l[SEEN.0..].to_vec())) }
        if s.len() > SEEN.1 { log.push(Out::Stamps(s[SEEN.1..].to_vec())) }
        SEEN = if emptied { (0, 0) } else { (l.len(), s.len()) };
    }
}
/// 列に溜めずに直接描いた線
pub fn log_lines(c: &[f32]) { unsafe { log_pen(false); (*(&raw mut LOG)).push(Out::Lines(c.to_vec())) } }
pub fn log_clear() { unsafe { log_pen(true); (*(&raw mut LOG)).push(Out::Clear) } }

fn same_words(a: &[V], b: &[V]) -> bool {
    use std::arch::wasm32::*;
    if a.len() != b.len() { return false }
    let (n, p, q) = (a.len(), a.as_ptr() as *const v128, b.as_ptr() as *const v128);
    let mut i = 0;
    while i + 8 <= n {
        let k = i / 2;
        let x = |j: usize| unsafe { v128_xor(v128_load(p.add(k + j)), v128_load(q.add(k + j))) };
        if v128_any_true(v128_or(v128_or(x(0), x(1)), v128_or(x(2), x(3)))) { return false }
        i += 8;
    }
    a[i..] == b[i..]
}
unsafe fn list(c: Cell) -> &'static mut List { &mut *(c.at as *mut List) }

impl Shot {
    fn take(&mut self, cells: &[Cell]) {
        self.words.clear(); self.lens.clear();
        for &c in cells { unsafe {
            if c.list { let l = list(c).items(); self.lens.push(l.len() as u32); self.words.extend_from_slice(l) }
            else { self.words.push(*(c.at as *const V)) }
        } }
    }
    fn matches(&self, cells: &[Cell]) -> bool {
        let (mut w, mut n) = (0, 0);
        // 長さだけ先に比べる
        for &c in cells { if c.list { if unsafe { list(c).len } != self.lens[n] { return false } n += 1 } }
        n = 0;
        for &c in cells { unsafe {
            if c.list { let k = self.lens[n] as usize; n += 1; if !same_words(&self.words[w..w + k], list(c).items()) { return false } w += k }
            else { if *(c.at as *const V) != self.words[w] { return false } w += 1 }
        } }
        true
    }
    fn put_back(&self, cells: &[Cell], same: &[bool]) {
        let (mut w, mut n) = (0, 0);
        for (&c, &s) in cells.iter().zip(same) {
            if !c.list { if !s { unsafe { *(c.at as *mut V) = self.words[w] } } w += 1; continue }
            let k = self.lens[n] as usize;
            n += 1;
            if !s { unsafe {
                let l = list(c);
                l.reserve(k);
                l.len = k as u32;
                l.items_mut().copy_from_slice(&self.words[w..w + k]);
            } }
            w += k;
        }
    }
    /// 項目ごとの範囲
    fn spans(&self, cells: &[Cell]) -> Vec<std::ops::Range<usize>> {
        let (mut w, mut n) = (0, 0);
        cells.iter().map(|c| { let k = if c.list { n += 1; self.lens[n - 1] as usize } else { 1 }; w += k; w - k..w }).collect()
    }
}
impl Attrs {
    fn of(t: &Target) -> Attrs {
        Attrs { n: [t.x, t.y, t.dir, t.size, t.volume].map(f64::to_bits), costume: t.costume, visible: t.visible, style: t.style, effects: t.effects.map(f64::to_bits), pen: t.pen.clone() }
    }
    fn same(&self, o: &Attrs) -> bool {
        let p = |p: &Pen| ([p.hue, p.sat, p.bri, p.tra, p.shade, p.size, p.c4[0], p.c4[1], p.c4[2], p.c4[3]].map(f64::to_bits), p.down, p.rgba.map(f32::to_bits));
        self.n == o.n && self.costume == o.costume && self.visible == o.visible && self.style == o.style && self.effects == o.effects && p(&self.pen) == p(&o.pen)
    }
    fn put_back(&self, t: &mut Target) {
        let [x, y, d, s, _] = self.n.map(f64::from_bits);
        t.x = x; t.y = y; t.dir = d; t.size = s;
        t.costume = self.costume; t.visible = self.visible; t.style = self.style; t.effects = self.effects.map(f64::from_bits); t.pen = self.pen.clone();
        rt::rederive(t);
    }
}
fn other(t: u32) -> [u64; 6] { let t = unsafe { &*(t as *const Target) }; [t.x.to_bits(), t.y.to_bits(), t.dir.to_bits(), t.size.to_bits(), t.volume.to_bits(), t.costume as u64] }

/// 手続きの入口。1: 結果を書き戻した (本体は不要), 2: 本体の後に memo_end を呼ぶ, 0: 普通に実行する
#[no_mangle]
extern "C" fn memo_begin(id: u32) -> i32 {
    let m = unsafe { &mut (&mut *(&raw mut MEMOS))[id as usize] };
    if m.skip > 0 { m.skip -= 1; return 0 }
    begin(m, id)
}
fn begin(m: &mut Memo, id: u32) -> i32 {
    let t = unsafe { &mut *(m.target as *mut Target) };
    if m.on || unsafe { !ENABLED } || t.dragging || t.bubble.text != EMPTY || t.bubble.shown { return 0 }
    let args = unsafe { &(&*(&raw const ARGS))[..m.nparams] };
    let attrs = if m.attr { Some(Attrs::of(t)) } else { None };
    let input = if m.input { unsafe { INPUT } } else { 0 };
    let miss = m.rec.is_some();
    if let Some(r) = &m.rec {
        if r.input == input && r.args == args && (!m.attr || r.attrs.as_ref().unwrap().same(attrs.as_ref().unwrap())) && m.others.iter().zip(&r.others).all(|(&t, o)| other(t) == *o) && r.key.matches(&m.key) {
            replay(m, t);
            return 1;
        }
    }
    // 当たらないものは間隔を空けて試す
    if miss {
        m.back = (m.back * 2).min(32);
        m.skip = m.back;
        m.rec = None;
        return 0;
    }
    let mut key = Shot::default();
    key.take(&m.key);
    m.on = true;
    let (redraw, used) = rt::take_flags();
    unsafe {
        if !recording() { (*(&raw mut LOG)).clear(); (*(&raw mut TRACE)).clear(); let (l, s) = rt::pending(); SEEN = (l.len(), s.len()) } else { log_pen(false) }
        let rec = Box::new(Rec { args: args.to_vec(), key, attrs, others: m.others.iter().map(|&t| other(t)).collect(), input, out: Shot::default(), same: Vec::new(), end: None, pen: Vec::new(), trace: Vec::new(), redraw: false, used: false });
        (*(&raw mut OPEN)).push(Open { id, rec, log: (*(&raw const LOG)).len(), trace: (*(&raw const TRACE)).len(), t0: rt::js_perf(), redraw, used });
    }
    2
}
fn replay(m: &mut Memo, t: &mut Target) {
    let r = m.rec.as_ref().unwrap();
    r.out.put_back(&m.out, &r.same);
    if let (Some(a), Some(b)) = (&r.attrs, &r.end) { if !a.same(b) { b.put_back(t) } }
    for o in &r.pen { rt::emit_again(o) }
    for &n in &r.trace { rt::hash_f(n) }
    rt::add_flags(r.redraw, r.used);
    m.hits += 1;
    m.back = 1;
}
#[no_mangle]
extern "C" fn memo_end(id: u32) {
    let m = unsafe { &mut (&mut *(&raw mut MEMOS))[id as usize] };
    m.on = false;
    log_pen(false);
    let mut o = unsafe { (*(&raw mut OPEN)).pop().unwrap() };
    let us = unsafe { rt::js_perf() - o.t0 } * 1000.0;
    let r = &mut o.rec;
    r.out.take(&m.out);
    let t = unsafe { &*(m.target as *const Target) };
    if m.attr { r.end = Some(Attrs::of(t)) }
    // 前後で変わらないものは書き戻さなくてよい
    let (ks, os) = (r.key.spans(&m.key), r.out.spans(&m.out));
    r.same = m.out.iter().zip(os).map(|(c, a)| m.key.iter().zip(&ks).find(|(k, _)| k.at == c.at).map_or(false, |(_, b)| same_words(&r.out.words[a], &r.key.words[b.clone()]))).collect();
    unsafe {
        let copy = |x: &Out| match x { Out::Lines(v) => Out::Lines(v.clone()), Out::Stamps(v) => Out::Stamps(v.clone()), Out::Clear => Out::Clear };
        let log = &*(&raw const LOG);
        // 全消しより前の出力は見えない
        let from = log[o.log..].iter().rposition(|x| matches!(x, Out::Clear)).map_or(o.log, |i| o.log + i);
        r.pen = log[from..].iter().map(copy).collect();
        r.trace = (&*(&raw const TRACE))[o.trace..].to_vec();
    }
    let (redraw, used) = rt::take_flags();
    r.redraw = redraw; r.used = used;
    rt::add_flags(redraw || o.redraw, used || o.used);
    let bytes = 8.0 * (r.key.words.len() + r.out.words.len()) as f64;
    // 比べて書き戻すだけの時間 (約 8KB/µs) が本体より長いなら割に合わない
    if bytes > 4000.0 * us + 4000.0 { m.skip = u32::MAX; m.rec = None } else { m.rec = Some(o.rec) }
}
/// 控えにある文字列を GC から守る
pub fn mark_all() {
    unsafe {
        let one = |m: &Memo, r: &Rec| {
            for &v in &r.args { mark(v) }
            for (s, cells) in [(&r.key, &m.key), (&r.out, &m.out)] {
                if s.words.is_empty() { continue }
                for (c, a) in cells.iter().zip(s.spans(cells)) { if c.text { for &v in &s.words[a] { mark(v) } } }
            }
        };
        let ms = &*(&raw const MEMOS);
        for m in ms { if let Some(r) = &m.rec { one(m, r) } }
        for o in &*(&raw const OPEN) { one(&ms[o.id as usize], &o.rec) }
        for v in &*(&raw const ARGS) { mark(*v) }
    }
}
