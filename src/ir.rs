//! project.json → IR。TurboWarp の irgen と同じ解釈をする。
use crate::json::{Json, J};
use crate::value::{self, *};
use std::borrow::Cow;
use std::collections::HashMap;

pub type Eid = u32;
pub type Args = (u32, u32);
#[derive(Clone, Copy, Debug)]
pub struct Block { pub a: u32, pub n: u32 }

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Bin { Add, Sub, Mul, Div, Mod, Eq, Lt, And, Or }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Un { Not, Round, Abs, Floor, Ceil, Sqrt, Sin, Cos, Tan, Asin, Acos, Atan, Ln, Log, Exp, Pow10 }

#[derive(Clone, Copy, Debug)]
pub enum E {
    Const(V),
    Var(u32),
    /// 他スプライトの変数 (絶対番地)
    OfVar(u32),
    Param(u32),
    Bin(Bin, Eid, Eid),
    Un(Un, Eid),
    ListGet(u32, Eid),
    ListLen(u32),
    ListHas(u32, Eid),
    ListFind(u32, Eid),
    ListText(u32),
    /// 引数なしのスプライト属性: X, Y, Dir, Size(丸め), Costume番号
    Attr(Attr),
    /// 他スプライトの属性
    OfAttr(u32, Attr),
    Rt(u16, Args),
    Call(u32, Args),
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Attr { X, Y, RawX, RawY, Dir, Size, RawSize, Costume, Volume }

#[derive(Clone, Copy, Debug)]
pub enum S {
    Set(u32, Eid),
    Add(u32, Eid),
    Del(u32, Eid),
    Clear(u32),
    Ins(u32, Eid, Eid),
    Rep(u32, Eid, Eid),
    If(Eid, Block, Block),
    Repeat(Eid, Block),
    /// 条件が真の間。stuck: timer を使う条件なので固まったら yield
    While(Eid, Block, bool),
    ForEach(u32, Eid, Block),
    Call(u32, Args),
    Return(Option<Eid>),
    StopAll,
    DeleteClone,
    Rt(u16, Args),
    Wait(Eid),
    WaitUntil(Eid),
    /// 開始関数を呼び、戻り値が0でなければ poll が0を返すまで待つ
    Poll(u16, Args),
    /// Promise を返すブロック。戻り値が0でなければ解決まで待つ
    Promise(u16, Args),
}

pub struct Var<'a> {
    pub name: Cow<'a, str>, pub target: u32, pub off: u32, pub list: bool, pub cloud: bool,
    pub init: V, pub items: Vec<V>, pub ty: u8, /// 小数になり得る
    pub frac: bool, pub id: Cow<'a, str>,
}
pub struct Target<'a> {
    pub name: Cow<'a, str>, pub stage: bool, pub j: J<'a>,
    pub ids: HashMap<Cow<'a, str>, u32>,
    pub blocks: HashMap<Cow<'a, str>, J<'a>>,
    pub order: Vec<(Cow<'a, str>, J<'a>)>,
    /// proccode → (定義ブロック, プロトタイプ)
    pub procs: HashMap<Cow<'a, str>, (J<'a>, J<'a>)>,
    pub nslots: u32, // 変数領域の大きさ (byte)
    pub cloneable: bool,
}
pub struct Func {
    pub target: u32, pub warp: bool, pub nparams: u32, pub body: Block, pub proc: bool,
    pub params: Vec<u8>, // 引数の型
    pub pfrac: Vec<bool>,
    /// 数値としてしか使われない引数。呼び出し側で数値にして渡す
    pub pnum: Vec<bool>,
    pub yields: bool, pub retires: bool, pub allocs: bool, pub name: String,
}
pub enum HatKind { Flag, Key(String), Click, StageClick, Backdrop(String), Broadcast(String), Clone, EdgeGreater, EdgeTouch }
pub struct Hat { pub target: u32, pub func: u32, pub kind: HatKind, pub pred: Option<Eid> }

pub struct Ir<'a> {
    pub targets: Vec<Target<'a>>, pub vars: Vec<Var<'a>>, pub broadcasts: Vec<(Cow<'a, str>, String)>,
    pub ex: Vec<E>, pub st: Vec<S>, pub args: Vec<Eid>, pub funcs: Vec<Func>, pub hats: Vec<Hat>,
    pub num_names: bool, /// 変数を読む式 (変数ごとに1つ)
    pub var_ex: Vec<Eid>, pub has_return: bool,
}

pub const NUM: u8 = 1;
pub const NANT: u8 = 2;
pub const BOOL: u8 = 4;
pub const STR: u8 = 8;
pub const ANY: u8 = 15;

pub fn ty_of(v: V) -> u8 {
    if is_str(v) { STR } else if tag(v) == T_BOOL { BOOL } else if f(v) == f(v) { NUM } else { NANT }
}

/// 数値に置き換えても区別できない文字列なら数値にする。
/// key: キー判定に使われ得る (キーコードと紛らわしい数は残す), frac: 小数も変換してよい
pub fn normalize(v: V, key: bool, frac: bool) -> V {
    if !is_str(v) || length(v) > 22 { return v }
    let n = to_num_nan(v);
    if n != n || !n.is_finite() || n.abs() >= 1e21 || (!frac && n.fract() != 0.0) { return v }
    if key && (n == 32.0 || (37.0..=40.0).contains(&n) || (48.0..=90.0).contains(&n)) { return v }
    let mut t = Tmp::new();
    let mut u = Tmp::new();
    if str_eq(view(v, &mut t), view(num(n), &mut u)) { num(n) } else { v }
}

