//! ランタイム: スケジューラ、スプライト、ペン、生成コードから呼ばれる関数。
use crate::draw::*;
use crate::ir::{self, HatKind};
use crate::list::List;
use crate::memo;
use crate::value::*;
use std::alloc::Layout;
use std::cell::{RefCell, UnsafeCell};
use std::rc::Rc;
use std::arch::wasm32::*;

#[link(wasm_import_module = "env")]
extern "C" {
    pub fn js_now() -> f64;
    /// ステップ開始からの経過ms (kind 0: 開始, 1: 取得)
    fn js_elapsed(start: u32) -> f64;
    pub fn js_load_skin(skin: u32, scale: f64, dim: u32) -> u32;
    pub fn js_pen_read(ptr: u32);
    fn js_play(sound: u32, target: u32, volume: f64, pitch: f64, pan: f64) -> f64;
    fn js_sound(cmd: u32, target: u32, volume: f64, pitch: f64, pan: f64);
    fn js_note(kind: u32, a: f64, b: f64, volume: f64, inst: f64);
    fn js_bubble(target: u32, think: u32, ptr: u32, len: u32, right: u32, size: u32);
    fn js_ask(ptr: u32, len: u32, show: u32);
    fn js_date(kind: u32) -> f64;
    fn js_loudness() -> f64;
    fn js_cloud(var: u32);
    fn js_debug(ptr: u32, len: u32);
    fn js_trace(n: f64);
    /// 計測用の時計 (ms)。結果には影響させない
    pub fn js_perf() -> f64;
    /// コンパイルの段階の区切り (計測用)
    pub fn js_mark(stage: u32);
}

pub struct Costume { pub key: V, pub name: String, pub skin: u32 }
pub struct Sound { pub key: V, pub id: u32 }
/// 鳴っている音。同じスプライトの音はクローンと共有で、1つの音は一度に1つしか鳴らない (until: 終わる時刻、wait: 終わるまで鳴らしたか)
#[derive(Clone, Copy)]
pub struct Play { target: u32, until: f64, rate: f64, wait: bool }
pub struct Script { pub func: u32, pub kind: HatKind, pub msg: u32, pub pred: u32, pub edge: u32 }
pub struct Sprite {
    pub name: String, pub costumes: Vec<Costume>, pub sounds: Vec<Sound>, pub scripts: Vec<Script>,
    pub by_msg: Vec<Vec<u32>>, pub clones: Vec<*mut Target>,
    /// (offset, 要素数) 変数とリストの配置
    pub vars: Vec<(u32, bool, u32)>, pub bytes: u32, pub nedge: u32,
    /// 解放されない文字列 → 同名コスチュームの番号 (-1: なし)
    pub by_name: std::collections::HashMap<V, i32, crate::codegen::Fx>,
    /// コスチュームを名前の中身で引く表。大きさは2の累乗で、-1 は空き。初めて引くときに作る
    pub names: Vec<i32>,
}
#[derive(Clone)]
pub struct Pen { pub down: bool, pub hue: f64, pub sat: f64, pub bri: f64, pub tra: f64, pub shade: f64, /// 線に付ける [描く太さ, -, 色 (8ビットずつの RGB), 不透明度]。まとめて読むので、書くときもまとめて書く
    pub ink: [f32; 4], pub size: f64, pub edge: f64,
    /// 0 でなければ、hue, sat, bri, shade はまだこの色 (1<<31 | RGB) から求めていない
    pub col: u32 }
impl Pen {
    /// 太さ1と3の線は、画素の真ん中を通す (edge: ずらす量)。
    /// 高品質ペンや制限を外した作品では太さを0にでき、scratch-render はそれを太さ1で描く (値は0のまま)
    fn resize(&mut self, n: f64) {
        self.size = pen_clamp(n);
        let w = if self.size == 0.0 { 1.0 } else { self.size };
        unsafe { let p = self.ink.as_mut_ptr() as *mut v128; v128_store(p, f32x4_replace_lane::<0>(v128_load(p), w as f32)) }
        self.edge = if w == 1.0 || w == 3.0 { 0.5 } else { 0.0 }
    }
    /// hue, sat, bri, shade を求める
    #[inline]
    pub fn settle(&mut self) { if self.col != 0 { self.settle_slow() } }
    #[inline(never)]
    fn settle_slow(&mut self) {
        let h = to_hsv([self.col >> 16 & 255, self.col >> 8 & 255, self.col & 255].map(|x| x as f64));
        self.hue = h[0] / 360.0 * 100.0; self.sat = h[1] * 100.0; self.bri = h[2] * 100.0; self.shade = self.bri / 2.0;
        self.col = 0;
    }
    pub fn settled(&self) -> Pen { let mut p = self.clone(); p.settle(); p }
    /// 0〜1 の色と不透明度
    pub fn rgba(&self) -> [f64; 4] { let c = self.ink[2].to_bits(); [(c & 255) as f64 / 255.0, (c >> 8 & 255) as f64 / 255.0, (c >> 16 & 255) as f64 / 255.0, 1.0 - self.tra / 100.0] }
}
pub struct Bubble { pub text: V, pub think: bool, pub right: bool, pub w: f64, pub h: f64, pub x: f64, pub y: f64, pub usage: u32 }

#[repr(C)]
pub struct Target {
    pub x: f64, pub y: f64, pub dir: f64, pub size: f64, pub volume: f64,
    pub costume: i32, pub visible: u32,
    pub sprite: u32,
    /// 動かすときに特別な扱いが要るもの (ステージ・ドラッグ中・吹き出しを出している)。odd でまとめて調べるので、4バイトを続けて置く
    pub stage: bool, pub dragging: bool, pub talking: bool, _odd: bool,
    pub style: u8, pub original: bool, pub draggable: bool,
    pub effects: [f64; 7], pub pen: Pen, pub draw: Draw, pub bubble: Bubble,
    pub edge: Vec<u8>, pub threads: Vec<(u32, Th)>, pub pitch: f64, pub pan: f64, pub inst: f64, pub id: u32,
    pub from: Option<Origin>,
}
impl Target {
    #[inline(always)]
    fn odd(&self) -> bool { unsafe { *(&self.stage as *const bool as *const u32) != 0 } }
    #[inline(always)]
    pub fn xy(&self) -> v128 { unsafe { v128_load(&self.x as *const f64 as *const v128) } }
}
/// フレーム補間の出発点 (フレームの始めの見た目)
#[derive(Clone, Copy)]
pub struct Origin { x: f64, y: f64, dir: f64, scale: [f32; 2], costume: i32, ghost: f64 }
pub const VARS: u32 = (std::mem::size_of::<Target>() as u32 + 15) & !15;

#[derive(Clone, Copy, PartialEq)]
pub enum St { Run, Promise, Yield, YieldTick, Done }
pub enum Wait { None, Threads(Vec<Th>), Glide { start: f64, dur: f64, from: (f64, f64), to: (f64, f64), rand: bool }, Timer(f64) }
pub struct Thread {
    pub target: *mut Target, pub func: u32, pub st: St, pub killed: bool, pub listed: bool,
    pub stack: Vec<u64>, pub fp: usize, pub wait: Wait, pub spin: bool, pub deadline: f64, pub kind: u8, pub usage: u32,
}
impl Thread {
    /// 今の手続きの番号と、その中で次に動かす所
    #[inline(always)]
    fn at(&self) -> u64 { unsafe { *self.stack.as_ptr().add(self.fp) } }
}
pub type Th = Rc<UnsafeCell<Thread>>;
#[inline(always)]
fn th(t: &Th) -> &mut Thread { unsafe { &mut *t.get() } }

pub struct Rt {
    pub targets: Vec<*mut Target>, pub exec: Vec<*mut Target>, pub stage: *mut Target,
    pub sprites: Vec<Sprite>, pub skins: Vec<Skin>,
    /// スプライト層の描画順。最下位ビット1は吹き出し
    pub draw_order: Vec<usize>,
    threads: Rc<RefCell<Vec<Th>>>, active: Option<Th>, dead: Vec<*mut Target>,
    pub slots: Vec<u32>, pub table: u32, pub msgs: Vec<String>, pub vars: Vec<VarInfo>,
    over: bool, turbo: bool, msecs: f64, timer: f64, clones: u32, counter: f64, stuck: u32, next_id: u32,
    answer: V, username: V, last_key: V, keys: Vec<V>, pub mouse: (f64, f64, bool),
    /// 当たり判定用のポインタ位置。最初の移動までは画面左上
    point: Option<(f64, f64)>, tempo: f64, usage: u32,
    ask: Vec<(V, Th, *mut Target, bool)>,
    plays: Vec<Play>,
    pub flags: Flags, pub pen_skin: Skin, pub pen_draw: Draw, pub pen: crate::pen::Out,
    /// 当たり判定用に読み出してあるペン画面の版
    pub pen_read: Option<u32>,
    pub cfg: Cfg,
    pub hash: u32, pub trace: bool, out: Vec<f32>, pub rng: [u32; 4], short: bool, by_hand: bool,
    /// 1フレームの周回の数を外から決めるときの、残りの回数
    pub passes: Option<u32>, pub done: u32,
    /// 絵の画素を見る (触れたかを調べる・押されたかを見る) 作品か / 押されたときのハットがあるか
    pub looks: bool, pub clicks: bool,
}
/// 更新要求。線1本ごとに立てるので、1回の書き込みで済むように並べる
#[repr(C, align(4))]
#[derive(Default)]
pub struct Flags { pub redraw: bool, pub pen_used: bool, pub pen_dirty: bool, pub pen_touched: bool }
impl Flags { pub const ALL: Flags = Flags { redraw: true, pen_used: true, pen_dirty: true, pen_touched: true }; }
/// TurboWarp のプロジェクト設定 (_twconfig_)
pub struct Cfg { pub hw: f64, pub hh: f64, pub fencing: bool, pub misc: bool, pub hq: bool, pub clones: f64, pub fps: f64 }
pub struct VarInfo { pub name: String, pub target: u32, pub off: u32, pub list: bool, pub shown: Option<bool>, pub id: String }

static mut R: Option<Rt> = None;
#[inline(always)]
pub fn rt() -> &'static mut Rt { unsafe { (*(&raw mut R)).as_mut().unwrap_unchecked() } }
pub static mut SHADOW: [u64; 1 << 17] = [0; 1 << 17];
pub static mut SHADOW_PTR: u32 = 0;
pub static mut RET: u64 = 0;

#[no_mangle]
pub extern "C" fn alloc(n: u32) -> u32 { unsafe { std::alloc::alloc(Layout::from_size_align_unchecked(n.max(1) as usize, 16)) as u32 } }
#[no_mangle]
pub extern "C" fn free(p: u32, n: u32) { unsafe { std::alloc::dealloc(p as *mut u8, Layout::from_size_align_unchecked(n.max(1) as usize, 16)) } }

/// sfc32。検証時はJS側も同じ列を使う
#[inline]
fn rand32() -> u32 {
    let s = &mut rt().rng;
    let t = s[0].wrapping_add(s[1]).wrapping_add(s[3]);
    s[3] = s[3].wrapping_add(1);
    s[0] = s[1] ^ (s[1] >> 9);
    s[1] = s[2].wrapping_add(s[2] << 3);
    s[2] = s[2].rotate_left(21).wrapping_add(t);
    t
}
pub fn random() -> f64 { if rt().short { return rand32() as f64 / 4294967296.0 } let a = rand32() >> 5; let b = rand32() >> 6; (a as f64 * 67108864.0 + b as f64) / 9007199254740992.0 }

/// 検証用ハッシュ (JS側の実装と同じ)
pub fn hash_f(n: f64) {
    let r = rt();
    if memo::recording() { memo::log_trace(n) }
    unsafe { js_trace(n + 0.0) }
    let b = (n + 0.0).to_bits();
    for w in [b as u32, (b >> 32) as u32] { r.hash = (r.hash ^ w).wrapping_mul(0x9E37_79B1).rotate_left(13) }
}

// ---- 読み込み ----

pub fn new_target(sprite: u32) -> *mut Target {
    let r = rt();
    let s = &r.sprites[sprite as usize];
    unsafe {
        let p = std::alloc::alloc_zeroed(Layout::from_size_align_unchecked(s.bytes as usize, 16)) as *mut Target;
        std::ptr::write(p, Target {
            x: 0.0, y: 0.0, dir: 90.0, size: 100.0, volume: 100.0, costume: 0, visible: 1, sprite, stage: sprite == 0, dragging: false, talking: false, _odd: false, style: 0, original: true, draggable: false,
            effects: [0.0; 7], pen: Pen { down: false, hue: 66.66, sat: 100.0, bri: 100.0, tra: 0.0, shade: 50.0, ink: [1.0, 0.0, f32::from_bits(255 << 16), 1.0], size: 1.0, edge: 0.5, col: 0 },
            draw: Draw::new(), bubble: Bubble { text: EMPTY, think: false, right: true, w: 0.0, h: 0.0, x: 0.0, y: 0.0, usage: 0 },
            edge: vec![0; s.nedge as usize], threads: Vec::new(), pitch: 0.0, pan: 0.0, inst: 0.0, id: r.next_id, from: None,
        });
        r.next_id += 1;
        for &(off, list, _) in &s.vars { if list { *((p as u32 + off) as *mut List) = List::EMPTY } }
        p
    }
}
unsafe fn drop_target(p: *mut Target) {
    let s = &rt().sprites[(*p).sprite as usize];
    for &(off, list, _) in &s.vars { if list { (*((p as u32 + off) as *mut List)).free() } }
    std::ptr::drop_in_place(p);
    std::alloc::dealloc(p as *mut u8, Layout::from_size_align_unchecked(s.bytes as usize, 16));
}

