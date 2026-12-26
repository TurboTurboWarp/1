//! 手続きの結果の再利用。
//! 3Dエンジンの描画のような重い手続きは、視点も物も動いていなければ毎フレーム全く同じ計算をしている。
//! 手続きが読む変数・リスト・引数・スプライトの状態が前回とビット単位で同じなら、本体を実行する代わりに
//! 前回の結果 (書いた変数・リスト・状態・ペンの命令列) を書き戻す。
//! 乱数・時計・当たり判定・他のスクリプトの起動などを含むものは、本当にそれを実行したときだけ控えない (TAINT)。
//! 「描いた印にフレーム番号を書き、同じ番号かどうかだけを見る」作りでは、番号そのものではなく印の付いた場所を比べる (Stamp)。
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
struct Does { read: Set, write: Set, def: Set, ok: bool, attr: bool, input: bool, work: bool, others: Vec<u32>,
    /// 印以外の使い方で読む・書くもの / 印の組 (番号の変数, 印を書くリスト, 比べるか)
    plain: Set, dirty: Set, pairs: Vec<(u32, u32, bool)> }

struct An<'a, 'b> { ir: &'b Ir<'a>, words: usize, done: Vec<Option<Does>>, open: Vec<bool>, bad: Vec<(&'static str, u32)>,
    /// 再帰: 仮の答え / この周回での答え / 仮の答えを使ったか / 仮の答えが変わったか / 入れ子の深さ
    guess: Vec<Option<Does>>, turn: Vec<Option<Does>>, loose: bool, changed: bool, deep: u32,
    /// 作品のどこかで変数と等しいかを比べているリスト
    marked: Set }
impl Does {
    fn same(&self, o: &Does) -> bool {
        self.read.0 == o.read.0 && self.write.0 == o.write.0 && self.def.0 == o.def.0 && self.plain.0 == o.plain.0 && self.dirty.0 == o.dirty.0
            && (self.ok, self.attr, self.input, self.work, self.others.len(), self.pairs.len()) == (o.ok, o.attr, o.input, o.work, o.others.len(), o.pairs.len())
    }
}
struct Cur { d: Does, def: Set, exit: Option<Set>, params: Vec<u32> }
/// 結果を再利用する場所
pub struct Plan {
    /// 手続きごとの番号と、その中の呼び出しやループを見張る関数か
    pub calls: Vec<Option<u32>>, pub outer: Vec<bool>,
    /// 手続き全体ではカウンター等のせいで一致しないものを救うため、ループの文も1つずつ対象にする: 文 → (番号, 読む引数)
    pub loops: std::collections::HashMap<u32, (u32, Vec<u32>), crate::codegen::Fx>,
    /// 自分か、呼び出し先のどこかに再利用する場所がある手続き
    pub inside: Vec<bool>,
    /// 内容番号を付けるリスト → 番号の置き場所
    pub ids: std::collections::HashMap<u32, u32, crate::codegen::Fx>,
    /// 再利用する場所が1つでもある
    pub any: bool,
}

impl An<'_, '_> {
    fn empty(&self) -> Set { Set(vec![0; self.words]) }
    fn cur(&self, d: Does) -> Cur { Cur { d, def: self.empty(), exit: None, params: Vec::new() } }
    fn nothing(&self) -> Does { Does { read: self.empty(), write: self.empty(), def: self.empty(), ok: true, attr: false, input: false, work: false, others: Vec::new(), plain: self.empty(), dirty: self.empty(), pairs: Vec::new() } }
    /// 1つの文のすること
    fn one(&mut self, i: u32) -> (Does, Vec<u32>) {
        let mut c = self.cur(self.nothing());
        self.block(&mut c, Block { a: i, n: 1 });
        if c.exit.is_some() { c.d.ok = false }
        c.d.def = c.def;
        (c.d, c.params)
    }
    fn does(&mut self, f: u32) -> Does {
        let i = f as usize;
        if let Some(d) = &self.done[i] { return d.clone() }
        if let Some(d) = &self.turn[i] { self.loose = true; return d.clone() }
        // 再帰: 仮の答え (何も読まず、全て書く) から始めて、変わらなくなるまで繰り返す
        if self.open[i] {
            self.loose = true;
            return self.guess[i].clone().unwrap_or_else(|| { let mut d = self.nothing(); d.def.0.fill(!0); d })
        }
        self.open[i] = true;
        self.deep += 1;
        let before = std::mem::replace(&mut self.loose, false);
        loop {
            let mut c = self.cur(self.nothing());
            self.block(&mut c, self.ir.funcs[i].body);
            if let Some(e) = &c.exit { c.def.and(e) }
            c.d.def = c.def;
            if !self.loose { self.done[i] = Some(c.d); break }
            if self.guess[i].as_ref().map_or(true, |g| !g.same(&c.d)) { self.changed = true; self.guess[i] = Some(c.d.clone()) }
            self.turn[i] = Some(c.d);
            if self.deep > 1 { break }
            if !std::mem::replace(&mut self.changed, false) {
                for (d, t) in self.done.iter_mut().zip(&mut self.turn) { if t.is_some() { *d = t.take() } }
                self.loose = false;
                break
            }
            self.turn.fill(None);
            self.loose = false;
        }
        self.loose |= before;
        self.deep -= 1;
        self.open[i] = false;
        self.done[i].as_ref().or(self.turn[i].as_ref()).unwrap().clone()
    }
    fn no(&mut self, c: &mut Cur, why: &'static str) { c.d.ok = false; match self.bad.iter_mut().find(|b| b.0 == why) { Some(b) => b.1 += 1, None => self.bad.push((why, 1)) } }
    fn read(&self, c: &mut Cur, v: u32) { self.peek(c, v); c.d.plain.put(v) }
    /// 値そのものは使わない読み方
    fn peek(&self, c: &mut Cur, v: u32) { if !c.def.has(v) { c.d.read.put(v) } }
    fn write(&self, c: &mut Cur, v: u32) { c.d.write.put(v); c.d.dirty.put(v) }
    fn pair(&self, c: &mut Cur, v: u32, l: u32, eq: bool) {
        self.peek(c, v); self.peek(c, l);
        if !c.d.pairs.contains(&(v, l, eq)) { c.d.pairs.push((v, l, eq)) }
    }
    fn call(&mut self, c: &mut Cur, p: u32) {
        let d = self.does(p);
        for i in 0..self.words { c.d.read.0[i] |= d.read.0[i] & !c.def.0[i] }
        c.d.write.or(&d.write); c.d.plain.or(&d.plain); c.d.dirty.or(&d.dirty);
        for x in d.pairs { if !c.d.pairs.contains(&x) { c.d.pairs.push(x) } }
        c.def.or(&d.def);
        c.d.ok &= d.ok; c.d.attr |= d.attr; c.d.input |= d.input; c.d.work |= d.work;
        for t in d.others { if !c.d.others.contains(&t) { c.d.others.push(t) } }
    }
    fn args(&mut self, c: &mut Cur, a: Args) { for i in a.0..a.0 + a.1 { self.ex(c, self.ir.args[i as usize]) } }
    fn ex(&mut self, c: &mut Cur, e: u32) {
        match self.ir.ex[e as usize] {
            E::Const(_) => {}
            E::Param(p) => if !c.params.contains(&p) { c.params.push(p) },
            E::Var(v) | E::OfVar(v) | E::ListText(v) => self.read(c, v),
            E::ListLen(v) => self.peek(c, v),
            E::ListGet(l, x) | E::ListHas(l, x) | E::ListFind(l, x) => { self.read(c, l); self.ex(c, x) }
            E::Bin(b, x, y) => {
                if b == crate::ir::Bin::Eq {
                    // 印を比べる
                    let (p, q) = (self.ir.ex[x as usize], self.ir.ex[y as usize]);
                    if let (E::ListGet(l, i), E::Var(v)) | (E::Var(v), E::ListGet(l, i)) = (p, q) { self.pair(c, v, l, true); return self.ex(c, i) }
                }
                self.ex(c, x); self.ex(c, y)
            }
            E::Un(_, x) => self.ex(c, x),
            E::Attr(_) => c.d.attr = true,
            E::OfAttr(t, _) => if !c.d.others.contains(&t) { c.d.others.push(t) },
            E::Rt(r, a) => {
                if is!(r, "mouse_x" | "mouse_y" | "mouse_down" | "key_down") { c.d.input = true }
                else if is!(r, "costume_name") { c.d.attr = true }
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
                S::Set(v, e) => { self.ex(c, e); self.write(c, v); c.def.put(v); if self.ir.vars[v as usize].cloud { c.d.ok = false } }
                S::Clear(l) => { self.write(c, l); c.def.put(l) }
                S::Add(l, e) | S::Del(l, e) => { self.ex(c, e); self.peek(c, l); self.write(c, l) }
                S::Rep(l, x, e) if self.marked.has(l) && matches!(self.ir.ex[e as usize], E::Var(_)) => { self.ex(c, x); if let E::Var(v) = self.ir.ex[e as usize] { self.pair(c, v, l, false) } c.d.write.put(l) }
                S::Ins(l, x, e) | S::Rep(l, x, e) => { self.ex(c, x); self.ex(c, e); self.peek(c, l); self.write(c, l) }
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
                S::ForEach(v, e, b) => { self.ex(c, e); self.write(c, v); body(self, c, b) }
                S::Call(p, a) => { self.args(c, a); if self.ir.funcs[p as usize].yields { c.d.ok = false } else { self.call(c, p) } }
                S::Return(None) => {
                    match &mut c.exit { Some(e) => e.and(&c.def), None => c.exit = Some(c.def.clone()) }
                    c.def.0.fill(!0); // この先は実行されない
                }
                S::Rt(_, a) => { c.d.attr = true; self.args(c, a) }
                S::StopAll | S::DeleteClone => self.no(c, "停止"),
                _ => self.no(c, "待ち"),
            }
        }
    }
}

/// 入力が同じでも結果や効き目が変わり得る命令。実行したら、控えるのをやめる
pub fn impure(r: u32) -> bool {
    let r = r as u16;
    r >= rid!("random") as u16 && !is!(r, "join" | "letter" | "length" | "letter2" | "contains" | "eq_s" | "eq_n" | "costume_name" | "username" | "mouse_x" | "mouse_y" | "mouse_down" | "key_down"
        | "set_visible" | "next_costume" | "set_costume" | "set_size" | "set_size_raw" | "set_effect" | "clear_effects" | "move" | "goto" | "goto_raw" | "set_dir" | "rotation_style"
        | "pen_clear" | "pen_stamp" | "pen_down" | "pen_up" | "pen_color" | "pen_size" | "pen_size_by" | "pen_param" | "pen_legacy")
}
/// 控えている間に、入力だけでは決まらないことをした
pub static mut TAINT: u32 = 0;
pub fn taint() { unsafe { TAINT = 1 } }
/// 印の組のうち、番号の変数は印との比較と印付けにしか、リストは印にしか使っていないもの
fn stamps(ir: &Ir, d: &Does) -> Vec<(u32, u32)> {
    let (mut plain, mut ok) = (d.plain.clone(), d.pairs.clone());
    plain.or(&d.dirty);
    loop {
        let n = ok.len();
        let good = |&(v, l, _): &(u32, u32, bool)| !ir.vars[v as usize].list && !plain.has(v) && !plain.has(l) && ok.iter().all(|x| x.1 != l || x.0 == v) && ok.iter().any(|x| x.0 == v && x.2);
        let keep: Vec<bool> = ok.iter().map(good).collect();
        for (x, k) in ok.iter().zip(&keep) { if !k { plain.put(x.0); plain.put(x.1) } }
        let mut i = 0;
        ok.retain(|_| { i += 1; keep[i - 1] });
        if ok.len() == n { break }
    }
    let mut r: Vec<(u32, u32)> = ok.iter().map(|x| (x.0, x.1)).collect();
    r.sort_unstable(); r.dedup();
    r
}

/// 再利用を試みる場所を選ぶ (番号は MEMOS の添字)
pub fn choose(ir: &Ir, sy: &[bool], targets: &[u32]) -> Plan {
    let nf = ir.funcs.len();
    let mut plan = Plan { calls: vec![None; nf], outer: vec![false; nf], loops: Default::default(), ids: Default::default(), inside: vec![false; nf], any: false };
    unsafe { MEMOS = Vec::new() }
    if ir.has_return { return plan }
    let mut an = An { ir, words: ir.vars.len() / 64 + 1, done: vec![None; nf], open: vec![false; nf], bad: Vec::new(), guess: vec![None; nf], turn: vec![None; nf], loose: false, changed: false, deep: 0, marked: Set::default() };
    an.marked = an.empty();
    for e in &ir.ex { if let E::Bin(crate::ir::Bin::Eq, x, y) = *e { if let (E::ListGet(l, _), E::Var(_)) | (E::Var(_), E::ListGet(l, _)) = (ir.ex[x as usize], ir.ex[y as usize]) { an.marked.put(l) } } }
    // 中断するスクリプトから、非中断のループを通らずに届く手続きとループを探す。ループの中では回数が多すぎて見張る方が重い
    fn visit(ir: &Ir, b: Block, sy: &[bool], calls: &mut Vec<u32>, loops: &mut Vec<u32>) {
        for i in b.a..b.a + b.n {
            match ir.st[i as usize] {
                S::Call(p, _) => calls.push(p),
                S::If(_, x, y) => { visit(ir, x, sy, calls, loops); visit(ir, y, sy, calls, loops) }
                S::Repeat(_, x) | S::While(_, x, _) | S::ForEach(_, _, x) => if sy[i as usize] { visit(ir, x, sy, calls, loops) } else { loops.push(i) },
                _ => {}
            }
        }
    }
    let mut todo: Vec<u32> = (0..nf as u32).filter(|&f| ir.funcs[f as usize].yields || !ir.funcs[f as usize].proc).collect();
    for &f in &todo { plan.outer[f as usize] = true }
    let mut lists_written = an.empty();
    for s in &ir.st { if let S::Add(l, _) | S::Del(l, _) | S::Clear(l) | S::Ins(l, ..) | S::Rep(l, ..) = *s { lists_written.put(l) } }
    let mut add = |d: &Does, target: u32, nparams: usize, name: u32| {
        let word = |v: u32| { let x = &ir.vars[v as usize]; Cell { at: targets[x.target as usize] + x.off, list: x.list, text: x.ty & crate::ir::STR != 0, id: 0, fixed: x.list && !d.write.has(v) } };
        let marks = stamps(ir, d);
        let vars = || (0..ir.vars.len() as u32).filter(|v| !marks.iter().any(|m| m.0 == *v || m.1 == *v));
        // 必ず書くとは限らないものは、書かれなかったときの値も結果の一部になる
        let mut key: Vec<Cell> = vars().filter(|&v| (d.read.has(v) || d.write.has(v) && !d.def.has(v)) && (!ir.vars[v as usize].list || lists_written.has(v))).map(word).collect();
        key.sort_by_key(|c| c.list);
        let out = vars().filter(|&v| d.write.has(v)).map(word).collect();
        let ms = unsafe { &mut *(&raw mut MEMOS) };
        ms.push(Memo {
            stamps: marks.iter().map(|m| Stamp { of: word(m.0), on: word(m.1) }).collect(),
            target: targets[target as usize], nparams, key, out, attr: d.attr, input: d.input,
            others: d.others.iter().map(|&t| targets[t as usize]).collect(),
            recs: Vec::new(), old: None, on: false, hits: 0, frame: 0, nth: 0, last: 0, again: false, miss: 0, dear: 1.0, room: 0, credit: 0.0, name, why: [0; 10], us: 0.0, cost: 0.0,
        });
        ms.len() as u32 - 1
    };
    while let Some(f) = todo.pop() {
        let (mut calls, mut loops) = (Vec::new(), Vec::new());
        let fun = &ir.funcs[f as usize];
        visit(ir, fun.body, sy, &mut calls, &mut loops);
        for i in loops {
            let (d, params) = an.one(i);
            if d.ok && params.len() <= 32 { let id = add(&d, fun.target, params.len(), f); plan.loops.insert(i, (id, params)); }
        }
        for p in calls {
            let q = &ir.funcs[p as usize];
            if plan.outer[p as usize] || q.yields { continue }
            plan.outer[p as usize] = true;
            todo.push(p);
            if q.retires || q.nparams > 32 { continue }
            let d = an.does(p);
            if d.ok && d.work { plan.calls[p as usize] = Some(add(&d, q.target, q.nparams as usize, p)) }
        }
    }
    unsafe { BAD = std::mem::take(&mut an.bad) }
    for f in 0..nf { plan.inside[f] = plan.calls[f].is_some() || (ir.funcs[f].st.0..ir.funcs[f].st.1).any(|i| plan.loops.contains_key(&i)) }
    loop {
        let mut ch = false;
        for f in (0..nf).rev() {
            if !plan.inside[f] && ir.st[ir.funcs[f].st.0 as usize..ir.funcs[f].st.1 as usize].iter().any(|s| matches!(*s, S::Call(p, _) if plan.inside[p as usize])) { plan.inside[f] = true; ch = true }
        }
        if !ch { break }
    }
    // 内容番号を付けるリスト
    let ms = unsafe { &mut *(&raw mut MEMOS) };
    let track: Vec<u32> = { let mut t: Vec<u32> = ms.iter().flat_map(|m| m.key.iter().chain(&m.out)).filter(|c| c.list).map(|c| c.at).collect(); t.sort_unstable(); t.dedup(); t };
    let base = unsafe { IDS = (1..=track.len() as u64).collect(); NEXT = track.len() as u64 + 1; (*(&raw const IDS)).as_ptr() as u32 };
    for c in ms.iter_mut().flat_map(|m| m.key.iter_mut().chain(&mut m.out).chain(m.stamps.iter_mut().map(|s| &mut s.on))) { if c.list { c.id = track.binary_search(&c.at).map_or(0, |k| base + 8 * k as u32) } }
    for (i, x) in ir.vars.iter().enumerate() { if x.list { if let Ok(k) = track.binary_search(&(targets[x.target as usize] + x.off)) { plan.ids.insert(i as u32, base + 8 * k as u32); } } }
    plan.any = !ms.is_empty();
    plan
}
static mut BAD: Vec<(&'static str, u32)> = Vec::new();
/// リストの内容番号。同じ番号なら中身も同じ。書く前に新しい番号を振る
static mut IDS: Vec<u64> = Vec::new();
pub static mut NEXT: u64 = 1;
/// 0以外: 見張っていないループの中。書き込みに番号が付かないので、再利用しない
pub static mut BLIND: u32 = 0;

// ---- 実行時 ----

#[derive(Clone, Copy)]
struct Cell { at: u32, list: bool, text: bool, /// 内容番号の置き場所
    id: u32, /// 読むだけで、まだ書き換えられたことのないリスト。中身は控えず、番号だけで比べる
    fixed: bool }
/// 変数やリストの控え。words に全てつなげて置く。リストは (内容番号, 長さ, 中身を控えたか, words の中の位置)
#[derive(Default)]
struct Shot { words: Vec<V>, lists: Vec<(u64, u32, bool, usize)> }
/// 印の組: 番号の変数と、印を書くリスト
#[derive(Clone, Copy)]
struct Stamp { of: Cell, on: Cell }
impl Stamp {
    /// 今の番号と等しい場所。等しいのに表し方の違うものがあれば None
    fn marks(&self) -> Option<Vec<u32>> {
        use std::arch::wasm32::*;
        let k = unsafe { *(self.of.at as *const V) };
        let s = unsafe { list(self.on) }.items();
        let (mut r, mut not, plain, kv) = (Vec::new(), !k, is_num(k) && f(k) == f(k), f64x2_splat(f(k)));
        let mut one = |i: usize, not: &mut V| {
            let v = s[i];
            if v == k { r.push(i as u32) } else if v != *not { if eq(v, k) { return false } *not = v }
            true
        };
        let mut i = 0;
        while i + 4 <= s.len() {
            let (a, b) = unsafe { let p = s.as_ptr().add(i) as *const v128; (v128_load(p), v128_load(p.add(1))) };
            // 番号と違う数値か、違うと分かっている値だけなら飛ばす
            let skip = if plain {
                let far = |x: v128| v128_and(f64x2_eq(x, x), f64x2_ne(x, kv));
                i64x2_all_true(v128_and(far(a), far(b)))
            } else { let n = u64x2_splat(not); i64x2_all_true(v128_and(i64x2_eq(a, n), i64x2_eq(b, n))) };
            if !skip { for j in i..i + 4 { if !one(j, &mut not) { return None } } }
            i += 4;
        }
        for j in i..s.len() { if !one(j, &mut not) { return None } }
        Some(r)
    }
}
#[derive(Clone)]
struct Attrs { n: [u64; 5], costume: i32, visible: u32, style: u8, effects: [u64; 7], pen: Pen }
/// ペンへの出力。1本の列につなげ、種類の変わり目を持つ
#[derive(Default)]
struct Ink { data: Vec<f32>, runs: Vec<(Out, usize)> }
#[derive(Clone, Copy, PartialEq)]
pub enum Out { Lines, Stamps, Clear }
impl Ink {
    fn clear(&mut self) { self.data.clear(); self.runs.clear() }
    fn put(&mut self, k: Out, v: &[f32]) { if v.is_empty() && k != Out::Clear { return } self.runs.push((k, self.data.len())); self.data.extend_from_slice(v) }
    fn end(&self, i: usize) -> usize { self.runs.get(i + 1).map_or(self.data.len(), |r| r.1) }
    /// from 番目の区間からを写す。見えない線は捨てる
    fn keep(&mut self, o: &Ink, from: usize) {
        self.clear();
        for i in from..o.runs.len() {
            let (k, a) = o.runs[i];
            let v = &o.data[a..o.end(i)];
            if k != Out::Lines { self.put(k, v); continue }
            let n = self.data.len();
            let mut seen = 0;
            for (j, l) in v.chunks_exact(crate::pen::LINE).enumerate() {
                if crate::pen::hidden(l) { self.data.extend_from_slice(&v[seen..j * crate::pen::LINE]); seen = (j + 1) * crate::pen::LINE }
            }
            self.data.extend_from_slice(&v[seen..]);
            if self.data.len() > n && self.runs.last().map_or(true, |r| r.0 != Out::Lines) { self.runs.push((k, n)) }
        }
    }
}
#[derive(Default)]
struct Rec {
    args: Vec<V>, key: Shot, attrs: Option<Attrs>, others: Vec<[u64; 6]>, input: u32,
    out: Shot, end: Option<Attrs>, pen: Ink, trace: Vec<f64>, redraw: bool, used: bool,
    /// 印ごとの (リストの長さ, 始めに印のあった場所, 終わりに印のあった場所)
    marks: Vec<(u32, Vec<u32>, Vec<u32>)>,
}
pub struct Memo {
    target: u32, nparams: usize, key: Vec<Cell>, out: Vec<Cell>, stamps: Vec<Stamp>, attr: bool, input: bool, others: Vec<u32>,
    /// 控え。1フレームの中で何回目に来たかごとに持つ
    recs: Vec<Option<Box<Rec>>>, old: Option<Box<Rec>>, on: bool, hits: u32,
    /// 今のフレームの番号と、その中で何回目か / 最後に当たった控え / 控えの語数の合計
    frame: u32, nth: u32, last: u32, room: usize,
    /// 前の呼び出しは、順番の違う控えに当たった
    again: bool,
    /// 続けて外れた回数と、控えの値段の倍率。当たらないまま控え直すたびに倍になり、当たれば戻る
    miss: u32, dear: f64,
    /// 控えるのに使ってよい時間の残り (µs)。本体が動くたびに、その 2% ずつ増える
    credit: f64,
    /// 調査用: 手続きの番号と、当たらなかった理由の回数 (入力, 引数, 自分の状態, 他の状態, 変数, 割に合わない, 使えない)
    name: u32, why: [u32; 10],
    /// 本体にかかった時間 (µs)
    us: f64,
    /// 控えて比べるのにかかる時間の見積もり (µs)
    cost: f64,
}
/// 記録中の手続き
struct Open { id: u32, slot: usize, rec: Box<Rec>, log: usize, trace: usize, t0: f64, redraw: bool, used: bool, taint: u32 }

static mut MEMOS: Vec<Memo> = Vec::new();
static mut FRAME: u32 = 0;
/// 1か所に置く控えの数と、語数の合計の上限
const SLOTS: u32 = 64;
const ROOM: usize = 1 << 21;
static mut OPEN: Vec<Open> = Vec::new();
/// 記録中に流れたペン出力。入れ子の記録は同じ列の途中から始まる
static mut LOG: Ink = Ink { data: Vec::new(), runs: Vec::new() };
/// LOG がこれより長くなったら、控えるのを諦める
const LOG_MAX: usize = 1 << 23;
static mut TRACE: Vec<f64> = Vec::new();
/// 記録済みの線・スタンプの、未描画の列の中での位置
static mut SEEN: usize = 0;
pub static mut ARGS: [V; 32] = [0; 32];
/// キーやマウスの状態が変わるたびに増える
pub static mut INPUT: u32 = 0;
/// 調査用: この番号の範囲だけ使う
static mut RANGE: (u32, u32) = (0, u32::MAX);
#[no_mangle]
extern "C" fn memo_range(a: u32, b: u32) { unsafe { RANGE = (a, b) } }
/// 検査: 当たったときも本体を実行し、控えた結果と本当に同じかを調べる
static mut CHECK: bool = false;
static mut WRONG: String = String::new();
#[no_mangle]
extern "C" fn memo_check(on: u32) { unsafe { CHECK = on != 0 } }
pub fn checking() -> bool { unsafe { CHECK } }
pub fn complain(s: &str) { unsafe { let w = &mut *(&raw mut WRONG); if w.len() < 3000 { w.push_str(s) } } }
#[no_mangle]
extern "C" fn memo_hits() -> u32 { unsafe { (*(&raw const MEMOS)).iter().map(|m| m.hits).sum() } }

/// 控えるのを見送る残りの回数。番号が MANY 以上のものは、見送らずに毎回 memo_begin で確かめる
const MANY: usize = 4096;
static mut SKIP: [u32; MANY + 1] = [0; MANY + 1];
pub fn skip_at(id: u32) -> u32 { &raw const SKIP as u32 + (id as usize).min(MANY) as u32 * 4 }
pub fn new_frame() { unsafe { FRAME += 1 } }
/// スレッドを動かす前に呼ぶ。前のスレッドが途中で落ちた・抜けたときの後始末
pub fn reset() {
    unsafe {
        BLIND = 0;
        if recording() { for o in (*(&raw mut OPEN)).drain(..) { (&mut *(&raw mut MEMOS))[o.id as usize].on = false } }
    }
}
#[inline(always)]
pub fn recording() -> bool { unsafe { !(*(&raw const OPEN)).is_empty() } }
pub fn log_trace(n: f64) { unsafe { (*(&raw mut TRACE)).push(n) } }
/// 溜まっている線・スタンプのうち、まだ控えていない分を控える。描いて空にする直前にも呼ぶ
pub fn log_pen(pen: &mut crate::pen::Out, emptied: bool) {
    unsafe {
        let log = &mut *(&raw mut LOG);
        pen.since(SEEN, |stamp, v| if log.data.len() + v.len() < LOG_MAX { log.put(if stamp { Out::Stamps } else { Out::Lines }, v) } else { log.clear(); TAINT = 1 });
        SEEN = if emptied { 0 } else { pen.len() };
    }
}
pub fn log_clear() { unsafe { log_pen(&mut rt::rt().pen, true); (*(&raw mut LOG)).put(Out::Clear, &[]) } }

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

unsafe fn id_of(c: Cell) -> &'static mut u64 { &mut *(c.id as *mut u64) }

impl Shot {
    /// 今の値を控える。前の控えの上に書き、番号も置き場所も同じリストは写さない。room: 中身を控えてよい語数
    fn take(&mut self, cells: &[Cell], mut room: usize) {
        let (mut w, mut n) = (0, 0);
        for &c in cells { unsafe {
            let (p, len) = if c.list { let l = list(c); (l.ptr as *const V, l.len as usize) } else { (c.at as *const V, 1) };
            let mut copy = true;
            if c.list {
                copy = !c.fixed && len <= room;
                let new = (*id_of(c), len as u32, copy, w);
                let old = self.lists.get(n).copied();
                if n < self.lists.len() { self.lists[n] = new } else { self.lists.push(new) }
                n += 1;
                if !copy { continue }
                room -= len;
                if old == Some(new) && w + len <= self.words.len() { w += len; continue }
            }
            if w + len > self.words.len() {
                self.words.truncate(w);
                self.words.extend_from_slice(std::slice::from_raw_parts(p, len));
            } else if len == 1 { self.words[w] = *p } else { std::ptr::copy_nonoverlapping(p, self.words.as_mut_ptr().add(w), len) }
            w += len;
        } }
        self.words.truncate(w);
        self.lists.truncate(n);
    }
    /// 控えと同じか。中身を比べて同じだったリストは番号も控えのものに揃え、次からは番号だけで済ませる
    fn matches(&self, cells: &[Cell]) -> bool {
        for (&c, r) in cells.iter().zip(self.spans(cells)) { unsafe {
            match r {
                Ok(w) => if *(c.at as *const V) != self.words[w] { return false },
                Err((id, _, _)) if *id_of(c) == id => {}
                Err((_, _, None)) => return false,
                Err((id, _, Some(w))) => { if !same_words(&self.words[w], list(c).items()) { return false } *id_of(c) = id }
            }
        } }
        true
    }
    /// 控えの内容に戻せるか
    fn ready(&self, cells: &[Cell]) -> bool { cells.iter().zip(self.spans(cells)).all(|(&c, r)| match r { Err((id, _, None)) => unsafe { *id_of(c) == id }, _ => true }) }
    fn put_back(&self, cells: &[Cell]) {
        for (&c, r) in cells.iter().zip(self.spans(cells)) { unsafe {
            match r {
                Ok(w) => *(c.at as *mut V) = self.words[w],
                Err((id, n, Some(w))) if *id_of(c) != id => {
                    let l = list(c);
                    l.reserve(n as usize);
                    l.len = n;
                    l.items_mut().copy_from_slice(&self.words[w]);
                    *id_of(c) = id;
                }
                _ => {}
            }
        } }
    }
    /// 変数なら words の位置、リストなら (番号, 長さ, 中身の位置)
    fn spans<'a>(&'a self, cells: &'a [Cell]) -> impl Iterator<Item = Result<usize, (u64, u32, Option<std::ops::Range<usize>>)>> + 'a {
        let (mut w, mut n) = (0, 0);
        cells.iter().map(move |c| {
            if !c.list { w += 1; return Ok(w - 1) }
            let (id, len, copy, _) = self.lists[n];
            n += 1;
            if copy { w += len as usize }
            Err((id, len, if copy { Some(w - len as usize..w) } else { None }))
        })
    }
}
impl Attrs {
    fn of(t: &Target) -> Attrs {
        Attrs { n: [t.x, t.y, t.dir, t.size, t.volume].map(f64::to_bits), costume: t.costume, visible: t.visible, style: t.style, effects: t.effects.map(f64::to_bits), pen: t.pen.clone() }
    }
    fn is(&self, t: &Target) -> bool {
        self.n == [t.x, t.y, t.dir, t.size, t.volume].map(f64::to_bits) && self.costume == t.costume && self.visible == t.visible && self.style == t.style && self.effects == t.effects.map(f64::to_bits) && self.same_pen(&t.pen)
    }
    fn same_pen(&self, o: &Pen) -> bool {
        if (self.pen.col, self.pen.down, self.pen.ink.map(f32::to_bits)) != (o.col, o.down, o.ink.map(f32::to_bits)) {
            // 同じ色でも、色相などをもう求めたかどうかだけが違うことがある
            return (self.pen.col == 0) != (o.col == 0) && { let (a, b) = (self.pen.settled(), o.settled()); Attrs { pen: a, ..self.clone() }.same_pen(&b) }
        }
        let p = |p: &Pen| if p.col != 0 { [0.0, 0.0, 0.0, 0.0, p.tra, p.size] } else { [p.hue, p.sat, p.bri, p.shade, p.tra, p.size] }.map(f64::to_bits);
        p(&self.pen) == p(o)
    }
    fn same(&self, o: &Attrs) -> bool {
        self.n == o.n && self.costume == o.costume && self.visible == o.visible && self.style == o.style && self.effects == o.effects && self.same_pen(&o.pen)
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
    unsafe {
        if m.frame == FRAME { m.nth += 1 } else { m.frame = FRAME; m.nth = 0 }
        if BLIND != 0 { return 0 }
    }
    // 控えが無く、新しく控える余裕も無い
    if m.credit < 0.0 && m.room == 0 {
        // 借りを返し終えるまでの回数だけ、呼び出し元で数えて済ませる
        let step = m.us.max(0.05) * 0.02;
        let n = (-m.credit / step) as u32;
        if (id as usize) < MANY { unsafe { SKIP[id as usize] = n } m.credit += n as f64 * step; }
        m.credit += step;
        return 0
    }
    begin(m, id)
}
impl Rec {
    fn size(&self) -> usize { self.key.words.capacity() + self.out.words.capacity() + self.pen.data.capacity() / 2 + 64 }
    /// 控えたときと同じ状況か。違えばその理由の番号
    fn differs(&self, m: &Memo, args: &[V], t: &Target, input: u32) -> Option<usize> {
        if self.args != args { return Some(1) }
        if self.input != input { return Some(0) }
        if m.attr && !self.attrs.as_ref().unwrap().is(t) { return Some(2) }
        if !m.others.iter().zip(&self.others).all(|(&t, o)| other(t) == *o) { return Some(3) }
        if !self.key.matches(&m.key) { return Some(4) }
        if !self.out.ready(&m.out) { return Some(6) }
        if !m.stamps.iter().zip(&self.marks).all(|(s, k)| unsafe { list(s.on) }.len == k.0 && s.marks().map_or(false, |x| x == k.1)) { return Some(8) }
        None
    }
}
fn begin(m: &mut Memo, id: u32) -> i32 {
    let t = unsafe { &mut *(m.target as *mut Target) };
    if m.on || unsafe { id < RANGE.0 || id >= RANGE.1 } || t.dragging || t.bubble.text != EMPTY || t.talking { return 0 }
    let args = unsafe { &(&*(&raw const ARGS))[..m.nparams] };
    let input = if m.input { unsafe { INPUT } } else { 0 };
    // 同じ順番の控えと、最後に当たった控えを試す
    let slot = m.nth.min(SLOTS - 1) as usize;
    let mut order = [slot, m.last as usize];
    if m.again { order.swap(0, 1) }
    m.again = false;
    m.old = None;
    // 比べて外れるだけでもかかる手間 (µs)
    let mut tried = 0.0;
    for (n, i) in order.into_iter().enumerate() {
        if n == 1 && i == order[0] { break }
        let Some(Some(r)) = m.recs.get(i) else { continue };
        tried += 0.03;
        let Some(k) = r.differs(m, args, t, input) else {
            m.last = i as u32;
            m.again = i != slot;
            m.hits += 1; m.miss = 0; m.dear = (m.dear * 0.25).max(1.0);
            if unsafe { !CHECK } { replay(m, i, t); return 1 }
            for (c, x) in m.key.iter().zip(r.key.spans(&m.key)) {
                if let Err((id, _, Some(w))) = x { unsafe { if !same_words(&r.key.words[w], list(*c).items()) {
                    let v = rt::rt().vars.iter().find(|v| rt::rt().targets[v.target as usize] as u32 + v.off == c.at).map_or("?", |v| &v.name);
                    (*(&raw mut WRONG)).push_str(&format!("#{} 番号 {} のまま中身が変わった: {}\n", m.name, id, v))
                } } }
            }
            m.old = m.recs[i].take();
            if let Some(r) = &m.old { m.room -= r.size() }
            break
        };
        if n == 1 { break }
        m.why[k] += 1;
        if k != 4 { continue }
        let bad = r.key.spans(&m.key).zip(&m.key).find(|(x, c)| unsafe { match x { Ok(w) => r.key.words[*w] != *(c.at as *const V), Err((id, _, _)) => *id_of(**c) != *id } }).map_or(0, |x| x.1.at);
        // 番号だけで比べていたリストが書き換えられていたら、次からは中身も控える
        let gone: Vec<bool> = m.key.iter().zip(r.key.spans(&m.key)).map(|(c, x)| matches!(x, Err((id, _, None)) if c.fixed && unsafe { *id_of(*c) } != id)).collect();
        for (c, g) in m.key.iter_mut().zip(gone) { if g { c.fixed = false } }
        m.why[7] = bad;
    }
    let room = if m.us == 0.0 { 1 << 17 } else { (m.us * 1000.0) as usize + 512 };
    // 控えてよいかは、外れた手間を引く前の残りで決める (引いた後で決めると、軽い手続きは二度と控えられない)
    m.credit += m.us.max(0.05) * 0.02;
    let poor = m.credit < 0.0;
    m.credit -= tried;
    m.miss += 1;
    // 検査で当たったときは、必ず控え直して比べる
    if m.old.is_none() && (poor || m.nth >= SLOTS || m.room > ROOM && slot >= m.recs.len()) {
        if poor && m.miss > 16 { m.recs.clear(); m.room = 0 }
        else if m.nth < SLOTS { if let Some(r) = m.recs.get_mut(slot) { m.room -= r.take().map_or(0, |r| r.size()); } }
        return 0
    }
    let Some(marks) = m.stamps.iter().map(|s| s.marks().map(|x| (unsafe { list(s.on) }.len, x, Vec::new()))).collect::<Option<Vec<_>>>() else { m.why[8] += 1; m.credit = -m.us.max(0.5) * 0.5; return 0 };
    // どの控えにも当たる機会があったのに、当たっていない
    if m.miss as usize > 2 * m.recs.len() + 2 { m.miss = 0; m.dear = (m.dear * 2.0).min(64.0) }
    while m.recs.len() <= slot { m.recs.push(None) }
    let mut rec = m.recs[slot].take().inspect(|r| m.room -= r.size()).unwrap_or_default();
    rec.key.take(&m.key, room);
    rec.args.clear(); rec.args.extend_from_slice(args);
    rec.attrs = if m.attr { Some(Attrs::of(t)) } else { None }; rec.input = input; rec.marks = marks;
    rec.others = m.others.iter().map(|&t| other(t)).collect();
    m.on = true;
    let (redraw, used) = rt::take_flags();
    unsafe {
        if !recording() { (*(&raw mut LOG)).clear(); (*(&raw mut TRACE)).clear(); SEEN = rt::rt().pen.len() } else { log_pen(&mut rt::rt().pen, false) }
        (*(&raw mut OPEN)).push(Open { id, slot, rec, log: (*(&raw const LOG)).runs.len(), trace: (*(&raw const TRACE)).len(), t0: rt::js_perf(), redraw, used, taint: std::mem::replace(&mut *(&raw mut TAINT), 0) });
    }
    2
}
fn replay(m: &mut Memo, i: usize, t: &mut Target) {
    let r = m.recs[i].as_ref().unwrap();
    r.out.put_back(&m.out);
    for (s, k) in m.stamps.iter().zip(&r.marks) { if !k.2.is_empty() { unsafe {
        let (v, l) = (*(s.of.at as *const V), list(s.on).items_mut());
        for &i in &k.2 { l[i as usize] = v }
        if s.on.id != 0 { *id_of(s.on) = NEXT; NEXT += 1 }
    } } }
    if let (Some(a), Some(b)) = (&r.attrs, &r.end) { if !a.same(b) { b.put_back(t) } }
    for (i, &(k, a)) in r.pen.runs.iter().enumerate() { rt::emit_again(k, &r.pen.data[a..r.pen.end(i)]) }
    for &n in &r.trace { rt::hash_f(n) }
    rt::add_flags(r.redraw, r.used);
    m.credit = (m.credit + m.us * 0.3).min(m.cost * 50.0);
}
#[no_mangle]
extern "C" fn memo_end(id: u32) {
    let m = unsafe { &mut (&mut *(&raw mut MEMOS))[id as usize] };
    m.on = false;
    log_pen(&mut rt::rt().pen, false);
    let mut o = unsafe { (*(&raw mut OPEN)).pop().unwrap() };
    let us = unsafe { rt::js_perf() - o.t0 } * 1000.0;
    m.us = if m.us == 0.0 { us } else { m.us * 0.6 + us * 0.4 };
    if unsafe { TAINT } != 0 {
        m.why[9] += 1; m.old = None;
        // 控え始めてから諦めるまでにも手間はかかっている
        let least = 0.3 + (m.key.len() + m.out.len()) as f64 * 0.002;
        m.credit -= (m.cost.max(least) + m.us * 0.01) * 2.0 * m.dear;
        let (redraw, used) = rt::take_flags();
        rt::add_flags(redraw || o.redraw, used || o.used);
        return
    }
    unsafe { TAINT = o.taint }
    let r = &mut o.rec;
    // 入る前と同じ中身に戻ったリストは、番号も元に戻す
    for (c, x) in m.key.iter().zip(r.key.spans(&m.key)) {
        if let Err((id, _, Some(w))) = x { unsafe { if *id_of(*c) != id && same_words(&r.key.words[w], list(*c).items()) { *id_of(*c) = id } } }
    }
    r.out.take(&m.out, (us * 1000.0) as usize + 512);
    let t = unsafe { &*(m.target as *const Target) };
    if m.attr { r.end = Some(Attrs::of(t)) }
    for (s, k) in m.stamps.iter().zip(&mut r.marks) { k.2 = s.marks().unwrap() }
    unsafe {
        let log = &*(&raw const LOG);
        // 全消しより前の出力は見えない
        let from = log.runs[o.log..].iter().rposition(|x| x.0 == Out::Clear).map_or(o.log, |i| o.log + i);
        r.pen.keep(log, from);
        r.trace = (&*(&raw const TRACE))[o.trace..].to_vec();
    }
    let (redraw, used) = rt::take_flags();
    r.redraw = redraw; r.used = used;
    if let Some(p) = m.old.take() { compare(m, &p, r) }
    rt::add_flags(redraw || o.redraw, used || o.used);
    // 比べて書き戻すだけの時間が本体より長いなら割に合わない
    let words = (m.key.len() + m.out.len()) as f64 + r.pen.data.len() as f64 / 4.0 + r.marks.iter().map(|k| k.0 as f64 / 4.0 + k.2.len() as f64).sum::<f64>();
    let words = words + r.key.words.len() as f64 + r.out.words.len() as f64;
    m.cost = words * 0.001 + 0.3;
    if m.cost > m.us.max(us) + 0.5 { m.why[5] += 1; m.credit -= m.cost.min(m.us * 5.0 + 0.5) * m.dear; return }
    m.credit -= m.cost * m.dear;
    m.room += o.rec.size();
    m.recs[o.slot] = Some(o.rec);
    m.last = o.slot as u32;
}
fn compare(m: &Memo, a: &Rec, b: &Rec) {
    let mut say = |s: String| unsafe { let w = &mut *(&raw mut WRONG); if w.len() < 3000 { w.push_str(&format!("#{} {}回目: {}\n", m.name, m.hits, s)) } };
    let var = |at: u32| rt::rt().vars.iter().find(|v| rt::rt().targets[v.target as usize] as u32 + v.off == at).map_or("?", |v| &v.name);
    // 番地が違っても内容が同じ文字列なら同じ
    let eq1 = |a: &V, b: &V| a == b || is_str(*a) && is_str(*b) && to_string(*a) == to_string(*b);
    let eqs = |a: &[V], b: &[V]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| eq1(a, b));
    for ((c, x), y) in m.out.iter().zip(a.out.spans(&m.out)).zip(b.out.spans(&m.out)) {
        let same = match (x, y) { (Ok(i), Ok(j)) => eq1(&a.out.words[i], &b.out.words[j]), (Err((_, _, Some(i))), Err((_, _, Some(j)))) => eqs(&a.out.words[i], &b.out.words[j]), _ => true };
        if !same { say(format!("変数 {}", var(c.at))) }
    }
    if a.marks.iter().map(|k| &k.2).ne(b.marks.iter().map(|k| &k.2)) { say("印".into()) }
    if let (Some(x), Some(y)) = (&a.end, &b.end) { if !x.same(y) { say("状態".into()) } }
    if a.trace.iter().map(|x| x.to_bits()).ne(b.trace.iter().map(|x| x.to_bits())) { say(format!("ペン列 {} / {} 最初の違い {:?}", a.trace.len(), b.trace.len(), a.trace.iter().zip(&b.trace).position(|(x, y)| x != y))); say(format!("{:?} / {:?}", &a.trace[..a.trace.len().min(20)], &b.trace[..b.trace.len().min(20)])) }
    if (a.redraw, a.used) != (b.redraw, b.used) { say("更新要求".into()) }
}
/// 控えにある文字列を GC から守る
pub fn mark_all() {
    unsafe {
        let one = |m: &Memo, r: &Rec| {
            for &v in &r.args { mark(v) }
            for (s, cells) in [(&r.key, &m.key), (&r.out, &m.out)] {
                if s.words.is_empty() { continue }
                for (c, a) in cells.iter().zip(s.spans(cells)) {
                    if !c.text { continue }
                    match a { Ok(w) => mark(s.words[w]), Err((_, _, Some(w))) => for &v in &s.words[w] { mark(v) }, _ => {} }
                }
            }
        };
        let ms = &*(&raw const MEMOS);
        for m in ms { for r in m.recs.iter().flatten().chain(&m.old) { one(m, r) } }
        for o in &*(&raw const OPEN) { one(&ms[o.id as usize], &o.rec) }
        for v in &*(&raw const ARGS) { mark(*v) }
    }
}

/// 調査用: 手続きごとの状況
#[no_mangle]
extern "C" fn memo_report() -> u32 {
    let mut o = unsafe { format!("{}対象外の理由 {:?}\n", &*(&raw const WRONG), &*(&raw const BAD)) };
    for m in unsafe { &*(&raw const MEMOS) } {
        let v = rt::rt().vars.iter().find(|v| rt::rt().targets[v.target as usize] as u32 + v.off == m.why[7]).map_or("", |v| &v.name);
        o.push_str(&format!("#{} hits={} 入力{} 引数{} 状態{} 他{} 変数{} 割高{} 消えた{} 印{} 不定{} {:.1}us 費用{:.1} key={} out={} stamps={} 直近の違い={}\n", m.name, m.hits, m.why[0], m.why[1], m.why[2], m.why[3], m.why[4], m.why[5], m.why[6], m.why[8], m.why[9], m.us, m.cost, m.key.len(), m.out.len(), m.stamps.len(), v));
        if unsafe { CHECK } { for (n, l) in [("key", &m.key), ("out", &m.out)] { o.push_str(&format!("    {}:", n)); for c in l { let v = rt::rt().vars.iter().find(|v| rt::rt().targets[v.target as usize] as u32 + v.off == c.at).map_or("?", |v| &v.name); o.push_str(&format!(" {}{}", v, if c.list { format!("[{}]", unsafe { *id_of(*c) }) } else { String::new() })) } o.push('\n') } }
    }
    crate::out(o.into_bytes())
}