/// 数値と文字列を区別するブロックへ流れ得る変数を求め、それ以外の初期値を数値化する
pub fn normalize_all(ir: &mut Ir) {
    // 用途: 1=キー, 2=コスチューム等の名前または文字列操作 (数値にすると毎回文字列へ戻すことになる), 4=吹き出し
    let mut vars = vec![0u8; ir.vars.len()];
    let mut params: Vec<Vec<u8>> = ir.funcs.iter().map(|f| vec![0; f.nparams as usize]).collect();
    fn mark(ir: &Ir, e: Eid, f: usize, k: u8, vars: &mut [u8], params: &mut [Vec<u8>]) -> bool {
        let m = match ir.ex[e as usize] {
            E::Var(v) | E::OfVar(v) | E::ListGet(v, _) => &mut vars[v as usize],
            E::Param(p) => &mut params[f][p as usize],
            // どの変数か静的に決まらない
            E::Rt(r, _) if crate::codegen::RT[r as usize].0 == "sensing_of" => { let c = vars.iter().any(|v| v & k != k); vars.iter_mut().for_each(|v| *v |= k); return c }
            _ => return false,
        };
        let c = *m & k != k;
        *m |= k;
        c
    }
    let mut flat = Vec::new();
    for f in 0..ir.funcs.len() { flat.push(crate::codegen::flatten(ir, f)) }
    let uses = |n: &str| match n {
        "set_costume" | "set_backdrop" | "backdrop_wait" | "play" | "play_wait" => if ir.num_names { 2 } else { 0 },
        "say" | "think" | "say_secs" | "think_secs" => 4,
        _ => 0,
    };
    let at = |a: Args, i: u32| ir.args[(a.0 + i) as usize];
    // 末端の用途
    for f in 0..ir.funcs.len() {
        for &si in &flat[f] {
            let s = ir.st[si as usize];
            if let S::Rt(r, a) | S::Poll(r, a) | S::Promise(r, a) = s {
                let k = uses(crate::codegen::RT[r as usize].0);
                if k > 0 { mark(ir, at(a, 0), f, k, &mut vars, &mut params); }
            }
            let mut stack = Vec::new();
            crate::codegen::stmt_exprs(ir, s, &mut |e| stack.push(e));
            while let Some(e) = stack.pop() {
                if let E::Rt(r, a) = ir.ex[e as usize] {
                    let (i, k) = match crate::codegen::RT[r as usize].0 { "key_down" => (0, 1), "letter" => (1, 2), "contains" | "length" => (0, 2), _ => (0, 0) };
                    if k > 0 { mark(ir, at(a, i), f, k, &mut vars, &mut params); }
                }
                crate::codegen::each_child(ir, e, &mut |c| stack.push(c));
            }
        }
    }
    loop {
        let mut ch = false;
        for f in 0..ir.funcs.len() {
            for &si in &flat[f] {
                match ir.st[si as usize] {
                    S::Set(v, e) | S::Add(v, e) | S::Ins(v, _, e) | S::Rep(v, _, e) => { let k = vars[v as usize]; if k > 0 { ch |= mark(ir, e, f, k, &mut vars, &mut params) } }
                    S::Call(p, a) => for i in 0..a.1 { let k = params[p as usize][i as usize]; if k > 0 { ch |= mark(ir, at(a, i), f, k, &mut vars, &mut params) } },
                    _ => {}
                }
            }
        }
        if !ch { break }
    }
    for (v, k) in ir.vars.iter_mut().zip(vars) {
        if k & 2 != 0 { continue }
        let (key, frac) = (k & 1 != 0, k & 4 == 0);
        if v.list { for x in &mut v.items { if is_str(*x) { *x = normalize(*x, key, frac) } } } else { v.init = normalize(v.init, key, frac) }
    }
}

struct B<'a, 'b> {
    ir: &'b mut Ir<'a>, t: usize, warp: bool,
    params: Vec<Cow<'a, str>>, code: Option<Cow<'a, str>>, uses_timer: bool,
    variants: &'b mut HashMap<(usize, Cow<'a, str>, bool), u32>,
    todo: &'b mut Vec<(usize, Cow<'a, str>, bool, u32)>,
}

use crate::codegen::rt_id as r;

fn field<'a>(b: J<'a>, k: &str) -> (Cow<'a, str>, Option<Cow<'a, str>>) {
    match b.get("fields").and_then(|f| f.get(k)) {
        Some(a) => (a.at(0).map(|x| x.str()).unwrap_or_default(), a.at(1).filter(|x| x.is_str()).map(|x| x.str())),
        None => (Cow::Borrowed(""), None),
    }
}
fn op<'a>(b: J<'a>) -> Cow<'a, str> { b.get("opcode").map(|o| o.str()).unwrap_or_default() }

pub fn const_val(s: &str, preserve: bool) -> V {
    let v = value::string(s);
    let n = to_num_nan(v);
    if n == n && !preserve && (length(v) <= 25) && to_string(num(n)) == s { return num(n) }
    v
}