pub fn init() {
    crate::math::init();
    unsafe {
        SHADOW_PTR = &raw const SHADOW as u32;
        let mut pen_skin = Skin::empty();
        pen_skin.w = 480.0; pen_skin.h = 360.0; pen_skin.cx = 240.0; pen_skin.cy = 180.0; pen_skin.iw = 480; pen_skin.ih = 360; pen_skin.cur_scale = 1.0;
        R = Some(Rt {
            targets: Vec::new(), exec: Vec::new(), stage: std::ptr::null_mut(), sprites: Vec::new(), skins: Vec::new(), draw_order: Vec::new(),
            threads: Rc::new(RefCell::new(Vec::new())), active: None, dead: Vec::new(), slots: Vec::new(), table: 0, msgs: Vec::new(), vars: Vec::new(),
            over: false, turbo: false, msecs: 0.0, timer: 0.0, clones: 0, counter: 0.0, stuck: 0, next_id: 1,
            answer: EMPTY, username: EMPTY, last_key: EMPTY, keys: Vec::new(), mouse: (0.0, 0.0, false), point: None, tempo: 60.0, usage: 0, ask: Vec::new(), plays: Vec::new(),
            flags: Flags::default(), pen_skin, pen_draw: Draw::new(), pen: crate::pen::Out::new(), pen_read: None, cfg: Cfg { hw: 240.0, hh: 180.0, fencing: true, misc: true, hq: false, clones: 300.0, fps: 30.0 }, hash: 0, trace: false, out: Vec::new(), rng: [1, 2, 3, 4], short: false, by_hand: false, passes: None, done: 0, looks: false, clicks: false,
        });
    }
}
pub fn configure(j: crate::json::J) {
    let r = rt();
    let c = &mut r.cfg;
    let g = |k: &str| j.get(k).and_then(|x| x.f64());
    let on = |k: &str| j.get(k).map_or(false, |x| x.bool());
    if let Some(f) = g("framerate") { c.fps = if f <= 0.0 { if f < 0.0 { 1.0 } else { 60.0 } } else { f.min(250.0) } }
    r.turbo = on("turbo");
    c.hq = on("hq");
    if let Some(o) = j.get("runtimeOptions") {
        if let Some(m) = o.get("maxClones").and_then(|x| x.f64()) { c.clones = m }
        if let Some(m) = o.get("miscLimits") { c.misc = m.bool() }
        if let Some(m) = o.get("fencing") { c.fencing = m.bool() }
    }
    if let Some(w) = g("width").filter(|&w| w > 0.0) { c.hw = crate::math::round(w) / 2.0 }
    if let Some(h) = g("height").filter(|&h| h > 0.0) { c.hh = crate::math::round(h) / 2.0 }
    let (w, h) = (c.hw * 2.0, c.hh * 2.0);
    let p = &mut r.pen_skin;
    p.w = w; p.h = h; p.cx = (w / 2.0) as f32; p.cy = (h / 2.0) as f32; p.iw = w as i32; p.ih = h as i32;
}
pub fn set_tempo_raw(t: f64) { rt().tempo = t }

// ---- スレッド ----

fn push_thread(t: *mut Target, func: u32) -> Th {
    let r = rt();
    let n = r.slots[func as usize] as usize;
    let mut stack = vec![0u64; n.max(8)];
    stack[0] = func as u64;
    let h: Th = Rc::new(UnsafeCell::new(Thread { target: t, func, st: St::Run, killed: false, listed: true, stack, fp: 0, wait: Wait::None, spin: false, deadline: 0.0, kind: 0, usage: 0 }));
    h
}
fn map_set(t: *mut Target, func: u32, h: &Th) {
    let m = unsafe { &mut (*t).threads };
    match m.iter_mut().find(|x| x.0 == func) { Some(x) => x.1 = h.clone(), None => m.push((func, h.clone())) }
}
fn map_get(t: *mut Target, func: u32) -> Option<Th> { unsafe { (*t).threads.iter().find(|x| x.0 == func).map(|x| x.1.clone()) } }

fn start(t: *mut Target, func: u32, restart: bool, out: &mut Vec<Th>) {
    let r = rt();
    if let Some(old) = map_get(t, func) {
        if restart {
            let h = push_thread(t, func);
            map_set(t, func, &h);
            let mut l = r.threads.borrow_mut();
            match l.iter().position(|x| Rc::ptr_eq(x, &old)) {
                Some(i) => { th(&old).listed = false; l[i] = h.clone(); out.push(h) }
                None => { l.push(old.clone()); out.push(old) }
            }
            return;
        }
        if th(&old).st != St::Done { return }
    }
    let h = push_thread(t, func);
    map_set(t, func, &h);
    r.threads.borrow_mut().push(h.clone());
    out.push(h);
}
fn start_hats(restart: bool, only: Option<*mut Target>, m: impl Fn(&Script) -> bool) -> Vec<Th> {
    let r = rt();
    let mut out = Vec::new();
    let one;
    let list = match only { Some(t) => { one = vec![t]; &one } None => { one = r.exec.clone(); &one } };
    for &t in list.iter().rev() {
        let sp = &r.sprites[unsafe { (*t).sprite } as usize];
        for s in &sp.scripts { if m(s) { start(t, s.func, restart, &mut out) } }
    }
    out
}
fn start_msg(id: u32) -> Vec<Th> {
    let r = rt();
    let mut out = Vec::new();
    for i in (0..r.exec.len()).rev() {
        let t = r.exec[i];
        let sp = &r.sprites[unsafe { (*t).sprite } as usize];
        if let Some(l) = sp.by_msg.get(id as usize) { for &s in l { start(t, sp.scripts[s as usize].func, true, &mut out) } }
    }
    out
}
fn edge_hats(touch: bool) {
    let r = rt();
    let list = r.exec.clone();
    // TurboWarp と同じく、まず対象を集めてから順に条件を評価する
    let mut q: Vec<(*mut Target, &Script)> = Vec::new();
    for &t in list.iter().rev() {
        for s in &r.sprites[unsafe { (*t).sprite } as usize].scripts {
            if s.pred == 0 || matches!(s.kind, HatKind::EdgeTouch) != touch { continue }
            if let Some(o) = map_get(t, s.func) { if th(&o).st != St::Done { continue } }
            q.push((t, s));
        }
    }
    let mut out = Vec::new();
    for (t, s) in q {
        let f: extern "C" fn(u32) -> i32 = unsafe { std::mem::transmute(s.pred as usize) };
        let v = f(t as u32) != 0;
        let e = unsafe { &mut (&mut (*t).edge)[s.edge as usize] };
        let old = *e;
        *e = 1 + v as u8;
        if v && old != 2 { start(t, s.func, false, &mut out) }
    }
}
fn retire(t: &Th) { let t = th(t); t.st = St::Done; }
fn stop_for(t: *mut Target, except: Option<&Th>) {
    let l = rt().threads.clone();
    for h in l.borrow().iter() {
        if except.map_or(false, |e| Rc::ptr_eq(e, h)) { continue }
        if th(h).target == t { th(h).killed = true; retire(h) }
    }
    let r = rt();
    if r.ask.iter().any(|a| a.2 == t) {
        let first = r.ask[0].2 == t;
        r.ask.retain(|a| a.2 != t);
        if first { say_raw(t, EMPTY, false); next_question() }
    }
    // 「終わるまで鳴らす」で鳴らしていた音も止める
    let id = unsafe { (*t).id };
    for i in 0..r.plays.len() {
        let p = &mut r.plays[i];
        if p.target != id || !p.wait { continue }
        p.wait = false;
        unsafe { js_sound(2, id, i as f64, 0.0, 0.0) }
        sound_ends(i as u32, 0.0);
    }
}

/// t は r.active に入れてから呼び、済んだら外す。呼び出し先が r.active を通して書き換えるので、&mut では受け取れない
fn run_thread(t: *mut Thread) {
    let r = rt();
    let t = unsafe { &mut *t };
    memo::reset();
    loop {
        let fp = unsafe { t.stack.as_mut_ptr().add(t.fp) };
        let func = unsafe { *fp } as u32;
        let f: extern "C" fn(u32, u32) -> i32 = unsafe { std::mem::transmute((r.table + func) as usize) };
        match f(fp as u32, t.target as u32) {
            0 => {
                if t.fp == 0 { t.st = St::Done; break }
                t.fp = unsafe { *t.stack.as_ptr().add(t.fp + 1) } as usize;
            }
            1 => break,
            2 => {}
            _ => { t.st = St::Done; break }
        }
        if t.st == St::Done { break }
    }
}
#[no_mangle]
pub extern "C" fn push(_table: u32, func: u32) -> u32 {
    let r = rt();
    let t = th(r.active.as_ref().unwrap());
    let cur = unsafe { *t.stack.as_ptr().add(t.fp) } as u32;
    let at = t.fp + r.slots[cur as usize] as usize;
    let n = r.slots[func as usize] as usize;
    if t.stack.len() < at + n { t.stack.resize((at + n) * 2, 0) }
    t.stack[at..at + n].fill(0);
    t.stack[at] = func as u64;
    t.stack[at + 1] = t.fp as u64;
    t.fp = at;
    unsafe { t.stack.as_mut_ptr().add(at) as u32 }
}

#[no_mangle]
pub extern "C" fn step() {
    disturb_all();
    memo::new_frame();
    let r = rt();
    unsafe { SHADOW_PTR = &raw const SHADOW as u32 }
    let now = unsafe { js_now() };
    let all = r.threads.clone();
    for h in all.borrow().iter() {
        let t = th(h);
        if t.st == St::Promise && t.deadline <= now {
            t.st = St::Run;
            if t.kind == 1 && unsafe { (*t.target).bubble.usage } == t.usage && !t.killed { let k = unsafe { (*t.target).bubble.think }; say_raw(t.target, EMPTY, k) }
            t.kind = 0;
        }
    }
    all.borrow_mut().retain(|h| { if th(h).killed { th(h).listed = false } !th(h).killed });
    for t in std::mem::take(&mut r.dead) { unsafe { drop_target(t) } }
    for &t in &r.targets { unsafe { (*t).threads.clear() } }
    for h in all.borrow().iter() { map_set(th(h).target, th(h).func, h) }
    edge_hats(true);
    edge_hats(false);
    r.flags.redraw = false; r.pen.rest();
    step_threads();
    r.pen.finish();
    if unsafe { GC_FLAG } != 0 { gc() }
}
/// この周で、スレッドの外から見えるものか、続きを動かすのに要るものを変えたかもしれない。生成コードが立てる
pub static mut BUSY: u32 = 0;
/// この周で、スレッドのスタックを書き換えた。1周して元に戻っていることもある
pub static mut SLOT: u32 = 0;
/// スレッドの続きを動かすのに要るものを、1つの数にまとめる
fn threads_hash() -> u64 {
    let r = rt();
    let mut h = 0xcbf29ce484222325u64;
    let mut p = |x: u64| { h = (h.rotate_left(5) ^ x).wrapping_mul(0x9E37_79B9_7F4A_7C15); h ^= h >> 32 };
    for x in r.threads.borrow().iter() {
        let t = th(x);
        p(x.get() as u64); p(t.st as u64 | (t.fp as u64) << 8);
        for &x in &t.stack[..(t.fp + r.slots[t.at() as u32 as usize] as usize).min(t.stack.len())] { p(x) }
    }
    h
}
/// 検査用: 作品の状態を1つの数にまとめる
fn state_hash() -> u64 {
    let r = rt();
    let mut h = 0xcbf29ce484222325u64;
    let mut p = |x: u64| { h = (h ^ x).wrapping_mul(0x100000001b3); h ^= h >> 29; };
    for &t in &r.targets {
        let t = unsafe { &*t };
        p(t as *const Target as u64);
        let pen = t.pen.settled();
        for x in [t.x, t.y, t.dir, t.size, t.volume, t.pitch, t.pan, pen.hue, pen.sat, pen.bri, pen.tra, pen.size, pen.shade].iter().chain(&t.effects) { p(x.to_bits()) }
        for x in [t.costume as u64, t.visible as u64, t.pen.down as u64, t.style as u64, t.bubble.text, t.bubble.usage as u64] { p(x) }
        for &(off, list, _) in &r.sprites[t.sprite as usize].vars {
            let at = t as *const Target as u32 + off;
            if list { let l = unsafe { &*(at as *const List) }; p(l.len as u64); for &v in l.items() { p(v) } } else { p(unsafe { *(at as *const V) }) }
        }
    }
    p(threads_hash());
    for x in r.rng { p(x as u64) }
    for x in &r.draw_order { p(*x as u64) }
    p(r.pen.len() as u64); p(r.timer.to_bits()); p(r.counter.to_bits()); p(r.tempo.to_bits());
    h
}
fn step_threads() {
    let r = rt();
    r.msecs = unsafe { js_now() };
    unsafe { js_elapsed(1) };
    let mut active = usize::MAX;
    let mut first = true;
    r.over = false;
    let end = 750.0 / r.cfg.fps;
    r.done = 0;
    // 回っている間はめったに差し替わらないので、差し替わったときだけ持ち直す
    let mut list = r.threads.clone();
    // スレッドのスタックだけが動いているときに、前と同じ形に戻ったかを見る: (形, そのときの周, 次に控え直す間隔), 調べた回数
    let mut seen: Option<(u64, u32, u32)> = None;
    let mut looked = 0;
    // 検査用: 繰り返しに入ったと判断してからの状態と、周期
    let mut still: Option<(Vec<u64>, u32)> = None;
    while !r.over && active > 0 && !r.threads.borrow().is_empty() && (match r.passes { Some(n) => r.done < n, None => (unsafe { js_elapsed(0) }) < end }) && (r.turbo || !r.flags.redraw) {
        r.done += 1;
        active = 0;
        let mut stopped = false;
        let mut moved = false;
        unsafe { BUSY = 0; SLOT = 0 }
        if !Rc::ptr_eq(&list, &r.threads) { list = r.threads.clone() }
        let mut i = 0;
        // 途中で増えることがあるので、毎回長さを見る
        while let Some(x) = unsafe { &*list.as_ptr() }.get(i) {
            i += 1;
            let p = x.get();
            let t = unsafe { &mut *p };
            match t.st {
                St::Done => { stopped = true; continue }
                St::YieldTick if !first => continue,
                St::Promise => continue,
                _ => {}
            }
            t.st = St::Run;
            let at = (t.fp, t.at());
            // 動いている間は r.active が持っているので、消えない
            r.active = Some(x.clone());
            run_thread(p);
            if unsafe { GC_FLAG } != 0 { gc() }
            let t = unsafe { &mut *p };
            moved |= t.st != St::Run || (t.fp, t.at()) != at;
            if t.st == St::Run { active += 1 }
            if t.st == St::Done { stopped = true }
            r.active = None;
        }
        // 何周かして全く同じ状態に戻ったなら、入力も時刻もフレームの間は同じなので、残りの周も同じことの繰り返しになる
        let mut period = 0;
        if first || stopped || unsafe { BUSY } != 0 { seen = None }
        else if !moved && unsafe { SLOT } == 0 { period = 1 }
        else if looked < 64 {
            looked += 1;
            let h = threads_hash();
            match &mut seen {
                Some((old, at, _)) if *old == h => period = r.done - *at,
                Some((old, at, gap)) => if r.done - *at >= *gap { (*old, *at, *gap) = (h, r.done, *gap * 2) },
                None => seen = Some((h, r.done, 1)),
            }
        }
        if !memo::checking() {
            // 周回の数が決まっているなら、端数だけを回せば終わりの状態になる
            if period > 0 { match r.passes { Some(n) if (n - r.done) % period != 0 => { r.done = n - (n - r.done) % period; seen = None; looked = 64 } Some(n) => { r.done = n; break } None => break } }
        } else if let Some((l, period)) = &mut still {
            let h = state_hash();
            if l.len() >= *period as usize && l[l.len() - *period as usize] != h { memo::complain("繰り返しに入ったはずの周で状態が変わった\n"); break }
            l.push(h);
            if l.len() > *period as usize * 3 + 8 { break }
        } else if period > 0 { still = Some((vec![state_hash()], period)) }
        first = false;
        if stopped {
            r.threads.borrow_mut().retain(|h| {
                let t = th(h);
                if t.st != St::Done { return true }
                t.listed = false;
                unsafe { (*t.target).threads.retain(|x| x.0 != t.func) }
                false
            });
        }
    }
}

#[no_mangle]
pub extern "C" fn green_flag() {
    stop_all();
    let r = rt();
    r.msecs = unsafe { js_now() };
    r.timer = r.msecs;
    for i in 0..r.targets.len() { let t = unsafe { &mut *r.targets[i] }; t.edge.fill(0); clear_effects(t as *mut Target as u32) }
    start_hats(true, None, |s| matches!(s.kind, HatKind::Flag));
}
#[no_mangle]
pub extern "C" fn stop_all() {
    let r = rt();
    for i in 0..r.targets.len() { hide_bubble(r.targets[i]); unsafe { (*r.targets[i]).bubble.text = EMPTY } }
    r.ask.clear();
    unsafe { js_ask(0, 0, 0); js_sound(0, 0, 0.0, 0.0, 0.0) }
    r.plays.clear();
    let ts = r.targets.clone();
    let mut keep = Vec::new();
    for t in ts {
        let tg = unsafe { &mut *t };
        clear_effects(t as u32);
        tg.pitch = 0.0; tg.pan = 0.0;
        if tg.original { keep.push(t) } else { dispose(t) }
    }
    r.targets = keep;
    if let Some(a) = &r.active { th(a).killed = true; retire(a) }
    for h in r.threads.borrow().iter() { th(h).listed = false }
    r.threads = Rc::new(RefCell::new(Vec::new()));
    for &t in &r.targets { unsafe { (*t).threads.clear() } }
}
fn dispose(t: *mut Target) {
    let r = rt();
    hide_bubble(t);
    if unsafe { !(*t).original } { r.clones -= 1 }
    stop_for(t, None);
    r.exec.retain(|&x| x != t);
    r.draw_order.retain(|&x| x != t as usize);
    disturb_all();
    if unsafe { (*t).visible != 0 } { r.flags.redraw = true }
    r.sprites[unsafe { (*t).sprite } as usize].clones.retain(|&x| x != t);
    r.dead.push(t);
}
#[no_mangle]
pub extern "C" fn delete_clone(t: u32) -> i32 {
    let t = t as *mut Target;
    if unsafe { (*t).original } { return 0 }
    let r = rt();
    r.targets.retain(|&x| x != t);
    dispose(t);
    stop_for(t, None);
    1
}
#[no_mangle]
extern "C" fn stop_others(t: u32) { let a = rt().active.clone(); stop_for(t as *mut Target, a.as_ref()) }

#[no_mangle]
extern "C" fn clone(t: u32, v: V) {
    let r = rt();
    let n = to_string(v);
    let src = if n == "_myself_" { t as *mut Target } else { match by_name(&n) { Some(t) => t, None => return } };
    let s = unsafe { &mut *src };
    if r.clones as f64 >= r.cfg.clones || s.stage { return }
    r.clones += 1;
    let p = new_target(s.sprite);
    let c = unsafe { &mut *p };
    c.original = false;
    let sp = &mut r.sprites[s.sprite as usize];
    c.pen = unsafe { (*sp.clones[0]).pen.clone() };
    sp.clones.push(p);
    c.x = s.x; c.y = s.y; c.dir = s.dir; c.draggable = s.draggable; c.visible = s.visible; c.size = s.size; c.costume = s.costume; c.style = s.style;
    c.effects = s.effects; c.edge = s.edge.clone(); c.volume = s.volume_for_clone();
    // 音の効果は、ペンと同じく元のスプライトから引き継ぐ
    (c.pitch, c.pan) = unsafe { ((*sp.clones[0]).pitch, (*sp.clones[0]).pan) };
    for &(off, list, _) in &sp.vars {
        unsafe {
            if list {
                let a = &*((src as u32 + off) as *const List);
                let b = &mut *((p as u32 + off) as *mut List);
                b.reserve(a.len as usize);
                b.len = a.len;
                b.items_mut().copy_from_slice(a.items());
            } else { *((p as u32 + off) as *mut V) = *((src as u32 + off) as *const V) }
        }
    }
    start_hats(false, Some(p), |s| matches!(s.kind, HatKind::Clone));
    update_all(c);
    r.targets.push(p);
    r.exec.push(p);
    r.draw_order.push(p as usize);
    disturb_all();
    // コピー元のすぐ後ろへ
    if let Some(i) = r.draw_order.iter().position(|&x| x == src as usize) { r.draw_order.pop(); r.draw_order.insert(i, p as usize) }
    let pos = r.exec.iter().position(|&x| x == src).map_or(-1, |i| i as i64);
    let old = r.exec.len() as i64 - 1;
    move_exec(p, (pos - old) as f64);
}
impl Target { fn volume_for_clone(&self) -> f64 { 100.0 } }

fn move_exec(t: *mut Target, d: f64) {
    let r = rt();
    let Some(i) = r.exec.iter().position(|&x| x == t) else { return };
    r.exec.remove(i);
    let n = (i as f64 + d).min(r.exec.len() as f64);
    let n = if !(n > 0.0) { 1.min(r.exec.len()) } else { n as usize };
    r.exec.insert(n, t);
}
fn move_draw(t: *mut Target, d: f64, rel: bool) {
    let r = rt();
    if rel && d == 0.0 { return }
    let Some(i) = r.draw_order.iter().position(|&x| x == t as usize) else { return };
    r.draw_order.remove(i);
    disturb_all();
    let n = (if rel { i as f64 + d } else { d }).max(0.0).min(r.draw_order.len() as f64);
    r.draw_order.insert(n as usize, t as usize);
}

/// 定数や短い文字列 → 検索結果の直接写像キャッシュ
pub struct Memo([(V, u32); 64]);
impl Memo {
    pub const fn new() -> Memo { Memo([(0, 0); 64]) }
    #[inline]
    fn get(&mut self, v: V, f: impl FnOnce() -> u32) -> u32 {
        if !stable(v) { return f() }
        let e = &mut self.0[(v.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 58) as usize];
        if e.0 != v { *e = (v, f()) }
        e.1
    }
}
static mut NAME_MEMO: Memo = Memo::new();
static mut MSG_MEMO: Memo = Memo::new();
static mut PARAM_MEMO: Memo = Memo::new();
/// そのキーが押されているか。キーの状態が変わったら空にする
static mut KEY_MEMO: Memo = Memo::new();
/// 名前ではない相手 (1: マウス, 2: 端, 3: でたらめな場所)
static mut PLACE_MEMO: Memo = Memo::new();
fn special(v: V) -> u32 { match &*to_string(v) { "_mouse_" => 1, "_edge_" => 2, "_random_" => 3, _ => 0 } }
/// マウスか、その名前のスプライトの場所
fn where_is(v: V) -> Option<(f64, f64)> {
    if unsafe { (*(&raw mut PLACE_MEMO)).get(v, || special(v)) } == 1 { return Some((mouse_x(), mouse_y())) }
    let t = tg(*rt().sprites[sprite_index(v)?].clones.first()? as u32);
    Some((t.x, t.y))
}
/// その名前のスプライトの番号
fn sprite_index(v: V) -> Option<usize> {
    let i = unsafe { (*(&raw mut NAME_MEMO)).get(v, || { let n = to_string(v); rt().sprites.iter().skip(1).position(|s| s.name == n).map_or(0, |i| i as u32 + 1) }) };
    if i == 0 { None } else { Some(i as usize) }
}
fn by_name(n: &str) -> Option<*mut Target> {
    let r = rt();
    let i = r.sprites.iter().skip(1).position(|s| s.name == n)? + 1;
    r.sprites[i].clones.first().copied()
}

// ---- GC ----

static mut GCS: u32 = 0;
pub fn gc_count() -> u32 { unsafe { GCS } }
#[no_mangle]
pub extern "C" fn gc() {
    let r = rt();
    unsafe { GCS = GCS.wrapping_add(1) }
    unsafe {
        for &t in r.targets.iter().chain(&r.dead) {
            for &(off, list, ty) in &r.sprites[(*t).sprite as usize].vars {
                if ty & ir::STR as u32 == 0 { continue }
                let p = t as u32 + off;
                if list { for &v in (*(p as *const List)).items() { mark(v) } } else { mark(*(p as *const V)) }
            }
            mark((*t).bubble.text);
        }
        for h in r.threads.borrow().iter().chain(r.active.iter()) { for &v in &th(h).stack { mark(v) } }
        let mut p = &raw const SHADOW as u32;
        while p < SHADOW_PTR { mark(*(p as *const V)); p += 8 }
        for v in [r.answer, r.username, r.last_key, RET] { mark(v) }
        for &k in &r.keys { mark(k) }
        memo::mark_all();
        for a in &r.ask { mark(a.0) }
    }
    sweep();
}