impl<'a> B<'a, '_> {
    fn e(&mut self, e: E) -> Eid { self.ir.ex.push(e); self.ir.ex.len() as u32 - 1 }
    fn c(&mut self, v: V) -> Eid { self.e(E::Const(v)) }
    fn args(&mut self, a: &[Eid]) -> Args {
        let s = self.ir.args.len() as u32;
        self.ir.args.extend_from_slice(a);
        (s, a.len() as u32)
    }
    fn rt(&mut self, name: &str, a: &[Eid]) -> Eid { let x = self.args(a); self.e(E::Rt(r(name), x)) }
    fn srt(&mut self, name: &str, a: &[Eid]) -> S { let x = self.args(a); S::Rt(r(name), x) }
    fn bin(&mut self, o: Bin, a: Eid, b: Eid) -> Eid { self.e(E::Bin(o, a, b)) }

    fn is_name(&self, s: &str) -> bool {
        // costume / sound 名と一致する定数は文字列のまま保つ
        self.ir.targets[self.t].j.get("costumes").into_iter().chain(self.ir.targets[self.t].j.get("sounds"))
            .chain(self.ir.targets[0].j.get("costumes"))
            .any(|l| l.iter().any(|c| c.get("name").map_or(false, |n| n.str() == s)))
    }
    fn lit(&mut self, s: &str, keep: bool) -> Eid {
        let k = keep && s.as_bytes().first().map_or(false, |c| c.is_ascii_digit() || *c == b'-' || *c == b'I') && self.is_name(s);
        self.c(immortal(const_val(s, k)))
    }

    fn var(&mut self, id: Option<Cow<'a, str>>, name: Cow<'a, str>, list: bool) -> u32 {
        for t in [self.t, 0] {
            if let Some(v) = id.as_ref().and_then(|i| self.ir.targets[t].ids.get(i)) {
                if self.ir.vars[*v as usize].list == list { return *v }
            }
        }
        for t in [self.t as u32, 0] {
            if let Some(i) = self.ir.vars.iter().position(|v| v.target == t && v.list == list && v.name == name) { return i as u32 }
        }
        let id = id.unwrap_or_default();
        add_var(self.ir, self.t as u32, id, name, list, false, num(0.0), Vec::new())
    }
    fn fvar(&mut self, b: J<'a>, k: &str, list: bool) -> u32 { let (n, id) = field(b, k); self.var(id, n, list) }

    fn raw_input(&self, b: J<'a>, k: &str) -> Option<J<'a>> {
        b.get("inputs")?.get(k)?.at(1).filter(|x| !x.is_null())
    }
    fn block(&self, x: J<'a>) -> Option<J<'a>> {
        if x.is_arr() { Some(x) } else { self.ir.targets[self.t].blocks.get(&x.str()).copied() }
    }
    fn input(&mut self, b: J<'a>, k: &str) -> Eid { self.input_k(b, k, false) }
    fn input_k(&mut self, b: J<'a>, k: &str, keep: bool) -> Eid {
        match self.raw_input(b, k).and_then(|x| self.block(x)) {
            Some(x) => self.expr(x, keep),
            None => self.c(num(0.0)),
        }
    }
    fn is_const(&self, e: Eid, s: &str) -> bool {
        if let E::Const(v) = self.ir.ex[e as usize] { is_str(v) && to_string(v) == s } else { false }
    }
    fn const_of(&self, e: Eid) -> Option<V> { if let E::Const(v) = self.ir.ex[e as usize] { Some(v) } else { None } }

    fn expr(&mut self, b: J<'a>, keep: bool) -> Eid {
        if b.is_arr() {
            let s = b.at(1).map(|x| x.str()).unwrap_or_default();
            let id = b.at(2).filter(|x| x.is_str()).map(|x| x.str());
            return match b.at(0).and_then(|x| x.f64()).unwrap_or(0.0) as i32 {
                9 => self.lit(&s, true),
                11 => {
                    let nm = self.broadcast_name(id, &s);
                    self.c(immortal(const_val(&nm, false)))
                }
                12 => { let v = self.var(id, s, false); self.e(E::Var(v)) }
                13 => { let v = self.var(id, s, true); self.e(E::ListText(v)) }
                _ => self.lit(&s, keep),
            };
        }
        let o = op(b);
        macro_rules! i { ($k:expr) => { self.input(b, $k) } }
        macro_rules! b2 { ($o:expr, $a:expr, $b:expr) => {{ let x = i!($a); let y = i!($b); self.bin($o, x, y) }} }
        macro_rules! at { ($a:expr) => { self.e(E::Attr($a)) } }
        match &*o {
            "operator_add" => b2!(Bin::Add, "NUM1", "NUM2"),
            "operator_subtract" => b2!(Bin::Sub, "NUM1", "NUM2"),
            "operator_multiply" => b2!(Bin::Mul, "NUM1", "NUM2"),
            "operator_divide" => b2!(Bin::Div, "NUM1", "NUM2"),
            "operator_mod" => b2!(Bin::Mod, "NUM1", "NUM2"),
            "operator_equals" => b2!(Bin::Eq, "OPERAND1", "OPERAND2"),
            "operator_lt" => b2!(Bin::Lt, "OPERAND1", "OPERAND2"),
            "operator_gt" => b2!(Bin::Lt, "OPERAND2", "OPERAND1"),
            "operator_and" => b2!(Bin::And, "OPERAND1", "OPERAND2"),
            "operator_or" => b2!(Bin::Or, "OPERAND1", "OPERAND2"),
            "operator_not" => { let x = i!("OPERAND"); self.e(E::Un(Un::Not, x)) }
            "operator_round" => { let x = i!("NUM"); self.e(E::Un(Un::Round, x)) }
            "operator_mathop" => {
                let x = i!("NUM");
                let u = match &*field(b, "OPERATOR").0.to_lowercase() {
                    "abs" => Un::Abs, "floor" => Un::Floor, "ceiling" => Un::Ceil, "sqrt" => Un::Sqrt,
                    "sin" => Un::Sin, "cos" => Un::Cos, "tan" => Un::Tan, "asin" => Un::Asin, "acos" => Un::Acos,
                    "atan" => Un::Atan, "ln" => Un::Ln, "log" => Un::Log, "e ^" => Un::Exp, "10 ^" => Un::Pow10,
                    _ => return self.c(num(0.0)),
                };
                self.e(E::Un(u, x))
            }
            "operator_random" => {
                let (x, y) = (i!("FROM"), i!("TO"));
                if let (Some(p), Some(q)) = (self.const_of(x), self.const_of(y)) {
                    if to_num(p) == to_num(q) { return self.c(num(to_num(p))) }
                }
                self.rt("random", &[x, y])
            }
            "operator_join" => { let (x, y) = (i!("STRING1"), i!("STRING2")); self.rt("join", &[x, y]) }
            "operator_letter_of" => { let (x, y) = (i!("LETTER"), i!("STRING")); self.rt("letter", &[x, y]) }
            "operator_length" => { let x = i!("STRING"); self.rt("length", &[x]) }
            "operator_contains" => { let (x, y) = (i!("STRING1"), i!("STRING2")); self.rt("contains", &[x, y]) }
            "argument_reporter_string_number" | "argument_reporter_boolean" => {
                let n = field(b, "VALUE").0;
                if let Some(p) = self.params.iter().rposition(|p| *p == n) { return self.e(E::Param(p as u32)) }
                let l = n.to_lowercase();
                if &*o == "argument_reporter_boolean" {
                    if l == "is compiled?" || l == "is turbowarp?" { return self.c(TRUE) }
                } else if l == "last key pressed" { return self.rt("last_key", &[]) }
                self.c(num(0.0))
            }
            "data_variable" => { let v = self.fvar(b, "VARIABLE", false); self.e(E::Var(v)) }
            "data_listcontents" => { let v = self.fvar(b, "LIST", true); self.e(E::ListText(v)) }
            "data_itemoflist" => { let v = self.fvar(b, "LIST", true); let x = i!("INDEX"); self.e(E::ListGet(v, x)) }
            "data_lengthoflist" => { let v = self.fvar(b, "LIST", true); self.e(E::ListLen(v)) }
            "data_listcontainsitem" => { let v = self.fvar(b, "LIST", true); let x = i!("ITEM"); self.e(E::ListHas(v, x)) }
            "data_itemnumoflist" => { let v = self.fvar(b, "LIST", true); let x = i!("ITEM"); self.e(E::ListFind(v, x)) }
            "looks_backdropnumbername" => if field(b, "NUMBER_NAME").0 == "number" { self.e(E::OfAttr(0, Attr::Costume)) } else { self.rt("backdrop_name", &[]) },
            "looks_costumenumbername" => if field(b, "NUMBER_NAME").0 == "number" { at!(Attr::Costume) } else { self.rt("costume_name", &[]) },
            "looks_size" => at!(Attr::Size),
            "motion_direction" => at!(Attr::Dir),
            "motion_xposition" => at!(Attr::X),
            "motion_yposition" => at!(Attr::Y),
            "sound_volume" => at!(Attr::Volume),
            "sensing_answer" => self.rt("answer", &[]),
            "sensing_username" => self.rt("username", &[]),
            "sensing_timer" => { self.uses_timer = true; self.rt("timer", &[]) }
            "sensing_mousex" => self.rt("mouse_x", &[]),
            "sensing_mousey" => self.rt("mouse_y", &[]),
            "sensing_mousedown" => self.rt("mouse_down", &[]),
            "sensing_dayssince2000" => self.rt("days2000", &[]),
            "sensing_loudness" => self.rt("loudness", &[]),
            "sensing_loud" => self.c(FALSE),
            "sensing_online" => self.c(TRUE),
            "sensing_userid" => self.c(num(0.0)),
            "control_get_counter" => self.rt("counter", &[]),
            "tw_getLastKeyPressed" => self.rt("last_key", &[]),
            "sensing_current" => {
                let k = match &*field(b, "CURRENTMENU").0.to_lowercase() {
                    "year" => 0, "month" => 1, "date" => 2, "dayofweek" => 3, "hour" => 4, "minute" => 5, "second" => 6,
                    _ => return self.c(num(0.0)),
                };
                let k = self.c(num(k as f64));
                self.rt("current", &[k])
            }
            "sensing_distanceto" => { let x = i!("DISTANCETOMENU"); self.rt("distance", &[x]) }
            "sensing_keypressed" => {
                let x = self.input_k(b, "KEY_OPTION", true);
                self.rt("key_down", &[x])
            }
            "sensing_touchingobject" => { let x = i!("TOUCHINGOBJECTMENU"); self.rt("touching", &[x]) }
            "sensing_touchingcolor" => { let x = i!("COLOR"); self.rt("touching_color", &[x]) }
            "sensing_coloristouchingcolor" => { let (x, y) = (i!("COLOR2"), i!("COLOR")); self.rt("color_touching", &[x, y]) }
            "sensing_of" => self.sensing_of(b),
            "procedures_call" => {
                self.ir.has_return = true;
                match self.call(b) { Some((p, a)) => self.e(E::Call(p, a)), None => self.c(EMPTY) }
            }
            "event_broadcast_menu" => {
                let (n, id) = field(b, "BROADCAST_OPTION");
                let nm = self.broadcast_name(id, &n);
                self.c(immortal(const_val(&nm, false)))
            }
            "sound_sounds_menu" => { let n = field(b, "SOUND_MENU").0; self.lit(&n, true) }
            "colour_picker" => { let n = field(b, "COLOUR").0; self.lit(&n, true) }
            "translate_getTranslate" => i!("WORDS"),
            "translate_getViewerLanguage" => self.c(value::string("en")),
            "music_getTempo" => self.rt("tempo", &[]),
            "videoSensing_videoOn" | "makeymakey_whenMakeyKeyPressed" => self.c(num(0.0)),
            _ => {
                // メニュー: 入力なし・フィールド1つ
                if b.get("inputs").map_or(0, |x| x.len()) == 0 {
                    if let Some(fl) = b.get("fields") {
                        if fl.len() == 1 {
                            let s = fl.entries().next().and_then(|(_, a)| a.at(0)).map(|x| x.str()).unwrap_or_default();
                            return self.lit(&s, keep);
                        }
                    }
                }
                self.c(num(0.0))
            }
        }
    }

    fn broadcast_name(&self, id: Option<Cow<'a, str>>, name: &str) -> String {
        if let Some(b) = id.and_then(|i| self.ir.broadcasts.iter().find(|b| b.0 == i)) { return b.1.clone() }
        let l = name.to_lowercase();
        self.ir.broadcasts.iter().find(|b| b.1.to_lowercase() == l).map(|b| b.1.clone()).unwrap_or_default()
    }

    fn sensing_of(&mut self, b: J<'a>) -> Eid {
        let p = field(b, "PROPERTY").0;
        let o = self.input(b, "OBJECT");
        let Some(c) = self.const_of(o) else {
            let pv = self.c(immortal(value::string(&p)));
            return self.rt("sensing_of", &[pv, o]);
        };
        let name = to_string(c);
        let t = if name == "_stage_" { 0 } else {
            match self.ir.targets.iter().position(|t| !t.stage && t.name == name) { Some(t) => t, None => return self.c(num(0.0)) }
        };
        let a = |a| E::OfAttr(t as u32, a);
        let e = match (&*p, t) {
            ("volume", _) => a(Attr::Volume),
            ("background #" | "backdrop #", 0) => a(Attr::Costume),
            ("x position", 1..) => a(Attr::RawX),
            ("y position", 1..) => a(Attr::RawY),
            ("direction", 1..) => a(Attr::Dir),
            ("size", 1..) => a(Attr::RawSize),
            ("costume #", 1..) => a(Attr::Costume),
            ("backdrop name", 0) | ("costume name", 1..) => {
                let pv = self.c(immortal(value::string(&p)));
                return self.rt("sensing_of", &[pv, o]);
            }
            _ => match self.ir.vars.iter().position(|v| v.target == t as u32 && !v.list && v.name == p) {
                Some(v) => E::OfVar(v as u32),
                None => return self.c(num(0.0)),
            },
        };
        self.e(e)
    }

    fn call(&mut self, b: J<'a>) -> Option<(u32, Args)> {
        let code = b.get("mutation")?.get("proccode")?.str();
        let (_, proto) = *self.ir.targets[self.t].procs.get(&code)?;
        let m = proto.get("mutation")?;
        let warp = self.warp || m.get("warp").map_or(false, |w| w.bool());
        let ids = m.get("argumentids").map(|x| x.str().into_owned()).unwrap_or_default();
        let defs = m.get("argumentdefaults").map(|x| x.str().into_owned()).unwrap_or_default();
        let ids: Vec<String> = str_array(&ids);
        let defs: Vec<String> = str_array(&defs);
        let mut a = Vec::with_capacity(ids.len());
        for (i, id) in ids.iter().enumerate() {
            let e = if self.raw_input(b, id).is_some() { self.input_k(b, id, true) }
                else { self.lit(defs.get(i).map_or("", |s| s), true) };
            a.push(e);
        }
        let key = (self.t, code.clone(), warp);
        let f = match self.variants.get(&key) {
            Some(&f) => f,
            None => {
                let f = self.ir.funcs.len() as u32;
                self.ir.funcs.push(Func { target: self.t as u32, warp, nparams: ids.len() as u32, body: Block { a: 0, n: 0 }, proc: true,
                    params: vec![0; ids.len()], pfrac: vec![false; ids.len()], pnum: Vec::new(), yields: false, retires: false, allocs: false, name: code.to_string() });
                self.variants.insert(key, f);
                self.todo.push((self.t, code, warp, f));
                f
            }
        };
        let a = self.args(&a);
        Some((f, a))
    }

    fn sub(&mut self, b: J<'a>, k: &str) -> Block {
        match self.raw_input(b, k).and_then(|x| self.block(x)) { Some(x) => self.stack(Some(x)), None => Block { a: 0, n: 0 } }
    }
    fn next(&self, b: J<'a>) -> Option<J<'a>> { b.get("next").filter(|x| x.is_str()).and_then(|x| self.block(x)) }
    fn stack(&mut self, mut b: Option<J<'a>>) -> Block {
        let mut v = Vec::new();
        while let Some(x) = b {
            if x.is_arr() { break }
            if let Some(s) = self.stmt(x) { v.push(s) }
            b = self.next(x);
        }
        let a = self.ir.st.len() as u32;
        self.ir.st.extend_from_slice(&v);
        Block { a, n: v.len() as u32 }
    }

    fn stmt(&mut self, b: J<'a>) -> Option<S> {
        let o = op(b);
        macro_rules! i { ($k:expr) => { self.input(b, $k) } }
        macro_rules! ik { ($k:expr) => { self.input_k(b, $k, true) } }
        let stage = self.t == 0;
        Some(match &*o {
            "data_setvariableto" => { let v = self.fvar(b, "VARIABLE", false); let x = ik!("VALUE"); S::Set(v, x) }
            "data_changevariableby" => {
                let v = self.fvar(b, "VARIABLE", false);
                let x = i!("VALUE");
                let y = self.e(E::Var(v));
                let s = self.bin(Bin::Add, y, x);
                S::Set(v, s)
            }
            "data_addtolist" => { let v = self.fvar(b, "LIST", true); let x = ik!("ITEM"); S::Add(v, x) }
            "data_deletealloflist" => S::Clear(self.fvar(b, "LIST", true)),
            "data_deleteoflist" => {
                let v = self.fvar(b, "LIST", true);
                let x = i!("INDEX");
                if self.is_const(x, "all") { S::Clear(v) } else { S::Del(v, x) }
            }
            "data_insertatlist" => { let v = self.fvar(b, "LIST", true); let x = i!("INDEX"); let y = ik!("ITEM"); S::Ins(v, x, y) }
            "data_replaceitemoflist" => { let v = self.fvar(b, "LIST", true); let x = i!("INDEX"); let y = ik!("ITEM"); S::Rep(v, x, y) }
            "data_showvariable" | "data_hidevariable" | "data_showlist" | "data_hidelist" => {
                let list = o.ends_with("list");
                let v = self.fvar(b, if list { "LIST" } else { "VARIABLE" }, list);
                let x = self.c(num(v as f64));
                let s = self.c(boolean(o.contains("show")));
                self.srt("show_var", &[x, s])
            }
            "control_if" => { let c = i!("CONDITION"); let x = self.sub(b, "SUBSTACK"); S::If(c, x, Block { a: 0, n: 0 }) }
            "control_if_else" => { let c = i!("CONDITION"); let x = self.sub(b, "SUBSTACK"); let y = self.sub(b, "SUBSTACK2"); S::If(c, x, y) }
            "control_all_at_once" => { let c = self.c(TRUE); let x = self.sub(b, "SUBSTACK"); S::If(c, x, Block { a: 0, n: 0 }) }
            "control_repeat" => { let c = i!("TIMES"); let x = self.sub(b, "SUBSTACK"); S::Repeat(c, x) }
            "control_forever" => { let c = self.c(TRUE); let x = self.sub(b, "SUBSTACK"); S::While(c, x, false) }
            "control_repeat_until" => {
                self.uses_timer = false;
                let c = i!("CONDITION");
                let stuck = self.uses_timer;
                let c = self.e(E::Un(Un::Not, c));
                let x = self.sub(b, "SUBSTACK");
                S::While(c, x, stuck)
            }
            "control_while" => { let c = i!("CONDITION"); let x = self.sub(b, "SUBSTACK"); S::While(c, x, false) }
            "control_for_each" => { let v = self.fvar(b, "VARIABLE", false); let c = i!("VALUE"); let x = self.sub(b, "SUBSTACK"); S::ForEach(v, c, x) }
            "control_wait" => { let x = i!("DURATION"); S::Wait(x) }
            "control_wait_until" => { let x = i!("CONDITION"); S::WaitUntil(x) }
            "control_stop" => match &*field(b, "STOP_OPTION").0 {
                "all" => S::StopAll,
                "other scripts in sprite" | "other scripts in stage" => self.srt("stop_others", &[]),
                "this script" => S::Return(None),
                _ => return None,
            },
            "control_create_clone_of" => { let x = i!("CLONE_OPTION"); self.srt("clone", &[x]) }
            "control_delete_this_clone" => S::DeleteClone,
            "control_clear_counter" => self.srt("clear_counter", &[]),
            "control_incr_counter" => self.srt("incr_counter", &[]),
            "event_broadcast" => { let x = i!("BROADCAST_INPUT"); self.srt("broadcast", &[x]) }
            "event_broadcastandwait" => { let x = i!("BROADCAST_INPUT"); let a = self.args(&[x]); S::Poll(r("broadcast_wait"), a) }
            "looks_switchbackdroptoandwait" => { let x = ik!("BACKDROP"); let a = self.args(&[x]); S::Poll(r("backdrop_wait"), a) }
            "motion_glidesecstoxy" => { let (x, y, z) = (i!("SECS"), i!("X"), i!("Y")); let a = self.args(&[x, y, z]); S::Poll(r("glide"), a) }
            "motion_glideto" => { let (x, y) = (i!("SECS"), i!("TO")); let a = self.args(&[x, y]); S::Poll(r("glide_to"), a) }
            "looks_sayforsecs" => { let (x, y) = (ik!("MESSAGE"), i!("SECS")); let a = self.args(&[x, y]); S::Promise(r("say_secs"), a) }
            "looks_thinkforsecs" => { let (x, y) = (ik!("MESSAGE"), i!("SECS")); let a = self.args(&[x, y]); S::Promise(r("think_secs"), a) }
            "sensing_askandwait" => { let x = ik!("QUESTION"); let a = self.args(&[x]); S::Promise(r("ask"), a) }
            "sound_playuntildone" => { let x = ik!("SOUND_MENU"); let a = self.args(&[x]); S::Promise(r("play_wait"), a) }
            "sound_play" => { let x = ik!("SOUND_MENU"); self.srt("play", &[x]) }
            "sound_setvolumeto" => { let x = i!("VOLUME"); let a = self.args(&[x]); S::Promise(r("set_volume"), a) }
            "sound_changevolumeby" => { let x = i!("VOLUME"); let a = self.args(&[x]); S::Promise(r("change_volume"), a) }
            "sound_seteffectto" | "sound_changeeffectby" => {
                let k = self.c(num(match &*field(b, "EFFECT").0.to_lowercase() { "pitch" => 0.0, "pan" => 1.0, _ => return None }));
                let x = i!("VALUE");
                let c = self.c(boolean(&*o == "sound_changeeffectby"));
                let a = self.args(&[k, x, c]);
                S::Promise(r("sound_effect"), a)
            }
            "sound_cleareffects" => self.srt("clear_sound_effects", &[]),
            "sound_stopallsounds" => self.srt("stop_sounds", &[]),
            "looks_say" => { let x = i!("MESSAGE"); self.srt("say", &[x]) }
            "looks_think" => { let x = i!("MESSAGE"); self.srt("think", &[x]) }
            "looks_show" => { let x = self.c(TRUE); self.srt("set_visible", &[x]) }
            "looks_hide" => { let x = self.c(FALSE); self.srt("set_visible", &[x]) }
            "looks_nextcostume" => self.srt("next_costume", &[]),
            "looks_nextbackdrop" => self.srt("next_backdrop", &[]),
            "looks_switchcostumeto" => { let x = ik!("COSTUME"); self.srt("set_costume", &[x]) }
            "looks_switchbackdropto" => { let x = ik!("BACKDROP"); self.srt("set_backdrop", &[x]) }
            "looks_setsizeto" => { let x = i!("SIZE"); self.srt("set_size", &[x]) }
            "looks_changesizeby" => { let x = i!("CHANGE"); let y = self.e(E::Attr(Attr::RawSize)); let s = self.bin(Bin::Add, y, x); self.srt("set_size_raw", &[s]) }
            "looks_seteffectto" | "looks_changeeffectby" => {
                let k = match &*field(b, "EFFECT").0.to_lowercase() {
                    "color" => 0, "fisheye" => 1, "whirl" => 2, "pixelate" => 3, "mosaic" => 4, "brightness" => 5, "ghost" => 6,
                    _ => return None,
                };
                let k = self.c(num(k as f64));
                let ch = &*o == "looks_changeeffectby";
                let x = if ch { i!("CHANGE") } else { i!("VALUE") };
                let c = self.c(boolean(ch));
                self.srt("set_effect", &[k, x, c])
            }
            "looks_cleargraphiceffects" => self.srt("clear_effects", &[]),
            "looks_gotofrontback" => { if stage { return None } let x = self.c(boolean(field(b, "FRONT_BACK").0 == "front")); self.srt("front_back", &[x]) }
            "looks_goforwardbackwardlayers" => {
                if stage { return None }
                let x = i!("NUM");
                let k = self.c(boolean(field(b, "FORWARD_BACKWARD").0 == "forward"));
                self.srt("layers", &[x, k])
            }
            "motion_movesteps" => { let x = i!("STEPS"); self.srt("move", &[x]) }
            "motion_gotoxy" => { let (x, y) = (i!("X"), i!("Y")); self.srt("goto", &[x, y]) }
            "motion_setx" => { let x = i!("X"); let y = self.e(E::Attr(Attr::RawY)); self.srt("goto_raw", &[x, y]) }
            "motion_sety" => { let y = i!("Y"); let x = self.e(E::Attr(Attr::RawX)); self.srt("goto_raw", &[x, y]) }
            "motion_changexby" => { let x = i!("DX"); let a = self.e(E::Attr(Attr::RawX)); let s = self.bin(Bin::Add, a, x); let y = self.e(E::Attr(Attr::RawY)); self.srt("goto_raw", &[s, y]) }
            "motion_changeyby" => { let x = i!("DY"); let a = self.e(E::Attr(Attr::RawY)); let s = self.bin(Bin::Add, a, x); let y = self.e(E::Attr(Attr::RawX)); self.srt("goto_raw", &[y, s]) }
            "motion_goto" => { let x = i!("TO"); self.srt("goto_target", &[x]) }
            "motion_turnright" => { let x = i!("DEGREES"); let a = self.e(E::Attr(Attr::Dir)); let s = self.bin(Bin::Add, a, x); self.srt("set_dir", &[s]) }
            "motion_turnleft" => { let x = i!("DEGREES"); let a = self.e(E::Attr(Attr::Dir)); let s = self.bin(Bin::Sub, a, x); self.srt("set_dir", &[s]) }
            "motion_pointindirection" => { let x = i!("DIRECTION"); self.srt("set_dir", &[x]) }
            "motion_pointtowards" => { let x = i!("TOWARDS"); self.srt("point_towards", &[x]) }
            "motion_ifonedgebounce" => self.srt("bounce", &[]),
            "motion_setrotationstyle" => {
                let k = match &*field(b, "STYLE").0 { "all around" => 0.0, "left-right" => 1.0, "don't rotate" => 2.0, _ => return None };
                let x = self.c(num(k));
                self.srt("rotation_style", &[x])
            }
            "sensing_resettimer" => self.srt("reset_timer", &[]),
            "sensing_setdragmode" => { let x = self.c(boolean(field(b, "DRAG_MODE").0 == "draggable")); self.srt("drag_mode", &[x]) }
            "pen_clear" => self.srt("pen_clear", &[]),
            "pen_stamp" => self.srt("pen_stamp", &[]),
            "pen_penDown" => self.srt("pen_down", &[]),
            "pen_penUp" => self.srt("pen_up", &[]),
            "pen_setPenColorToColor" => {
                let x = i!("COLOR");
                self.srt("pen_color", &[x])
            }
            "pen_setPenSizeTo" => { let x = i!("SIZE"); self.srt("pen_size", &[x]) }
            "pen_changePenSizeBy" => { let x = i!("SIZE"); self.srt("pen_size_by", &[x]) }
            "pen_setPenColorParamTo" | "pen_changePenColorParamBy" => {
                let p = i!("COLOR_PARAM");
                let x = i!("VALUE");
                let c = self.c(boolean(o.ends_with("By")));
                self.srt("pen_param", &[p, x, c])
            }
            "pen_setPenHueToNumber" => { let x = i!("HUE"); let k = self.c(num(0.0)); self.srt("pen_legacy", &[k, x]) }
            "pen_changePenHueBy" => { let x = i!("HUE"); let k = self.c(num(1.0)); self.srt("pen_legacy", &[k, x]) }
            "pen_setPenShadeToNumber" => { let x = i!("SHADE"); let k = self.c(num(2.0)); self.srt("pen_legacy", &[k, x]) }
            "pen_changePenShadeBy" => { let x = i!("SHADE"); let k = self.c(num(3.0)); self.srt("pen_legacy", &[k, x]) }
            "music_playDrumForBeats" | "music_midiPlayDrumForBeats" => { let (x, y) = (i!("DRUM"), i!("BEATS")); let a = self.args(&[x, y]); S::Poll(r("play_drum"), a) }
            "music_playNoteForBeats" => { let (x, y) = (i!("NOTE"), i!("BEATS")); let a = self.args(&[x, y]); S::Poll(r("play_note"), a) }
            "music_restForBeats" => { let x = i!("BEATS"); let a = self.args(&[x]); S::Poll(r("rest"), a) }
            "music_setInstrument" | "music_midiSetInstrument" => { let x = i!("INSTRUMENT"); self.srt("instrument", &[x]) }
            "music_setTempo" => { let x = i!("TEMPO"); let c = self.c(FALSE); self.srt("set_tempo", &[x, c]) }
            "music_changeTempo" => { let x = i!("TEMPO"); let c = self.c(TRUE); self.srt("set_tempo", &[x, c]) }
            "procedures_call" => { let (p, a) = self.call(b)?; S::Call(p, a) }
            "procedures_return" => { self.ir.has_return = true; let x = i!("VALUE"); S::Return(Some(x)) }
            _ => return None,
        })
    }
}

/// "[\"a\",\"b\"]" 形式
fn str_array(s: &str) -> Vec<String> {
    crate::json::parse(s.as_bytes()).map(|j| j.root().iter().map(|x| x.str().into_owned()).collect()).unwrap_or_default()
}

pub fn add_var<'a>(ir: &mut Ir<'a>, t: u32, id: Cow<'a, str>, name: Cow<'a, str>, list: bool, cloud: bool, init: V, items: Vec<V>) -> u32 {
    let i = ir.vars.len() as u32;
    let tg = &mut ir.targets[t as usize];
    let off = tg.nslots;
    tg.nslots += if list { 16 } else { 8 };
    tg.ids.insert(id.clone(), i);
    ir.vars.push(Var { name, target: t, off, list, cloud, init, items, ty: 0, frac: false, id });
    i
}

pub fn build<'a>(json: &'a Json<'a>, var_base: u32) -> Option<Ir<'a>> {
    let root = json.root();
    let mut ir = Ir {
        targets: Vec::new(), vars: Vec::new(), broadcasts: Vec::new(), ex: Vec::new(), st: Vec::new(), args: Vec::new(),
        funcs: Vec::new(), hats: Vec::new(), num_names: false, var_ex: Vec::new(), has_return: false,
    };
    let mut list: Vec<J> = root.get("targets")?.iter().collect();
    list.sort_by_key(|t| !t.get("isStage").map_or(false, |s| s.bool()));
    for (ti, t) in list.into_iter().enumerate() {
        let mut tg = Target {
            name: t.get("name")?.str(), stage: ti == 0, j: t, ids: HashMap::new(), blocks: HashMap::new(),
            order: Vec::new(), procs: HashMap::new(), nslots: var_base, cloneable: false,
        };
        if let Some(b) = t.get("blocks") {
            tg.blocks.reserve(b.len());
            for (k, v) in b.entries() {
                if v.is_arr() { continue }
                if v.get("topLevel").map_or(false, |x| x.bool()) { tg.order.push((k.clone(), v)) }
                tg.blocks.insert(k, v);
            }
        }
        for (_, d) in &tg.order {
            if op(*d) != "procedures_definition" { continue }
            let p = d.get("inputs").and_then(|i| i.get("custom_block")).and_then(|x| x.at(1)).and_then(|x| tg.blocks.get(&x.str()));
            if let Some(p) = p {
                if let Some(c) = p.get("mutation").and_then(|m| m.get("proccode")) { tg.procs.entry(c.str()).or_insert((*d, *p)); }
            }
        }
        for c in t.get("costumes")?.iter().chain(t.get("sounds").into_iter().flat_map(|s| s.iter())) {
            let n = c.get("name").map(|n| n.str()).unwrap_or_default();
            if is_num(const_val(&n, false)) { ir.num_names = true }
        }
        ir.targets.push(tg);
        for (id, v) in t.get("variables")?.entries() {
            let cloud = ti == 0 && v.at(2).map_or(false, |c| c.bool());
            add_var(&mut ir, ti as u32, id, v.at(0)?.str(), false, cloud, v.at(1)?.value(), Vec::new());
        }
        for (id, v) in t.get("lists")?.entries() {
            let items = v.at(1)?.take_list();
            add_var(&mut ir, ti as u32, id, v.at(0)?.str(), true, false, 0, items);
        }
        if let Some(b) = t.get("broadcasts") {
            for (id, n) in b.entries() { ir.broadcasts.push((id, n.str().into_owned())) }
        }
    }

    let mut variants = HashMap::new();
    let mut todo = Vec::new();
    // 未定義の変数は最初に参照したスプライトに作られる。TurboWarp は手前のスプライトから順にコンパイルする
    for ti in (0..ir.targets.len()).rev() {
        for (_, b) in std::mem::take(&mut ir.targets[ti].order) {
            let o = op(b);
            let kind = match &*o {
                "event_whenflagclicked" => HatKind::Flag,
                "event_whenkeypressed" => HatKind::Key(field(b, "KEY_OPTION").0.to_uppercase()),
                "event_whenthisspriteclicked" => HatKind::Click,
                "event_whenstageclicked" => HatKind::StageClick,
                "event_whenbackdropswitchesto" => HatKind::Backdrop(field(b, "BACKDROP").0.to_uppercase()),
                "event_whenbroadcastreceived" => HatKind::Broadcast(field(b, "BROADCAST_OPTION").0.to_uppercase()),
                "control_start_as_clone" => HatKind::Clone,
                "event_whengreaterthan" => HatKind::EdgeGreater,
                "event_whentouchingobject" => HatKind::EdgeTouch,
                _ => continue,
            };
            let mut bd = B { ir: &mut ir, t: ti, warp: false, params: Vec::new(), code: None, uses_timer: false, variants: &mut variants, todo: &mut todo };
            let pred = match kind {
                HatKind::EdgeGreater => {
                    let v = bd.input(b, "VALUE");
                    let m = field(b, "WHENGREATERTHANMENU").0.to_lowercase();
                    let x = if m == "timer" { bd.rt("timer", &[]) } else { bd.rt("loudness", &[]) };
                    let z = bd.c(num(0.0));
                    let v = bd.bin(Bin::Add, v, z);
                    Some(bd.bin(Bin::Lt, v, x))
                }
                HatKind::EdgeTouch => { let x = bd.input(b, "TOUCHINGOBJECTMENU"); Some(bd.rt("touching", &[x])) }
                _ => None,
            };
            let first = bd.next(b);
            let body = bd.stack(first);
            let func = ir.funcs.len() as u32;
            ir.funcs.push(Func { target: ti as u32, warp: false, nparams: 0, body, proc: false, params: Vec::new(), pfrac: Vec::new(), pnum: Vec::new(), yields: true, retires: true, allocs: true, name: o.to_string() });
            ir.hats.push(Hat { target: ti as u32, func, kind, pred });
        }
        while let Some((ti, code, warp, f)) = todo.pop() {
            let (def, proto) = ir.targets[ti].procs[&code];
            let names = proto.get("mutation").and_then(|m| m.get("argumentnames")).map(|x| x.str().into_owned()).unwrap_or_default();
            let params = str_array(&names).into_iter().map(Cow::Owned).collect();
            let mut bd = B { ir: &mut ir, t: ti, warp, params, code: Some(code), uses_timer: false, variants: &mut variants, todo: &mut todo };
            let _ = &bd.code;
            let first = bd.next(def);
            let body = bd.stack(first);
            ir.funcs[f as usize].body = body;
        }
    }
    ir.var_ex = vec![u32::MAX; ir.vars.len()];
    for i in 0..ir.ex.len() { if let E::Var(v) = ir.ex[i] { ir.var_ex[v as usize] = i as u32 } }
    Some(ir)
}