// ---- 値の演算 ----
macro_rules! ex { ($($n:ident($($a:ident: $t:ty),*) $(-> $r:ty)? $b:block)*) => { $(#[no_mangle] pub extern "C" fn $n($($a: $t),*) $(-> $r)? $b)* } }
#[cfg(feature = "native")]
#[path = "fast.rs"]
pub mod fast;
type T = u32;
#[inline(always)]
fn tg(t: T) -> &'static mut Target { unsafe { &mut *(t as *mut Target) } }
#[inline(always)]
fn ls(l: u32) -> &'static mut List { unsafe { &mut *(l as *mut List) } }

mod math_x {
    use crate::math;
    macro_rules! mx { ($($e:literal $n:ident($($a:ident),*) $b:expr;)*) => { $(#[export_name = $e] extern "C" fn $n($($a: f64),*) -> f64 { $b })* } }
    mx! {
        "fmod" xfmod(a, b) math::modulo(a, b);
        "sin" xsin(a) math::sin(a);
        "cos" xcos(a) math::cos(a);
        "tan" xtan(a) math::tan(a);
    }
    #[export_name = "random"]
    extern "C" fn xrandom(a: u64, b: u64) -> f64 { super::random_block(a, b) }
}
fn mouse_round(n: f64) -> f64 { if rt().cfg.misc { crate::math::round(n) } else { crate::math::round(n * 1000.0) / 1000.0 } }
fn is_int(v: V) -> bool {
    if is_str(v) { let mut t = Tmp::new(); let c = view(v, &mut t); return !(0..c.len()).any(|i| c.at(i) == b'.' as u16) }
    if tag(v) == T_BOOL { return true }
    f(v) != f(v) || f(v) == f(v).floor()
}
#[no_mangle]
extern "C" fn random_int(x: f64, y: f64) -> f64 {
    let (lo, hi) = if x <= y { (x, y) } else { (y, x) };
    if lo == hi { lo } else { lo + (random() * (hi + 1.0 - lo)).floor() }
}
#[no_mangle]
extern "C" fn random_float(x: f64, y: f64) -> f64 {
    let (lo, hi) = if x <= y { (x, y) } else { (y, x) };
    if lo == hi { lo } else { random() * (hi - lo) + lo }
}
#[export_name = "eq_n"]
extern "C" fn xeq_n(v: V, n: f64) -> i32 { eq_num(v, n) as i32 }
#[no_mangle]
extern "C" fn eq_s(a: V, b: V) -> i32 { eq_str(a, b) as i32 }
fn random_block(a: V, b: V) -> f64 {
    let (x, y) = (to_num(a), to_num(b));
    let (lo, hi) = if x <= y { (x, y) } else { (y, x) };
    if lo == hi { return lo }
    if is_int(a) && is_int(b) { lo + (random() * (hi + 1.0 - lo)).floor() } else { random() * (hi - lo) + lo }
}
fn date(k: u32) -> f64 { unsafe { js_date(k) } }

#[no_mangle]
extern "C" fn tonum(v: V) -> f64 {
    #[cfg(feature = "native")]
    return fast::read(v);
    #[cfg(not(feature = "native"))]
    to_num(v)
}
ex! {
    tobool(v: V) -> i32 { to_bool(v) as i32 }
    list_get(l: u32, i: V) -> V { let l = ls(l); match l.index(i, l.len) { Some(i) => l.items()[i], None => EMPTY } }
    list_get_num(l: u32, i: V) -> f64 { to_num(list_get(l, i)) }
    list_set(l: u32, i: V, v: V) { let l = ls(l); if let Some(i) = l.index(i, l.len) { l.items_mut()[i] = v } }
    list_add(l: u32, v: V) { ls(l).push(v) }
    list_ins(l: u32, i: V, v: V) { let l = ls(l); if let Some(i) = l.index(i, l.len + 1) { l.insert(i, v) } }
    list_del(l: u32, i: V) {
        let l = ls(l);
        if is_str(i) && str_eq(view(i, &mut Tmp::new()), Chars::L(b"all")) { l.len = 0; return }
        if let Some(i) = l.index(i, l.len) { l.remove(i) }
    }
    list_clear(l: u32) { let l = ls(l); if l.cap > 1 << 16 { l.free() } else { l.len = 0 } }
    list_has(l: u32, v: V) -> i32 { (ls(l).find(v) >= 0) as i32 }
    list_find(l: u32, v: V) -> i32 { ls(l).find(v) + 1 }
    list_text(l: u32) -> V { ls(l).contents() }
    now() -> f64 { rt().msecs }
    wait_begin() -> f64 { rt().flags.redraw = true; rt().msecs }
    is_stuck() -> i32 {
        let r = rt();
        r.stuck += 1;
        if r.stuck == 100 { r.stuck = 0; return unsafe { js_elapsed(0) > 500.0 } as i32 }
        0
    }
    // 終わらないループの見張り (host::guard_loops)。生成コードが 1024 周に1回呼ぶ
    watch_loop() { unsafe { if js_elapsed(0) > crate::host::LOOP_LIMIT { core::arch::wasm32::unreachable() } } }
    // ワープ中の待ち。TurboWarp は500ms空回りしてから抜けるので、この周で今のステップを終える
    stuck() { rt().over = true }
    cloud(v: u32) { unsafe { js_cloud(v) } }
    last_key() -> V { rt().last_key }
    backdrop_name() -> V { let s = tg(rt().stage as u32); rt().sprites[0].costumes[s.costume as usize].key }
    costume_name(t: T) -> V { let s = tg(t); rt().sprites[s.sprite as usize].costumes[s.costume as usize].key }
    answer() -> V { rt().answer }
    username() -> V { rt().username }
    timer() -> f64 { (rt().msecs - rt().timer) / 1000.0 }
    reset_timer() { rt().timer = rt().msecs }
    mouse_x() -> f64 { mouse_round(rt().mouse.0) }
    mouse_y() -> f64 { mouse_round(rt().mouse.1) }
    mouse_down() -> i32 { rt().mouse.2 as i32 }
    days2000() -> f64 { (unsafe { js_now() } - 946684800000.0) / 86400000.0 }
    loudness() -> f64 { unsafe { js_loudness() } }
    counter() -> f64 { rt().counter }
    clear_counter() { rt().counter = 0.0 }
    incr_counter() { rt().counter += 1.0 }
    current(k: f64) -> f64 { date(k as u32) }
    tempo() -> f64 { rt().tempo }
    distance(t: T, v: V) -> f64 {
        let s = tg(t);
        if s.stage { return 10000.0 }
        let (x, y) = match where_is(v) { Some(p) => p, None => return 10000.0 };
        let (dx, dy) = (s.x - x, s.y - y);
        (dx * dx + dy * dy).sqrt()
    }
    key_down(v: V) -> i32 {
        unsafe { (*(&raw mut KEY_MEMO)).get(v, || {
            let r = rt();
            if is_str(v) && to_string(v) == "any" { return !r.keys.is_empty() as u32 }
            let k = key_arg(v);
            r.keys.iter().any(|&x| same(x, k)) as u32
        }) as i32 }
    }
    touching(t: T, v: V) -> i32 {
        let s = tg(t);
        let r = rt();
        if let Some(i) = sprite_index(v) {
            let l = &r.sprites[i].clones;
            if l.iter().any(|&c| tg(c as u32).dragging) { let l: Vec<_> = l.iter().copied().filter(|&c| !tg(c as u32).dragging).collect(); return touching_sprites(s, &l) as i32 }
            return touching_sprites(s, l) as i32;
        }
        let what = unsafe { (*(&raw mut PLACE_MEMO)).get(v, || special(v)) };
        (match what {
            1 => { let (x, y) = r.point.unwrap_or((-r.cfg.hw, r.cfg.hh)); touching_point(s, x.floor(), y.ceil()) }
            2 => { let b = exact_bounds(s, false); let c = &r.cfg; b.l < -c.hw || b.r > c.hw || b.t > c.hh || b.b < -c.hh }
            _ => false,
        }) as i32
    }
    color_touching(t: T, a: V, b: V) -> i32 { touching_color(tg(t), rgb(a), Some(rgb(b))) as i32 }
    sensing_of(p: V, o: V) -> V {
        let r = rt();
        let n = to_string(o);
        let t = if n == "_stage_" { r.stage } else { match by_name(&n) { Some(t) => t, None => return num(0.0) } };
        let s = tg(t as u32);
        let p = to_string(p);
        let cn = || r.sprites[s.sprite as usize].costumes[s.costume as usize].key;
        match (&*p, s.stage) {
            ("background #" | "backdrop #", true) | ("costume #", false) => return num(s.costume as f64 + 1.0),
            ("backdrop name", true) | ("costume name", false) => return cn(),
            ("volume", _) => return num(s.volume),
            ("x position", false) => return num(s.x), ("y position", false) => return num(s.y),
            ("direction", false) => return num(s.dir), ("size", false) => return num(s.size),
            _ => {}
        }
        for v in &r.vars { if v.target == s.sprite && !v.list && v.name == p { return unsafe { *((t as u32 + v.off) as *const V) } } }
        num(0.0)
    }
    show_var(v: f64, on: i32) { rt().vars[v as usize].shown = Some(on != 0) }
}
#[export_name = "eq"]
extern "C" fn xeq(a: V, b: V) -> i32 { eq(a, b) as i32 }
#[export_name = "lt"]
extern "C" fn xlt(a: V, b: V) -> i32 { lt(a, b) as i32 }
#[export_name = "join"]
extern "C" fn xjoin(a: V, b: V) -> V { join(a, b) }
#[export_name = "letter"]
extern "C" fn xletter(i: f64, s: V) -> V { letter(i as i32, s) }
#[no_mangle]
extern "C" fn letter2(i: f64, a: V, b: V) -> V {
    let i = i as i32;
    let n = length(a) as i32;
    if i <= n { letter(i, a) } else { letter(i - n, b) }
}
#[export_name = "length"]
extern "C" fn xlength(s: V) -> f64 { length(s) as f64 }
#[export_name = "contains"]
extern "C" fn xcontains(a: V, b: V) -> i32 { contains(a, b) as i32 }
#[export_name = "touching_color"]
extern "C" fn xtouching_color(t: T, a: V) -> i32 {
    let v = touching_color(tg(t), rgb(a), None) as i32;
    if rt().trace {
        let (t, c) = (tg(t), rgb(a));
        let n = |x: f64| to_string(num(x + 0.0));
        let s = format!("{},{},{},{},{},{},{},{},{}", rt().sprites[t.sprite as usize].name, n(t.x), n(t.y), n(t.size), t.costume, c[0], c[1], c[2], v);
        unsafe { js_debug(s.as_ptr() as u32, s.len() as u32) }
    }
    v
}

fn key_arg(v: V) -> V {
    if is_num(v) {
        let n = f(v);
        if (48.0..=90.0).contains(&n) && n.fract() == 0.0 { return latin(&[n as u8]) }
        match n as i32 { 32 => return string("space"), 37 => return string("left arrow"), 38 => return string("up arrow"), 39 => return string("right arrow"), 40 => return string("down arrow"), _ => {} }
    }
    let s = to_string(v);
    const NAMES: [&str; 18] = ["space", "left arrow", "up arrow", "right arrow", "down arrow", "enter", "backspace", "delete", "shift", "caps lock", "scroll lock", "control", "escape", "insert", "home", "end", "page up", "page down"];
    if NAMES.contains(&&*s) { return string(&s) }
    match s.chars().next() {
        Some(' ') => string("space"), Some('\r') => string("enter"), Some('\u{1b}') => string("escape"),
        Some(c) => string(&c.to_uppercase().collect::<String>()), None => EMPTY,
    }
}
/// "#rrggbb" / "#rgb"。parseInt と同じく読める所まで読む
fn hex(v: V) -> Option<[u8; 3]> {
    let mut t = Tmp::new();
    let c = view(v, &mut t);
    let (mut n, mut k) = (0u32, 0);
    while k + 1 < c.len() {
        let Some(d) = char::from_u32(c.at(k + 1) as u32).and_then(|c| c.to_digit(16)) else { break };
        n = n << 4 | d;
        k += 1;
    }
    if k == 0 { return None }
    match c.len() {
        7 => Some([(n >> 16) as u8, (n >> 8) as u8, n as u8]),
        4 => Some([(n >> 8 & 15) as u8 * 17, (n >> 4 & 15) as u8 * 17, (n & 15) as u8 * 17]),
        _ => None,
    }
}
#[inline]
fn is_hex(v: V) -> bool { is_str(v) && v != EMPTY && if tag(v) == T_INL { v as u8 == b'#' } else { view(v, &mut Tmp::new()).at(0) == b'#' as u16 } }
fn rgb(v: V) -> [u8; 3] {
    if is_hex(v) { return hex(v).unwrap_or([0; 3]) }
    let n = crate::math::to_i32(to_num(v));
    [(n >> 16) as u8, (n >> 8) as u8, n as u8]
}

// ---- 待ち ----

fn cur() -> &'static mut Thread { let t = rt().active.as_ref().unwrap(); unsafe { &mut *t.get() } }
fn wait_threads(l: &[Th]) -> i32 {
    if !l.iter().any(|t| th(t).listed) { return 0 }
    let waiting = |t: &Th| { let t = th(t); !t.listed || t.st == St::Promise || t.st == St::YieldTick || t.st == St::Done };
    if l.iter().all(waiting) { cur().st = St::YieldTick }
    1
}
fn msg_id(v: V) -> Option<u32> {
    let i = unsafe { (*(&raw mut MSG_MEMO)).get(v, || { let s = to_string(v).to_uppercase(); rt().msgs.iter().position(|m| *m == s).map_or(u32::MAX, |i| i as u32) }) };
    if i == u32::MAX { None } else { Some(i) }
}
/// ワープ中 (spin) は、終わるか 500ms 経つまで、その場で待ち続ける
fn poll_with(w: Wait, spin: bool) -> i32 { let c = cur(); c.wait = w; c.spin = spin; if spin { poll(c.target as u32) } else { 1 } }
/// 音量などの設定は、制限ありなら次のステップまで待つ
fn misc_wait() -> i32 { if rt().cfg.misc { promise(0.0, 0) } else { rt().flags.redraw = true; 0 } }
fn promise(deadline: f64, kind: u8) -> i32 { let c = cur(); c.st = St::Promise; c.deadline = deadline; c.kind = kind; 1 }
fn poll_once(t: T) -> i32 {
    let c = cur();
    let r = match &c.wait {
        Wait::None => 0,
        Wait::Threads(l) => wait_threads(l),
        Wait::Timer(e) => (unsafe { js_now() } < *e) as i32,
        &Wait::Glide { start, dur, from, to, rand } => {
            if rand { random(); random(); }
            let e = unsafe { js_now() } - start;
            if e < dur * 1000.0 {
                let k = e / (dur * 1000.0);
                set_xy(tg(t), from.0 + k * (to.0 - from.0), from.1 + k * (to.1 - from.1));
                1
            } else { set_xy(tg(t), to.0, to.1); 0 }
        }
    };
    if r == 0 || !matches!(c.wait, Wait::Threads(_)) { unsafe { BUSY = 1 } }
    if r == 0 { c.wait = Wait::None }
    r
}
ex! {
    poll(t: T) -> i32 {
        let r = poll_once(t);
        if r == 0 || !cur().spin { return r }
        loop { if poll_once(t) == 0 { return 0 } if is_stuck() != 0 { return 1 } }
    }
    broadcast(v: V) { if let Some(m) = msg_id(v) { start_msg(m); } }
    broadcast_wait(v: V) -> i32 {
        let Some(m) = msg_id(v) else { return 0 };
        let l = start_msg(m);
        let w = wait_threads(&l);
        if w == 1 { poll_with(Wait::Threads(l), false); }
        w
    }
    backdrop_wait(v: V) -> i32 {
        let l = backdrop(v);
        let w = wait_threads(&l);
        if w == 1 { poll_with(Wait::Threads(l), false); }
        w
    }
    glide(t: T, s: f64, x: f64, y: f64, warp: i32) -> i32 { glide_start(t, s, (x, y), false, warp != 0) }
    glide_to(t: T, s: f64, v: V, warp: i32) -> i32 {
        let Some(p) = target_xy(v) else { return 0 };
        glide_start(t, s, p, to_string(v) == "_random_", warp != 0)
    }
    say_secs(t: T, v: V, s: f64) -> i32 { bubble_for(t, v, s, false) }
    think_secs(t: T, v: V, s: f64) -> i32 { bubble_for(t, v, s, true) }
    ask(t: T, v: V) -> i32 {
        let r = rt();
        let s = tg(t);
        r.ask.push((to_str(v), r.active.clone().unwrap(), s, s.visible != 0 && !s.stage));
        promise(f64::INFINITY, 2);
        if r.ask.len() == 1 { next_question() }
        1
    }
    play(t: T, v: V) { play_sound(tg(t), v, false); }
    play_wait(t: T, v: V) -> i32 {
        let Some((id, until)) = play_sound(tg(t), v, true) else { return 0 };
        cur().usage = id;
        promise(until, 3)
    }
    set_volume(t: T, v: f64) -> i32 { let s = tg(t); let v = v.max(0.0).min(100.0); if s.volume.to_bits() != v.to_bits() { s.volume = v; unsafe { BUSY = 1 } sync_sound(s) } misc_wait() }
    change_volume(t: T, v: f64) -> i32 { let n = tg(t).volume + v; set_volume(t, n) }
    sound_effect(t: T, k: f64, v: f64, add: i32) -> i32 {
        let s = tg(t);
        let (p, lim) = if k == 0.0 { (&mut s.pitch, if rt().cfg.misc { 360.0 } else { 1000.0 }) } else { (&mut s.pan, 100.0) };
        let n = (if add != 0 { *p + v } else { v }).max(-lim).min(lim);
        if p.to_bits() != n.to_bits() { *p = n; unsafe { BUSY = 1 } sync_sound(s) }
        misc_wait()
    }
    clear_sound_effects(t: T) { let s = tg(t); s.pitch = 0.0; s.pan = 0.0; sync_sound(s) }
    stop_sounds() {
        unsafe { js_sound(0, 0, 0.0, 0.0, 0.0) }
        for id in 0..rt().plays.len() { sound_ends(id as u32, 0.0) }
    }
    play_drum(n: f64, b: f64, warp: i32) -> i32 { note(0, n, b, warp != 0) }
    play_note(n: f64, b: f64, warp: i32) -> i32 { let b2 = b.max(0.0).min(100.0); if b2 == 0.0 { return 0 } note(1, n.max(0.0).min(130.0), b, warp != 0) }
    rest(b: f64, warp: i32) -> i32 { note(2, 0.0, b, warp != 0) }
    instrument(n: f64) { let t = cur().target; tg(t as u32).inst = n }
    set_tempo(n: f64, add: i32) { let r = rt(); r.tempo = (if add != 0 { r.tempo + n } else { n }).max(20.0).min(500.0) }
}
fn note(k: u32, n: f64, b: f64, warp: bool) -> i32 {
    let s = tg(cur().target as u32);
    let secs = 60.0 / rt().tempo * b.max(0.0).min(100.0);
    if k < 2 { unsafe { js_note(k, n, secs, s.volume, s.inst) } }
    poll_with(Wait::Timer(unsafe { js_now() } + secs * 1000.0), warp)
}
fn glide_start(t: T, s: f64, to: (f64, f64), rand: bool, warp: bool) -> i32 {
    if s <= 0.0 { set_xy(tg(t), to.0, to.1); return 0 }
    poll_with(Wait::Glide { start: unsafe { js_now() }, dur: s, from: (tg(t).x, tg(t).y), to, rand }, warp)
}
/// 音 id の終わりが until に変わった。「終わるまで鳴らす」で待っているスクリプトにも伝える
fn sound_ends(id: u32, until: f64) {
    let r = rt();
    if let Some(p) = r.plays.get_mut(id as usize) { p.until = until }
    for h in r.threads.borrow().iter() { let t = th(h); if t.st == St::Promise && t.kind == 3 && t.usage == id { t.deadline = until } }
}
/// 鳴らした音の番号と、終わる時刻
fn play_sound(s: &mut Target, v: V, wait: bool) -> Option<(u32, f64)> {
    let l = &rt().sprites[s.sprite as usize].sounds;
    if l.is_empty() { return None }
    let named = if is_str(v) { l.iter().position(|x| same(x.key, v)) } else { None };
    let i = match named {
        Some(i) => i,
        None => {
            let d: String = to_string(v).trim_start().chars().enumerate().take_while(|(i, c)| c.is_ascii_digit() || (*i == 0 && *c == '-')).map(|x| x.1).collect();
            match d.parse::<f64>() { Ok(k) => (k - 1.0).rem_euclid(l.len() as f64) as usize, Err(_) => return None }
        }
    };
    let id = l[i].id;
    let d = unsafe { js_play(id, s.id, s.volume, s.pitch, s.pan) };
    if d <= 0.0 { return None }
    // 同じ音を鳴らし直すと、前の音はそこで終わる
    sound_ends(id, 0.0);
    let (r, until) = (rt(), unsafe { js_now() } + d * 1000.0);
    if r.plays.len() <= id as usize { r.plays.resize(id as usize + 1, Play { target: 0, until: 0.0, rate: 1.0, wait: false }) }
    r.plays[id as usize] = Play { target: s.id, until, rate: sound_rate(s.pitch), wait };
    Some((id, until))
}
fn sound_rate(pitch: f64) -> f64 { (pitch / 120.0).exp2() }
fn sync_sound(s: &Target) {
    unsafe { js_sound(1, s.id, s.volume, s.pitch, s.pan) }
    // 高さが変わると、残りの長さも変わる
    let (now, rate) = (unsafe { js_now() }, sound_rate(s.pitch));
    for id in 0..rt().plays.len() {
        let p = &mut rt().plays[id];
        if p.target != s.id || p.until <= now || p.rate == rate { continue }
        let until = now + (p.until - now) * p.rate / rate;
        p.rate = rate;
        sound_ends(id as u32, until);
    }
}

fn next_question() {
    let r = rt();
    match r.ask.first() {
        Some(&(q, _, t, vis)) => {
            if vis { say_raw(t, q, false) }
            send_text(if vis { EMPTY } else { q }, |p, n| unsafe { js_ask(p, n, 1) });
        }
        None => unsafe { js_ask(0, 0, 0) },
    }
}
fn send_text(v: V, f: impl FnOnce(u32, u32)) { let s = to_string(v); f(s.as_ptr() as u32, s.len() as u32) }
pub fn text_in(p: u32, n: u32) -> V {
    let s = unsafe { std::slice::from_raw_parts(p as *const u8, n as usize) };
    let v = string(&String::from_utf8_lossy(s));
    free(p, n);
    v
}
#[no_mangle]
extern "C" fn on_answer(p: u32, n: u32) {
    let r = rt();
    r.answer = text_in(p, n);
    if r.ask.is_empty() { return }
    let (_, h, t, vis) = r.ask.remove(0);
    if vis { say_raw(t, EMPTY, false) }
    th(&h).deadline = 0.0;
    next_question();
}
#[no_mangle]
extern "C" fn set_username(p: u32, n: u32) { rt().username = text_in(p, n) }
/// key: スクラッチのキー名 (小文字のまま)
#[no_mangle]
extern "C" fn on_key(p: u32, n: u32, down: u32) {
    let r = rt();
    let raw = text_in(p, n);
    unsafe { memo::INPUT += 1; KEY_MEMO = Memo::new() }
    let name = to_string(raw);
    let k = if name.encode_utf16().count() == 1 { string(&name.to_uppercase()) } else { raw };
    if down != 0 {
        r.last_key = raw;
        let up = to_string(k).to_uppercase();
        start_hats(false, None, |s| matches!(&s.kind, HatKind::Key(x) if *x == up));
        start_hats(false, None, |s| matches!(&s.kind, HatKind::Key(x) if x == "ANY"));
        if !r.keys.iter().any(|&x| same(x, k)) { r.keys.push(k) }
    } else { r.keys.retain(|&x| !same(x, k)) }
}
#[no_mangle]
extern "C" fn on_mouse(x: f64, y: f64, down: u32, inside: u32) {
    let r = rt();
    let was = r.mouse.2;
    // 「マウスのポインターに触れた」は、ステージの外に出たままの位置で調べる
    let at = Some((x, y));
    let (x, y) = (x.min(r.cfg.hw).max(-r.cfg.hw), y.min(r.cfg.hh).max(-r.cfg.hh));
    if r.mouse != (x, y, down != 0) || r.point != at { unsafe { memo::INPUT += 1 } }
    r.mouse = (x, y, down != 0);
    r.point = at;
    for i in 0..r.targets.len() {
        let t = tg(r.targets[i] as u32);
        if t.dragging && !r.by_hand { if down == 0 { t.dragging = false } else { drag(t, x, y) } }
    }
    if was == (down != 0) || inside == 0 { return }
    // 押されて動くものが1つも無ければ、何を押したかを調べなくてよい
    if !r.clicks && !r.targets.iter().any(|&t| tg(t as u32).draggable) { return }
    let hit = pick_target(x, y);
    let t = tg(hit as u32);
    if t.draggable && down != 0 && !r.by_hand { t.dragging = true }
    if t.draggable != (down != 0) {
        start_hats(true, Some(hit), |s| matches!(s.kind, HatKind::Click));
        start_hats(true, Some(hit), |s| matches!(s.kind, HatKind::StageClick));
    }
}
/// その位置に見えている一番手前のスプライト (無ければステージ)
pub fn pick_target(x: f64, y: f64) -> *mut Target {
    let r = rt();
    let (px, py) = (x.floor(), y.ceil());
    for &d in r.draw_order.iter().rev() {
        if d & 1 == 1 { continue }
        let t = tg(d as u32);
        if t.visible != 0 && t.effects[6] < 100.0 && fast_bounds(t).hits(&Rect { l: px, r: px, b: py, t: py }) && prepare(t).touch(px, py) { return t }
    }
    r.stage
}
/// 車輪を回した。上下の矢印キーのハットだけが動く
#[no_mangle]
extern "C" fn on_wheel(dy: f64) {
    let k = if dy < 0.0 { "UP ARROW" } else if dy > 0.0 { "DOWN ARROW" } else { return };
    start_hats(false, None, |s| matches!(&s.kind, HatKind::Key(x) if x == k));
}
/// 1フレームの周回の数を決める。時間では打ち切らなくなる
/// 検査用: 全ての色で convert が to_hsv と to_rgb を続けたものと同じかを確かめ、違った数を返す
#[no_mangle]
extern "C" fn check_colors() -> u32 {
    (0..1u32 << 24).filter(|&k| {
        let h = to_hsv([k >> 16 & 255, k >> 8 & 255, k & 255].map(|x| x as f64));
        let (hue, sat, bri) = (h[0] / 360.0 * 100.0, h[1] * 100.0, h[2] * 100.0);
        convert(k) != pack(to_rgb(hue * 360.0 / 100.0, sat / 100.0, bri / 100.0))
    }).count() as u32
}
#[no_mangle]
extern "C" fn set_passes(n: u32) { rt().passes = Some(n) }
#[no_mangle]
extern "C" fn passes() -> u32 { rt().done }
/// 触れたか・押されたかを調べるのに要りそうな絵: [[絵の番号, 大きさ], ...]。見えているものの今のコスチュームから先に
#[no_mangle]
extern "C" fn looks() -> u32 {
    let r = rt();
    let mut l: Vec<(u32, f64)> = Vec::new();
    let mut done = std::collections::HashSet::new();
    if r.looks || r.clicks {
        // SVG は大きさを変えると読み直しになるので、今の大きさが済んだら、小さい絵は拡大したものも用意する
        for (all, zoom) in [(false, 1.0), (true, 1.0), (false, 2.0), (false, 4.0), (true, 2.0), (true, 4.0), (true, 8.0), (true, 16.0)] {
            for &t in &r.targets {
                let t = unsafe { &*t };
                if t.stage || !all && t.visible == 0 { continue }
                for (i, c) in r.sprites[t.sprite as usize].costumes.iter().enumerate() {
                    if !all && i as i32 != t.costume { continue }
                    let s = &r.skins[c.skin as usize];
                    let k = if s.svg { s.mip([t.size as f32; 2]) as f64 * zoom } else { 1.0 };
                    if s.w <= 0.0 || zoom > 1.0 && (!s.svg || s.w as f64 * s.h as f64 * k * k > 65536.0) { continue }
                    if done.insert((c.skin, k.to_bits())) { l.push((c.skin, k)) }
                }
            }
        }
    }
    crate::out(format!("[{}]", l.iter().map(|x| format!("[{},{}]", x.0, x.1)).collect::<Vec<_>>().join(",")).into_bytes())
}
/// 組み込む側がドラッグを受け持つ (掴む・動かす・離す)。on_mouse は動かさなくなる
#[no_mangle]
extern "C" fn drag_start(x: f64, y: f64) -> u32 {
    let r = rt();
    r.by_hand = true;
    let p = pick_target(x, y);
    let t = tg(p as u32);
    if t.stage || !t.draggable { return 0 }
    move_draw(p, f64::INFINITY, false); move_exec(p, f64::INFINITY);
    t.dragging = true;
    p as u32
}
#[no_mangle]
extern "C" fn drag_to(t: u32, x: f64, y: f64) { if rt().targets.contains(&(t as *mut Target)) { drag(tg(t), x, y) } }
/// 掴んだものの位置 (x, y) の置き場所
#[no_mangle]
extern "C" fn drag_at(t: u32) -> u32 { &raw const tg(t).x as u32 }
#[no_mangle]
extern "C" fn drag_end(t: u32) { if rt().targets.contains(&(t as *mut Target)) { tg(t).dragging = false } }
#[no_mangle]
extern "C" fn drag_by_hand() { rt().by_hand = true }
fn drag(t: &mut Target, x: f64, y: f64) { t.dragging = false; let p = t.pen.down; t.pen.down = false; set_xy(t, x, y); t.pen.down = p; t.dragging = true }

// ---- 動きと見た目 ----

#[inline]
fn set_xy(t: &mut Target, x: f64, y: f64) {
    if t.odd() { return set_xy_odd(t, x, y) }
    let r = rt();
    let (x, y) = if r.cfg.fencing { fence(t, x, y) } else { (x, y) };
    // x, y はまとめて書く。別々に書いてすぐまとめて読むと、CPU が待たされる
    let to = f64x2(x, y);
    // 線を引けば更新要求も立つ
    if t.pen.down { r.pen.line(&t.pen, t.xy(), to) } else if t.visible != 0 { r.flags.redraw = true }
    unsafe { v128_store(&mut t.x as *mut f64 as *mut v128, to) }
    disturb(t);
}
#[inline(never)]
fn set_xy_odd(t: &mut Target, x: f64, y: f64) {
    if t.stage || t.dragging { return }
    t.talking = false;
    set_xy(t, x, y);
    t.talking = true;
    if t.visible != 0 { place_bubble(t) }
}
/// 記録しておいたペン出力をもう一度出す
pub fn emit_again(o: memo::Out, v: &[f32]) {
    let r = rt();
    match o {
        memo::Out::Clear => { if memo::recording() { memo::log_clear() } r.pen.clear() }
        memo::Out::Lines => r.pen.extend(false, v),
        memo::Out::Stamps => r.pen.extend(true, v),
    }
}
pub fn take_flags() -> (bool, bool) { let r = rt(); let f = (r.flags.redraw, r.flags.pen_dirty && r.flags.pen_touched); r.flags.redraw = false; r.flags.pen_touched = false; r.pen.rest(); f }
/// 画面の更新要求と、ペンを使ったかを足し込む
pub fn add_flags(redraw: bool, pen: bool) { let r = rt(); r.flags.redraw |= redraw; if pen { r.flags.pen_used = true; r.flags.pen_dirty = true; r.flags.pen_touched = true } }
/// 位置・向き・大きさなどを直接書き換えた後、描画用の値を作り直す
pub fn rederive(t: &mut Target) {
    disturb(t);
    t.draw.hull_dirty = true;
    update_scale(t);
    t.draw.reshaped();
}
fn update_scale(t: &mut Target) {
    let (d, sx) = match t.style { 0 => (t.dir, t.size), 1 => (90.0, if t.dir < 0.0 { -t.size } else { t.size }), _ => (90.0, t.size) };
    let s = [sx as f32, t.size as f32];
    if t.draw.dir != d || t.draw.scale != s { t.draw.dir = d; t.draw.scale = s; t.draw.reshaped(); disturb(t) }
}
fn visual(t: &mut Target) { disturb(t); if t.visible != 0 { rt().flags.redraw = true; if t.talking { place_bubble(t) } } }
pub fn update_all(t: &mut Target) {
    disturb(t);
    t.draw.hull_dirty = true;
    update_scale(t);
    t.draw.reshaped();
    visual(t);
}
fn wrap(n: f64, min: f64, max: f64) -> f64 { let r = max - min + 1.0; n - ((n - min) / r).floor() * r }
fn costume(t: &mut Target, i: f64) {
    let mut i = crate::math::round(i);
    if !i.is_finite() { i = 0.0 }
    let n = rt().sprites[t.sprite as usize].costumes.len();
    let c = wrap(i, 0.0, n as f64 - 1.0) as i32;
    if c != t.costume { t.costume = c; t.draw.hull_dirty = true; t.draw.reshaped(); disturb(t) }
    visual(t);
}
fn is_white(v: V) -> bool { let s = to_string(v); s.chars().all(|c| c.is_whitespace() || c == '\u{feff}') }
/// 名前の合うコスチュームのうち最初のもの。千枚を超える作品もあるので、多ければ表で引く
fn costume_named(sp: &mut Sprite, v: V) -> i32 {
    let l = &sp.costumes;
    if l.len() < 8 { return l.iter().position(|c| same(c.key, v)).map_or(-1, |i| i as i32) }
    let slot = |v: V, mask: usize| -> usize {
        let mut tmp = Tmp::new();
        let c = view(v, &mut tmp);
        let h = (0..c.len().min(64)).fold(c.len() as u32, |h, i| (h.rotate_left(5) ^ c.at(i) as u32).wrapping_mul(0x9E37_79B1));
        (h >> 7) as usize & mask
    };
    if sp.names.is_empty() {
        let n = (l.len() * 2).next_power_of_two();
        sp.names = vec![-1; n];
        for (i, c) in l.iter().enumerate() {
            let mut k = slot(c.key, n - 1);
            // 同じ名前なら先のものを残す
            while sp.names[k] >= 0 && !same(l[sp.names[k] as usize].key, c.key) { k = (k + 1) & (n - 1) }
            if sp.names[k] < 0 { sp.names[k] = i as i32 }
        }
    }
    let mask = sp.names.len() - 1;
    let mut k = slot(v, mask);
    loop {
        let i = sp.names[k];
        if i < 0 || same(l[i as usize].key, v) { return i }
        k = (k + 1) & mask;
    }
}
fn pick(t: &mut Target, v: V, next: &str, prev: &str) -> bool {
    if is_num(v) { let n = f(v); costume(t, n - 1.0); return true }
    // 真偽値も、まず名前として探す
    let raw = v;
    let v = to_str(v);
    let sp = &mut rt().sprites[t.sprite as usize];
    let i = if !stable(v) { costume_named(sp, v) } else {
        match sp.by_name.get(&v) { Some(&i) => i, None => { let i = costume_named(sp, v); sp.by_name.insert(v, i); i } }
    };
    if i >= 0 { costume(t, i as f64); return true }
    let n = to_string(v);
    if n == next { let c = t.costume as f64; costume(t, c + 1.0) }
    else if n == prev { let c = t.costume as f64; costume(t, c - 1.0) }
    else { let k = to_num_nan(raw); if k != k || (is_str(raw) && is_white(raw)) { return false } costume(t, k - 1.0) }
    true
}
fn backdrop_hats() -> Vec<Th> {
    let r = rt();
    let n = r.sprites[0].costumes[tg(r.stage as u32).costume as usize].name.to_uppercase();
    start_hats(true, None, |s| matches!(&s.kind, HatKind::Backdrop(b) if *b == n))
}
fn backdrop(v: V) -> Vec<Th> {
    let r = rt();
    let s = tg(r.stage as u32);
    if !pick(s, v, "next backdrop", "previous backdrop") && to_string(v) == "random backdrop" {
        let n = r.sprites[0].costumes.len();
        if n > 1 { let k = (random() * (n - 1) as f64).floor(); costume(s, if k >= s.costume as f64 { k + 1.0 } else { k }) }
    }
    backdrop_hats()
}
fn target_xy(v: V) -> Option<(f64, f64)> {
    if unsafe { (*(&raw mut PLACE_MEMO)).get(v, || special(v)) } == 3 { let x = crate::math::round(rt().cfg.hw * 2.0 * (random() - 0.5)); return Some((x, crate::math::round(rt().cfg.hh * 2.0 * (random() - 0.5)))) }
    where_is(v)
}
fn resize(t: &mut Target, s: f64) {
    if t.stage { return }
    let k = skin_of(t);
    let c = &rt().cfg;
    let (lo, hi) = if c.fencing { ((5.0 / k.w).max(5.0 / k.h).min(1.0), (3.0 * c.hw / k.w).min(3.0 * c.hh / k.h)) } else { (0.0, f64::INFINITY) };
    let v = s / 100.0;
    t.size = (if v != v { v } else { js_min(js_max(v, lo), hi) }) * 100.0;
    update_scale(t);
    visual(t);
}
fn js_max(a: f64, b: f64) -> f64 { if a != a || b != b { f64::NAN } else { a.max(b) } }
fn js_min(a: f64, b: f64) -> f64 { if a != a || b != b { f64::NAN } else { a.min(b) } }

ex! {
    goto_raw(t: T, x: f64, y: f64) { set_xy(tg(t), x, y) }
    goto_target(t: T, v: V) { if let Some((x, y)) = target_xy(v) { set_xy(tg(t), x, y) } }
    set_dir(t: T, d: f64) {
        let t = tg(t);
        if t.stage || !d.is_finite() { return }
        t.dir = wrap(d, -179.0, 180.0);
        update_scale(t);
        visual(t);
    }
    point_towards(t: T, v: V) {
        let s = to_string(v);
        if s == "_random_" { return set_dir(t, crate::math::round(random() * 360.0) - 180.0) }
        let Some((x, y)) = target_xy(v) else { return };
        let me = tg(t);
        set_dir(t, 90.0 - crate::math::atan2(y - me.y, x - me.x) * 180.0 / std::f64::consts::PI)
    }
    bounce(t: T) {
        let id = t;
        let t = tg(t);
        let b = exact_bounds(t, false);
        let (w, h) = (rt().cfg.hw, rt().cfg.hh);
        let d = [js_max(0.0, w + b.l), js_max(0.0, h - b.t), js_max(0.0, w - b.r), js_max(0.0, h + b.b)];
        let (mut e, mut m) = (4, f64::INFINITY);
        for i in 0..4 { if d[i] < m { m = d[i]; e = i } }
        if m > 0.0 { return }
        let rad = (90.0 - t.dir) * std::f64::consts::PI / 180.0;
        let (mut dx, mut dy) = (crate::math::mcos(rad), -crate::math::msin(rad));
        match e { 0 => dx = dx.abs().max(0.2), 1 => dy = dy.abs().max(0.2), 2 => dx = 0.0 - dx.abs().max(0.2), 3 => dy = 0.0 - dy.abs().max(0.2), _ => {} }
        set_dir(id, crate::math::atan2(dy, dx) * 180.0 / std::f64::consts::PI + 90.0);
        let b = exact_bounds(t, false);
        let (mut dx, mut dy) = (0.0, 0.0);
        if b.l < -w { dx += -w - b.l }
        if b.r > w { dx += w - b.r }
        if b.t > h { dy += h - b.t }
        if b.b < -h { dy += -h - b.b }
        let (x, y) = (t.x, t.y);
        set_xy(t, x + dx, y + dy);
    }
    rotation_style(t: T, k: f64) { let t = tg(t); t.style = k as u8; update_scale(t); visual(t) }
    drag_mode(t: T, on: i32) { let t = tg(t); if !t.stage { t.draggable = on != 0 } }
    set_visible(t: T, on: i32) {
        let t = tg(t);
        if t.stage { return }
        if t.visible != on as u32 { t.visible = on as u32; t.draw.hull_dirty = true; disturb(t) }
        if on != 0 { rt().flags.redraw = true }
        if t.visible != 0 && t.bubble.text != EMPTY { show_bubble(t) } else { hide_bubble(t) }
    }
    next_costume(t: T) { let t = tg(t); let c = t.costume as f64; costume(t, c + 1.0) }
    set_costume(t: T, v: V) { pick(tg(t), v, "next costume", "previous costume"); }
    set_backdrop(v: V) { backdrop(v); }
    next_backdrop() { let s = tg(rt().stage as u32); let c = s.costume as f64; costume(s, c + 1.0); backdrop_hats(); }
    set_size(t: T, s: f64) { resize(tg(t), s) }
    set_size_raw(t: T, s: f64) { resize(tg(t), s) }
    set_effect(t: T, k: f64, v: f64, add: i32) {
        let t = tg(t);
        let k = k as usize;
        let mut v = if add != 0 { t.effects[k] + v } else { v };
        if k == 6 { v = js_min(js_max(v, 0.0), 100.0) }
        if k == 5 { v = js_min(js_max(v, -100.0), 100.0) }
        t.effects[k] = v;
        if (1..=4).contains(&k) { t.draw.hull_dirty = true }
        visual(t);
    }
    clear_effects(t: T) {
        let t = tg(t);
        t.effects = [0.0; 7];
        t.draw.hull_dirty = true;
        visual(t);
    }
    front_back(t: T, front: i32) {
        let t = t as *mut Target;
        if front != 0 { move_draw(t, f64::INFINITY, false); move_exec(t, f64::INFINITY) } else { move_draw(t, 0.0, false); move_exec(t, f64::NEG_INFINITY) }
    }
    layers(t: T, n: f64, fwd: i32) { let t = t as *mut Target; let n = if fwd != 0 { n } else { -n }; move_draw(t, n, true); move_exec(t, n) }
    say(t: T, v: V) { say_raw(t as *mut Target, v, false) }
    think(t: T, v: V) { say_raw(t as *mut Target, v, true) }
    pen_clear() { let r = rt(); if memo::recording() { memo::log_clear() } r.pen.clear(); if r.trace { hash_f(-1.0) } r.flags = Flags::ALL }
    pen_stamp(t: T) {
        let t = tg(t);
        let r = rt();
        if r.trace { for v in [-2.0, t.x, t.y, t.size, t.draw.dir, t.costume as f64] { hash_f(v) } }
        r.flags.redraw = true;
        let (id, s) = (skin_id(t), skin_of(t));
        s.need(1.0);
        let b = fast_bounds_of(t, s).clamp_stage();
        if b.empty() { return }
        // 高品質ペンでは、ペン画面の解像度に直してから画素に揃える (web/render.js)
        let b = if r.cfg.hq { b } else { b.snap() };
        s.need(t.draw.mip);
        let [i, m, p, e, z] = item(t, id, s);
        r.pen.stamp([i, m, p, e, z, f32x4(b.l as f32, b.r as f32, b.b as f32, b.t as f32)]);
        r.flags = Flags::ALL;
    }
    pen_down(t: T) { let t = tg(t); t.pen.down = true; rt().pen.line(&t.pen, t.xy(), t.xy()) }
    pen_up(t: T) { tg(t).pen.down = false }
    pen_size(t: T, s: f64) { tg(t).pen.resize(s) }
    pen_size_by(t: T, s: f64) { let p = &mut tg(t).pen; p.resize(p.size + s) }
    pen_color(t: T, v: V) {
        let p = &mut tg(t).pen;
        let (c, tra);
        if is_hex(v) { c = hex(v).unwrap_or([0; 3]); tra = 0.0 }
        else {
            let n = crate::math::to_i32(to_num(v));
            let a = (n >> 24) & 255;
            c = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
            tra = 100.0 * (1.0 - (if a > 0 { a } else { 255 }) as f64 / 255.0);
        }
        // 色は RGB→HSV→RGB と変換してから使う。HSV は要るときまで求めない
        let key = 1 << 31 | (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32;
        p.col = key; p.tra = tra;
        pen_apply(p, turned(key));
    }
    pen_param(t: T, k: V, v: f64, add: i32) {
        let k = unsafe { (*(&raw mut PARAM_MEMO)).get(k, || match &*to_string(k) { "color" => 0, "saturation" => 1, "brightness" => 2, "transparency" => 3, _ => 4 }) };
        param(&mut tg(t).pen, k, v, add != 0)
    }
    pen_legacy(t: T, k: f64, v: f64) {
        let p = &mut tg(t).pen;
        p.settle();
        match k as i32 {
            0 => { param(p, 0, v / 2.0, false); param(p, 3, 0.0, false) }
            1 => param(p, 0, v / 2.0, true),
            k => { let s = if k == 3 { p.shade + v } else { v }; let n = crate::math::fmod(s, 200.0); p.shade = if n < 0.0 { n + 200.0 } else { n } }
        }
        let mut c = to_rgb(p.hue * 360.0 / 100.0, 1.0, 1.0);
        let s = if p.shade > 100.0 { 200.0 - p.shade } else { p.shade };
        let mix = |a: [f64; 3], b: [f64; 3], k: f64| if k <= 0.0 { a } else if k >= 1.0 { b } else { let j = 1.0 - k; [j * a[0] + k * b[0], j * a[1] + k * b[1], j * a[2] + k * b[2]] };
        c = if s < 50.0 { mix([0.0; 3], c, (10.0 + s) / 60.0) } else { mix(c, [255.0; 3], (s - 50.0) / 60.0) };
        let h = to_hsv(c);
        p.hue = 100.0 * h[0] / 360.0; p.sat = 100.0 * h[1]; p.bri = 100.0 * h[2];
        pen_update(p);
    }
}
fn pen_clamp(s: f64) -> f64 { let c = &rt().cfg; if c.hq || !c.misc { js_max(0.0, s) } else { js_min(js_max(s, 1.0), 1200.0) } }
#[export_name = "move"]
extern "C" fn xmove(t: T, n: f64) {
    let t = tg(t);
    let r = (90.0 - t.dir) * std::f64::consts::PI / 180.0;
    let (x, y) = (t.x + n * crate::math::mcos(r), t.y + n * crate::math::msin(r));
    set_xy(t, x, y)
}
#[export_name = "goto"]
extern "C" fn xgoto(t: T, x: f64, y: f64) { set_xy(tg(t), x, y) }

fn param(p: &mut Pen, k: u32, v: f64, add: bool) {
    p.settle();
    let clamp = |v: f64| js_min(js_max(v, 0.0), 100.0);
    match k {
        0 => p.hue = wrap(v + if add { p.hue } else { 0.0 }, 0.0, 100.0),
        1 => p.sat = clamp(v + if add { p.sat } else { 0.0 }),
        2 => p.bri = clamp(v + if add { p.bri } else { 0.0 }),
        3 => p.tra = clamp(v + if add { p.tra } else { 0.0 }),
        _ => {}
    }
    pen_update(p);
}
/// 色 (上から RGB) を RGB→HSV→RGB と変換した結果 (下から RGB)。to_hsv と to_rgb を続けて呼ぶのと全く同じ値になる。
/// 色はばらばらに来るので、分岐を作らない
fn convert(key: u32) -> u32 {
    let c = [key >> 16 & 255, key >> 8 & 255, key & 255];
    let (lo, hi) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    if lo == hi { let v = (hi as f64 / 255.0 * 100.0 / 100.0 * 255.0).floor() as u32; return v | v << 8 | v << 16 }
    let n = c.map(|x| x as f64 / 255.0);
    let (x, v0) = (lo as f64 / 255.0, hi as f64 / 255.0);
    // 最も小さい色の番号
    let k = ((c[0] != lo) as usize) * (1 + (c[1] != lo) as usize);
    const NEXT: [(u8, u8, f64); 3] = [(1, 2, 3.0), (2, 0, 5.0), (0, 1, 1.0)];
    let (a, b, i) = NEXT[k];
    let d = v0 - x;
    let h = (i - (n[a as usize] - n[b as usize]) / d) * 60.0;
    let h = if h == 360.0 { 0.0 } else { h };
    let h = h / 360.0 * 100.0 * 360.0 / 100.0;
    let h = if h >= 360.0 { h - 360.0 } else { h };
    let s = d / v0 * 100.0 / 100.0;
    let v = v0 * 100.0 / 100.0;
    let (s, v) = (if s > 1.0 { 1.0 } else { s }, if v > 1.0 { 1.0 } else { v });
    let h = h / 60.0;
    let i = h as u32;
    let f = h - i as f64;
    let g = [1.0 - f, f][i as usize & 1];
    let q = |x: f64| (x * 255.0) as u32;
    // 番号ごとの、最大・最小・間の色を置く場所
    const AT: [[u8; 3]; 8] = [[0, 16, 8], [8, 16, 0], [8, 0, 16], [16, 0, 8], [16, 8, 0], [0, 8, 16], [0, 16, 8], [0, 16, 8]];
    let at = AT[i as usize & 7];
    q(v) << at[0] | q(v * (1.0 - s)) << at[1] | q(v * (1.0 - s * g)) << at[2]
}
/// convert の答え。使う色が少ない作品のために覚えておき、外れ続ける間は表を見ない
#[inline(always)]
fn turned(key: u32) -> u32 {
    unsafe {
        if AWAY > 0 { AWAY -= 1; return convert(key) }
        let e = &mut (*(&raw mut COLORS))[(key.wrapping_mul(0x9E37_79B1) >> 22) as usize];
        if (*e >> 32) as u32 == key { MISSED = 0; return *e as u32 }
        MISSED += 1;
        if MISSED > 64 { AWAY = 4096 }
        let c = convert(key);
        *e = (key as u64) << 32 | c as u64;
        c
    }
}
static mut MISSED: u32 = 0;
static mut AWAY: u32 = 0;
/// 色 (1<<31 | RGB) と、変換した後の色 (下から RGB) の組
static mut COLORS: [u64; 1024] = [0; 1024];
fn pack(c: [f64; 3]) -> u32 { c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16 }
fn pen_update(p: &mut Pen) { let c = to_rgb(p.hue * 360.0 / 100.0, p.sat / 100.0, p.bri / 100.0); pen_apply(p, pack(c)) }
/// c: 下から8ビットずつ RGB
#[inline]
fn pen_apply(p: &mut Pen, c: u32) {
    let a = 1.0 - p.tra / 100.0;
    let c = c | if a == 1.0 { 0 } else { ink_fix([c & 255, c >> 8 & 255, c >> 16].map(|x| x as f64), a) << 24 };
    let ink = u32x4(p.ink[0].to_bits(), 0, c, (a as f32).to_bits());
    unsafe { v128_store(p.ink.as_mut_ptr() as *mut v128, ink) }
}
/// 不透明度を掛けた色を、頂点シェーダーが f32 で求めたときの最下位ビットのずれ (1色 -3〜2 を6進で3桁)。
/// 半透明の色はちょうど x.5 階調になりやすく、1ビットのずれで画素が変わる
fn ink_fix(c: [f64; 3], a: f64) -> u32 {
    (0..3).rev().fold(0, |n, i| {
        let (want, got) = ((c[i] / 255.0 * a) as f32, c[i] as f32 / 255.0 * a as f32);
        n * 6 + (want.to_bits() as i32).wrapping_sub(got.to_bits() as i32).clamp(-3, 2).rem_euclid(6) as u32
    })
}
fn to_hsv(c: [f64; 3]) -> [f64; 3] {
    let [r, g, b] = c.map(|x| x / 255.0);
    let (x, v) = (js_min(js_min(r, g), b), js_max(js_max(r, g), b));
    if x == v { return [0.0, 0.0, v] }
    let (f, i) = if r == x { (g - b, 3.0) } else if g == x { (b - r, 5.0) } else { (r - g, 1.0) };
    let h = (i - f / (v - x)) * 60.0;
    [if h == 360.0 { 0.0 } else { h }, (v - x) / v, v]
}
fn to_rgb(mut h: f64, s: f64, v: f64) -> [f64; 3] {
    if !h.is_finite() { return [f64::NAN; 3] }
    if h < 0.0 || h >= 360.0 { h = crate::math::fmod(h, 360.0); if h < 0.0 { h += 360.0 } }
    let (s, v) = (s.min(1.0).max(0.0), v.min(1.0).max(0.0));
    let i = (h / 60.0).floor();
    let f = h / 60.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
    match i as i32 { 1 => [q, v, p], 2 => [p, v, t], 3 => [p, q, v], 4 => [t, p, v], 5 => [v, p, q], _ => [v, t, p] }.map(|x| (x * 255.0).floor())
}

// ---- 吹き出し ----

fn bubble_for(t: T, v: V, s: f64, think: bool) -> i32 {
    say_raw(t as *mut Target, v, think);
    promise(unsafe { js_now() } + 1000.0 * s, 1);
    cur().usage = tg(t).bubble.usage;
    1
}
/// 整数でない n の toFixed(2)。ちょうど真ん中 (n.xx5) は、0 から遠い方へ丸める
fn two_places(n: f64) -> String {
    let k = n.abs() * 8.0;
    if k.fract() != 0.0 || k % 2.0 == 0.0 { return format!("{n:.2}") }
    let c = (k * 12.5).ceil() as u64;
    format!("{}{}.{:02}", if n < 0.0 { "-" } else { "" }, c / 100, c % 100)
}
fn say_raw(t: *mut Target, v: V, think: bool) {
    let t = tg(t as u32);
    let mut text = v;
    if is_num(v) && f(v).abs() >= 0.01 && f(v).is_finite() && f(v).fract() != 0.0 { text = string(&two_places(f(v))) }
    if length(text) > 330 { let mut tm = Tmp::new(); let c = view(text, &mut tm); text = wide(&(0..330).map(|i| c.at(i)).collect::<Vec<_>>()) }
    let r = rt();
    r.usage += 1;
    t.bubble.text = to_str(text); t.bubble.think = think; t.bubble.usage = r.usage;
    if t.visible != 0 && t.bubble.text != EMPTY { show_bubble(t) } else { hide_bubble(t) }
}
fn draw_bubble(t: &mut Target) {
    let mut size = [0f64; 2];
    let (id, b) = (t.id, &t.bubble);
    let (k, r) = (b.think as u32, b.right as u32);
    send_text(b.text, |p, n| unsafe { js_bubble(id, k, p, n, r, size.as_mut_ptr() as u32) });
    t.bubble.w = size[0]; t.bubble.h = size[1];
}
fn show_bubble(t: &mut Target) {
    if !t.talking { t.talking = true; rt().draw_order.push(t as *mut Target as usize | 1) }
    draw_bubble(t);
    place_bubble(t);
}
fn hide_bubble(t: *mut Target) {
    let t = tg(t as u32);
    if t.talking { t.talking = false; let k = t as *mut Target as usize | 1; rt().draw_order.retain(|&x| x != k); rt().flags.redraw = true }
}
fn place_bubble(t: &mut Target) {
    if t.visible == 0 { return }
    let b = exact_bounds(t, true);
    let (w, h) = (t.bubble.w, t.bubble.h);
    let (sw, sh) = (rt().cfg.hw, rt().cfg.hh);
    if t.bubble.right && w + b.r > sw && b.l - w > -sw { t.bubble.right = false; draw_bubble(t) }
    else if !t.bubble.right && b.l - w < -sw && w + b.r < sw { t.bubble.right = true; draw_bubble(t) }
    t.bubble.x = if t.bubble.right { (sw - w).min(b.r).max(-sw) } else { (b.l - w).max(-sw).min(sw - w) };
    t.bubble.y = (b.b + h).min(sh);
    rt().flags.redraw = true;
}

// ---- 描画リスト: 1件20個のf32 [種類 (0 絵, 1 ペン画面, 2 吹き出し), skin か吹き出しの番号, 効果ビット, 近傍補間, 行列6, 効果6(色,魚眼,渦,ピクセル,モザイク,明度), 幽霊, w, h, mip] ----

/// 効果が無いときの値
const PLAIN: [f32; 7] = [0.0, 1.0, -0.0, 0.0, 1.0, 0.0, 1.0];
/// 変形しない w×h の絵。x, y: 中心
fn plain(kind: f32, id: f32, near: f32, x: f64, y: f64, w: f64, h: f64, o: &mut Vec<f32>) {
    o.extend([kind, id, 0.0, near, -w as f32, 0.0, 0.0, -h as f32, x as f32, y as f32]);
    o.extend(PLAIN);
    o.extend([w as f32, h as f32, 100.0]);
}

/// 見えるものだけを足す (先に place で位置を合わせておく)。省いておくと、見えないものが動いただけのフレームでは描き直さずに済む
fn emit(t: &mut Target, o: &mut Vec<f32>) {
    let s = skin_of(t);
    let x: [f32; 20] = unsafe { std::mem::transmute(item(t, skin_id(t), s)) };
    let c = &rt().cfg;
    // 大きさが無限大や NaN のものも、ここで外れる
    let inside = |at: f32, a: f32, b: f32, half: f64| ((at.abs() - (a.abs() + b.abs()) / 2.0) as f64) < half + 1.0;
    let flat = x[4] == 0.0 && x[5] == 0.0 || x[6] == 0.0 && x[7] == 0.0;
    // SVG は、初めての大きさなら見えなくても渡す。画像入りの SVG は、絵にする順番で縮小の結果が変わる (Chrome が縮小した画像を使い回す)
    if s.first(t.draw.mip) || x[16] != 0.0 && !flat && inside(x[8], x[4], x[6], c.hw) && inside(x[9], x[5], x[7], c.hh) { o.extend(x) }
}
#[inline]
fn item(t: &mut Target, id: u32, s: &Skin) -> [v128; 5] {
    transform(&mut t.draw, s);
    let (bits, d) = (effect_bits(&t.effects), &t.draw);
    let near = !s.svg || (bits & 30 == 0 && d.plain);
    let (mut p, mut e, mut ghost) = (f32x4(0.0, 0.0, PLAIN[0], PLAIN[1]), f32x4(PLAIN[2], PLAIN[3], PLAIN[4], PLAIN[5]), PLAIN[6]);
    if bits != 0 {
        let u = |i: usize| effect_uniform(i, t.effects[i]) as f32;
        p = f32x4(0.0, 0.0, u(0), u(1)); e = f32x4(u(2), u(3), u(4), u(5)); ghost = u(6);
    }
    unsafe {
        let m = d.m.as_ptr();
        [f32x4(0.0, id as f32, bits as f32, near as u32 as f32), v128_load(m as *const v128), v128_load64_lane::<0>(p, m.add(4) as *const u64), e, f32x4(ghost, s.w as f32, s.h as f32, d.big)]
    }
}
#[no_mangle]
extern "C" fn draw_list() -> u32 { list(None) }
/// フレーム補間: 前のフレームからの進み具合 (0〜1) での見た目
#[no_mangle]
extern "C" fn draw_list_at(time: f64) -> u32 { list(Some(time)) }
/// フレーム補間の出発点を覚える。step の前に呼ぶ
#[no_mangle]
extern "C" fn begin_frame() {
    for &p in &rt().targets {
        let t = tg(p as u32);
        t.from = if t.visible != 0 && !t.stage { Some(Origin { x: t.x, y: t.y, dir: t.draw.dir, scale: t.draw.scale, costume: t.costume, ghost: t.effects[6] }) } else { None };
    }
}
/// scratch-vm の tw-interpolate.js と同じ判断で途中の見た目を描く。大きな変化は瞬間移動とみなして補間しない
fn emit_between(t: &mut Target, a: Origin, k: f64, o: &mut Vec<f32>) {
    let (dx, dy) = (t.x - a.x, t.y - a.y);
    let d = place(t);
    let keep = (d.pos, d.dir, d.scale, t.effects[6]);
    if dx.abs() > 0.1 || dy.abs() > 0.1 {
        let b = aabb(t);
        if (dx * dx + dy * dy).sqrt() < (1.5 * ((b.r - b.l) + (b.t - b.b))).max(50.0).min(240.0) {
            let (x, y) = (a.x + dx * k, a.y + dy * k);
            unsafe { v128_store64_lane::<0>(at(f64x2(x, y)), t.draw.pos.as_mut_ptr() as *mut u64) }
        }
    }
    let g = t.effects[6] - a.ghost;
    if g != 0.0 && g.abs() < 25.0 { t.effects[6] += g * k }
    if a.costume == t.costume {
        let (d1, d0) = (keep.1, a.dir);
        if d1 != d0 && (crate::math::fmod(d1, 90.0) != 0.0 || crate::math::fmod(d0, 90.0) != 0.0) {
            use crate::math::{atan2, mcos, msin};
            const PI: f64 = std::f64::consts::PI;
            let (p, q) = (d1 * PI / 180.0, d0 * PI / 180.0);
            t.draw.dir = atan2(msin(p) * k + msin(q) * (1.0 - k), mcos(p) * k + mcos(q) * (1.0 - k)) * 180.0 / PI;
        }
        let c = [keep.2[0] - a.scale[0], keep.2[1] - a.scale[1]];
        if (0..2).all(|i| keep.2[i].signum() == a.scale[i].signum() && c[i].abs() < 100.0) {
            for i in 0..2 { t.draw.scale[i] = a.scale[i] + c[i] * k as f32 }
        }
    }
    t.draw.dirty = true;
    note_drawn(t);
    emit(t, o);
    let d = &mut t.draw;
    (d.pos, d.dir, d.scale, t.effects[6]) = keep;
    d.dirty = true;
}
fn list(time: Option<f64>) -> u32 {
    let r = rt();
    r.pen.show();
    let mut o = std::mem::take(&mut r.out);
    o.clear();
    let s = tg(r.stage as u32);
    place(s);
    note_drawn(s);
    emit(s, &mut o);
    if !r.pen.blank { plain(1.0, 0.0, 1.0, 0.0, 0.0, r.cfg.hw * 2.0, r.cfg.hh * 2.0, &mut o) }
    for &d in &r.draw_order {
        let t = tg(d as u32 & !1);
        if d & 1 == 1 {
            let b = &t.bubble;
            let at = |v| if r.cfg.hq { v } else { crate::math::round(v) };
            plain(2.0, t.id as f32, 1.0, at(b.x) + b.w / 2.0, at(b.y) - b.h / 2.0, b.w, b.h, &mut o);
        } else if t.visible != 0 {
            match (time, t.from) { (Some(k), Some(a)) => emit_between(t, a, k, &mut o), _ => { place(t); note_drawn(t); emit(t, &mut o) } }
        }
    }
    r.out = o;
    r.out.as_ptr() as u32
}
#[no_mangle]
extern "C" fn draw_count() -> u32 { rt().out.len() as u32 / 20 }
#[no_mangle]
extern "C" fn thread_count() -> u32 { rt().threads.borrow().len() as u32 }
#[no_mangle]
extern "C" fn set_turbo(on: u32) { rt().turbo = on != 0 }
#[no_mangle]
extern "C" fn redraw_requested() -> u32 { rt().flags.redraw as u32 }
#[no_mangle]
/// 計測用: 1回の乱数に 32 ビットを1つだけ使う (scratch-bench の再生と同じ列にする)
extern "C" fn seed_short(a: u32, b: u32, c: u32, d: u32) { let r = rt(); r.rng = [a, b, c, d]; r.short = true }
#[no_mangle]
extern "C" fn seed(a: u32, b: u32, c: u32, d: u32) { rt().rng = [a, b, c, d]; if d == 0 { rt().rng[3] = 1; } for _ in 0..12 { rand32(); } }
#[no_mangle]
extern "C" fn set_skin(id: u32, w: f64, h: f64, cx: f64, cy: f64, svg: u32, max: f64) {
    let s = &mut rt().skins[id as usize];
    disturb_all();
    s.w = w; s.h = h; s.cx = cx as f32; s.cy = cy as f32; s.svg = svg != 0; s.max_scale = max;
}
