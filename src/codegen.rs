//! IR → wasm バイト列。
use crate::ir::*;
use crate::value::*;
#[path = "ints.rs"]
mod ints;

/// ランタイム関数: 名前, 引数, 戻り値。
/// t=target n=数値(NaNでない) m=数値(NaN可) v=値 b=真偽 i=整数定数。型は戻り値 v のときの種類。
pub const RT: &[(&str, &str, char, u8)] = &[
    ("tonum", "v", 'n', 0), ("tobool", "v", 'b', 0), ("eq", "vv", 'b', 0), ("lt", "vv", 'b', 0),
    ("fmod", "mm", 'm', 0), ("sin", "m", 'm', 0), ("cos", "m", 'm', 0), ("tan", "m", 'm', 0),
    // ここは JS の Math.* をそのまま渡す
    ("asin", "m", 'm', 0), ("acos", "m", 'm', 0), ("atan", "m", 'm', 0), ("log", "m", 'm', 0), ("exp", "m", 'm', 0), ("pow", "mm", 'm', 0),
    ("list_get", "iv", 'v', ANY), ("list_get_num", "iv", 'n', 0), ("list_set", "ivv", ' ', 0), ("list_add", "iv", ' ', 0),
    ("list_ins", "ivv", ' ', 0), ("list_del", "iv", ' ', 0), ("list_clear", "i", ' ', 0),
    ("list_has", "iv", 'b', 0), ("list_find", "iv", 'i', 0), ("list_text", "i", 'v', STR),
    ("gc", "", ' ', 0), ("push", "ii", 'i', 0), ("now", "", 'n', 0), ("wait_begin", "", 'n', 0), ("poll", "t", 'i', 0),
    ("is_stuck", "", 'b', 0), ("stuck", "", ' ', 0), ("cloud", "i", ' ', 0),
    ("memo_begin", "i", 'i', 0), ("memo_end", "i", ' ', 0), ("watch_loop", "", ' ', 0),
    // ここから IR が直接使うもの
    ("random", "vv", 'm', 0), ("random_int", "nn", 'm', 0), ("random_float", "nn", 'm', 0), ("eq_s", "vv", 'b', 0), ("eq_n", "vm", 'b', 0), ("join", "vv", 'v', STR), ("letter", "nv", 'v', STR), ("length", "v", 'n', 0), ("letter2", "nvv", 'v', STR), ("contains", "vv", 'b', 0),
    ("last_key", "", 'v', STR), ("backdrop_name", "", 'v', STR), ("costume_name", "t", 'v', STR), ("answer", "", 'v', STR),
    ("username", "", 'v', STR), ("timer", "", 'n', 0), ("mouse_x", "", 'n', 0), ("mouse_y", "", 'n', 0), ("mouse_down", "", 'b', 0),
    ("days2000", "", 'n', 0), ("loudness", "", 'n', 0), ("counter", "", 'n', 0), ("current", "n", 'n', 0), ("distance", "tv", 'n', 0),
    ("key_down", "v", 'b', 0), ("touching", "tv", 'b', 0), ("touching_color", "tv", 'b', 0), ("color_touching", "tvv", 'b', 0),
    ("tempo", "", 'n', 0), ("sensing_of", "vv", 'v', ANY),
    ("show_var", "nb", ' ', 0), ("stop_others", "t", ' ', 0), ("clone", "tv", ' ', 0), ("clear_counter", "", ' ', 0), ("incr_counter", "", ' ', 0),
    ("broadcast", "v", ' ', 0), ("broadcast_wait", "v", 'i', 0), ("backdrop_wait", "v", 'i', 0), ("glide", "tnnnb", 'i', 0), ("glide_to", "tnvb", 'i', 0),
    ("say_secs", "tvn", 'i', 0), ("think_secs", "tvn", 'i', 0), ("ask", "tv", 'i', 0), ("play_wait", "tv", 'i', 0), ("play", "tv", ' ', 0),
    ("set_volume", "tn", 'i', 0), ("change_volume", "tn", 'i', 0), ("sound_effect", "tnnb", 'i', 0), ("clear_sound_effects", "t", ' ', 0), ("stop_sounds", "", ' ', 0),
    ("say", "tv", ' ', 0), ("think", "tv", ' ', 0), ("set_visible", "tb", ' ', 0), ("next_costume", "t", ' ', 0), ("next_backdrop", "", ' ', 0),
    ("set_costume", "tv", ' ', 0), ("set_backdrop", "v", ' ', 0), ("set_size", "tn", ' ', 0), ("set_size_raw", "tm", ' ', 0),
    ("set_effect", "tnnb", ' ', 0), ("clear_effects", "t", ' ', 0), ("front_back", "tb", ' ', 0), ("layers", "tnb", ' ', 0),
    ("move", "tn", ' ', 0), ("goto", "tnn", ' ', 0), ("goto_raw", "tmm", ' ', 0), ("goto_target", "tv", ' ', 0), ("set_dir", "tn", ' ', 0), ("point_towards", "tv", ' ', 0),
    ("bounce", "t", ' ', 0), ("rotation_style", "tn", ' ', 0), ("reset_timer", "", ' ', 0), ("drag_mode", "tb", ' ', 0),
    ("pen_clear", "", ' ', 0), ("pen_stamp", "t", ' ', 0), ("pen_down", "t", ' ', 0), ("pen_up", "t", ' ', 0), ("pen_color", "tv", ' ', 0),
    ("pen_size", "tn", ' ', 0), ("pen_size_by", "tn", ' ', 0), ("pen_param", "tvnb", ' ', 0), ("pen_legacy", "tnn", ' ', 0),
    ("play_drum", "nnb", 'i', 0), ("play_note", "nnb", 'i', 0), ("rest", "nb", 'i', 0), ("instrument", "n", ' ', 0), ("set_tempo", "nb", ' ', 0),
];
pub const fn id(n: &str) -> u32 {
    let mut i = 0;
    while i < RT.len() {
        let (a, b) = (RT[i].0.as_bytes(), n.as_bytes());
        if a.len() == b.len() {
            let mut j = 0;
            while j < a.len() && a[j] == b[j] { j += 1 }
            if j == a.len() { return i as u32 }
        }
        i += 1;
    }
    panic!()
}

const I32: u8 = 0x7F;
const I64: u8 = 0x7E;
const F64: u8 = 0x7C;
const VOID: u8 = 0x40;

// 命令
mod o {
    pub const BLOCK: u8 = 0x02; pub const LOOP: u8 = 0x03; pub const IF: u8 = 0x04; pub const ELSE: u8 = 0x05; pub const END: u8 = 0x0B;
    pub const BR: u8 = 0x0C; pub const BR_IF: u8 = 0x0D; pub const RETURN: u8 = 0x0F; pub const DROP: u8 = 0x1A; pub const SELECT: u8 = 0x1B;
    pub const I_EQZ: u8 = 0x45; pub const I_NE: u8 = 0x47; pub const I_LTU: u8 = 0x49; pub const I_GEU: u8 = 0x4F; pub const I_ADD: u8 = 0x6A;
    pub const I_AND: u8 = 0x71; pub const I_OR: u8 = 0x72; pub const I_SHL: u8 = 0x74;
    pub const F_EQ: u8 = 0x61; pub const F_NE: u8 = 0x62; pub const F_LT: u8 = 0x63; pub const F_GT: u8 = 0x64; pub const F_GE: u8 = 0x66;
    pub const F_ABS: u8 = 0x99; pub const F_CEIL: u8 = 0x9B; pub const F_FLOOR: u8 = 0x9C; pub const F_SQRT: u8 = 0x9F;
    pub const F_ADD: u8 = 0xA0; pub const F_SUB: u8 = 0xA1; pub const F_MUL: u8 = 0xA2; pub const F_DIV: u8 = 0xA3; pub const F_COPYSIGN: u8 = 0xA6;
    pub const F_FROM_I: u8 = 0xB7; pub const F_FROM_U: u8 = 0xB8; pub const I64_BITS: u8 = 0xBD; pub const F_BITS: u8 = 0xBF;
}

pub fn leb(v: &mut Vec<u8>, mut n: u32) {
    loop { let b = n as u8 & 127; n >>= 7; if n == 0 { v.push(b); return } v.push(b | 128) }
}
fn sleb(v: &mut Vec<u8>, mut n: i64) {
    loop {
        let b = n as u8 & 127;
        n >>= 7;
        if (n == 0 && b & 64 == 0) || (n == -1 && b & 64 != 0) { v.push(b); return }
        v.push(b | 128)
    }
}

/// 生成コードが使う固定番地
pub struct Env {
    pub gc_flag: u32, pub shadow: u32, pub ret: u32, pub args: u32,
    /// 各targetの実体の番地
    pub targets: Vec<u32>,
    pub off: AttrOff,
}
#[derive(Clone, Copy)]
pub struct AttrOff { pub x: u32, pub y: u32, pub dir: u32, pub size: u32, pub volume: u32, pub costume: u32 }

/// 計算済みの値。mode 0: 値そのもの, 1: 添字(i32), 2: 数値リストの要素(範囲外は0), 3: ループの前で数値に直した値, 4: 数値としてだけ使えるリストの要素 (範囲外は0、範囲内はそのまま)
#[derive(Clone, Copy, PartialEq)]
struct Av { key: u32, mode: u8, local: u32 }

struct Prom { var: u32, local: u32, len: u32, dirty: bool, through: bool }

struct G<'a, 'b> {
    ir: &'b Ir<'a>, env: &'b Env, an: &'b Analysis, f: usize,
    c: Vec<u8>, locals: Vec<u8>, base: u32, free_f: Vec<u32>, free_i: Vec<u32>,
    saved: Vec<(Eid, u32)>, prom: Vec<Prom>, depth: u32,
    coro: bool, ss: u32, // shadow stack を使うなら その位置を持つローカル
    // 状態機械
    seg_starts: Vec<usize>, labels: Vec<u32>, fix_br: Vec<(usize, u32, u32)>, fix_const: Vec<(usize, u32)>, st: u32,
    nslots: u32, cont: Vec<u32>, table: u32,
    /// 展開中の手続き: (引数のローカル, 抜けるときのブロック深さ)
    inl: Vec<(Vec<u32>, u32, usize)>, inl_f: Vec<usize>, budget: u32,
    /// 実際に呼び出しが生成された関数 (全て展開されたものは本体を作らない)
    called: Vec<bool>, todo: Vec<u32>,
    /// 範囲内と確認済みの添字: (リスト, 添字の変数の番号, 最小, 最大)
    checked: Vec<(u32, u32, i32, i32)>, dup: u32,
    /// ループの間ずっと範囲内と確かめてある添字: (リスト, 添字の変数の番号, 先頭の要素の1つ手前の番地)
    sure: Vec<(u32, u32, u32)>,
    /// めったに通らない道がある分岐の位置と、条件が真になるのが普通か。V8 はこれで、遅い道の呼び出しのための退避を速い道に置かなくなる。
    /// NaN の検査・比較・リストの範囲検査だけに付ける。整数のループの入口・剰余・文字列・GC の確認などにも付けると、かえって遅くなった
    hints: Vec<(u32, bool)>,
    avail: Vec<Av>, nocache: u32, scope: u32, deferred: Vec<(u32, bool)>,
    /// 結果を再利用する手続きの番号 / 呼び出しを見張る関数か / 非中断のループの深さ
    memo: crate::memo::Plan, loops: u32,
    /// 今のループで整数として持っている変数 / 整数版を作ってよい残りの大きさ
    im: ints::IntMode, free_l: Vec<u32>, idup: u32,
    /// ここまでに必ず BUSY を立てているか / 手続きごとに、呼ぶと何かが変わり得るか (0: 未調査, 1: 変わり得る, 2: 変わらない)
    stirred: bool, stirs: Vec<u8>,
}

pub struct Analysis {
    pub sy: Vec<bool>, // 文が yield するか
    pub reads: Vec<Vec<u64>>, pub writes: Vec<Vec<u64>>,
    pub items: Vec<Vec<u64>>, // 要素の置き換えも含めて変わるリスト
    pub canon: Vec<u32>, pub deps: Vec<u64>, pub has_param: Vec<bool>,
    /// 呼び出し箇所に展開する手続きと、その大きさ
    pub inline: Vec<bool>, pub size: Vec<u32>, pub has_random: bool,
    /// 呼び出すと変わり得るものの集合 (deps と同じ形)
    pub mask: Vec<u64>,
}
#[inline(always)]
fn has(s: &[u64], i: u32) -> bool { s[i as usize / 64] >> (i % 64) & 1 == 1 }
#[inline(always)]
fn put(s: &mut [u64], i: u32) { s[i as usize / 64] |= 1 << (i % 64) }

// ---- 型推論と解析 ----

pub fn ty(ir: &Ir, func: usize, e: Eid) -> u8 {
    match ir.ex[e as usize] {
        E::Const(v) => ty_of(v),
        E::Var(v) | E::OfVar(v) => ir.vars[v as usize].ty,
        E::Param(p) => ir.funcs[func].params.get(p as usize).copied().unwrap_or(NUM),
        E::Bin(b, ..) => match b {
            Bin::Eq | Bin::Lt | Bin::And | Bin::Or => BOOL,
            _ => if ir.nan[e as usize] { NUM | NANT } else { NUM },
        },
        E::Un(u, _) => if u == Un::Not { BOOL } else if ir.nan[e as usize] { NUM | NANT } else { NUM },
        E::ListGet(l, _) => ir.vars[l as usize].ty | STR,
        E::ListLen(_) | E::ListFind(..) | E::Attr(_) | E::OfAttr(..) => NUM,
        E::ListHas(..) => BOOL,
        E::ListText(_) => STR,
        E::Call(..) => ANY,
        E::Rt(r, _) => match RT[r as usize].2 { 'n' => NUM, 'm' => NUM | NANT, 'b' => BOOL, _ => RT[r as usize].3 },
    }
}
/// 式の (絶対値の上限, NaN になり得るか)。変数の型によらない。部品の上限は bnd にある
pub fn range(ir: &Ir, bnd: &[f64], e: usize) -> (f64, bool) {
    const INF: f64 = f64::INFINITY;
    let bound = |e: Eid| bnd[e as usize];
    let inf = |e: Eid| bound(e) == INF;
    let nz = |e: Eid| matches!(ir.ex[e as usize], E::Const(c) if to_num(c) != 0.0 && to_num(c).is_finite());
    match ir.ex[e] {
        E::Const(v) => (to_num(v).abs(), false),
        E::ListLen(_) | E::ListFind(..) => (4294967296.0, false),
        E::Attr(Attr::Dir) | E::OfAttr(_, Attr::Dir) => (360.0, false),
        E::Attr(Attr::Costume) | E::OfAttr(_, Attr::Costume) => (1e9, false),
        E::Un(u, x) => match u {
            Un::Sin | Un::Cos => if inf(x) { (INF, true) } else { (1.0, false) },
            Un::Tan => (INF, inf(x)),
            Un::Round | Un::Floor | Un::Ceil => (bound(x) + 1.0, false),
            Un::Abs => (bound(x), false),
            Un::Atan => (90.0, false),
            Un::Not => (1.0, false),
            Un::Exp | Un::Pow10 => (INF, false),
            _ => (INF, true),
        },
        E::Bin(b, x, y) => match b {
            Bin::Add | Bin::Sub => (bound(x) + bound(y), inf(x) && inf(y)),
            Bin::Mul => { let r = bound(x) * bound(y); (if r == r { r } else { INF }, !(nz(x) || nz(y)) && (inf(x) || inf(y))) }
            Bin::Div => (match ir.ex[y as usize] { E::Const(c) if to_num(c) != 0.0 => bound(x) / to_num(c).abs(), _ => INF }, !nz(y)),
            Bin::Mod => (match ir.ex[y as usize] { E::Const(c) if to_num(c) != 0.0 => to_num(c).abs(), _ => INF }, inf(x) || !nz(y)),
            _ => (1.0, false),
        },
        E::Rt(r, _) if is!(r, "length" | "mouse_x" | "mouse_y" | "current" | "timer" | "days2000") => (1e15, false),
        _ => (INF, false),
    }
}

pub fn each_child(ir: &Ir, e: Eid, f: &mut impl FnMut(Eid)) {
    match ir.ex[e as usize] {
        E::Bin(_, a, b) => { f(a); f(b) }
        E::Un(_, a) | E::ListGet(_, a) | E::ListHas(_, a) | E::ListFind(_, a) => f(a),
        E::Rt(_, (a, n)) | E::Call(_, (a, n)) => for i in a..a + n { f(ir.args[i as usize]) },
        _ => {}
    }
}
pub fn stmt_exprs(ir: &Ir, s: S, f: &mut impl FnMut(Eid)) {
    match s {
        S::Set(_, a) | S::Add(_, a) | S::Del(_, a) | S::If(a, ..) | S::Repeat(a, _) | S::While(a, ..) | S::ForEach(_, a, _) | S::Return(Some(a)) | S::Wait(a) | S::WaitUntil(a) => f(a),
        S::Ins(_, a, b) | S::Rep(_, a, b) => { f(a); f(b) }
        S::Call(_, (a, n)) | S::Rt(_, (a, n)) | S::Poll(_, (a, n)) | S::Promise(_, (a, n)) => for i in a..a + n { f(ir.args[i as usize]) },
        _ => {}
    }
}
fn stmt_blocks(s: S) -> [Block; 2] {
    const Z: Block = Block { a: 0, n: 0 };
    match s { S::If(_, a, b) => [a, b], S::Repeat(_, a) | S::While(_, a, _) | S::ForEach(_, _, a) => [a, Z], _ => [Z, Z] }
}

/// 数値にしたとき小数になり得るか (整数または±∞・NaN なら false)
pub fn frac(ir: &Ir, f: usize, e: Eid) -> bool {
    match ir.ex[e as usize] {
        E::Const(v) => to_num(v).fract() != 0.0,
        E::Var(v) | E::OfVar(v) | E::ListGet(v, _) => ir.vars[v as usize].frac,
        E::Param(p) => ir.funcs[f].pfrac.get(p as usize).copied().unwrap_or(false),
        E::Bin(b, x, y) => match b { Bin::Div => true, Bin::Add | Bin::Sub | Bin::Mul | Bin::Mod => frac(ir, f, x) || frac(ir, f, y), _ => false },
        E::Un(u, x) => match u { Un::Abs => frac(ir, f, x), Un::Not | Un::Round | Un::Floor | Un::Ceil => false, _ => true },
        E::ListLen(_) | E::ListFind(..) | E::ListHas(..) | E::Attr(Attr::Costume | Attr::Size) | E::OfAttr(_, Attr::Costume) => false,
        E::Rt(r, (a, _)) => match r {
            _ if is!(r, "letter" | "length" | "key_down" | "touching" | "touching_color" | "color_touching" | "contains" | "mouse_down" | "current" | "counter") => false,
            _ if is!(r, "random") => [ir.args[a as usize], ir.args[a as usize + 1]].iter().any(|&x| ty(ir, f, x) & STR != 0 || frac(ir, f, x)),
            _ => true,
        },
        _ => true,
    }
}
fn frac_of(v: V) -> bool { to_num(v).fract() != 0.0 }

fn span(r: (u32, u32)) -> std::ops::Range<usize> { r.0 as usize..r.1 as usize }

/// 数値の文脈でしか読まれない引数を探す
fn numeric_params(ir: &mut Ir) {
    // "last" 等がどこかに (添字の定数以外で) 現れるなら、添字は数値の文脈とみなせない
    let special = |v: V| [&b"last"[..], b"random", b"any", b"all"].iter().any(|s| v == latin(s));
    let index_num = !ir.vars.iter().any(|v| v.special) && {
        let mut lit = vec![false; ir.ex.len()];
        for s in &ir.st { if let S::Del(_, i) | S::Ins(_, i, _) | S::Rep(_, i, _) = s { lit[*i as usize] = true } }
        for e in &ir.ex { if let E::ListGet(_, i) = e { lit[*i as usize] = true } }
        !ir.ex.iter().enumerate().any(|(i, e)| matches!(e, E::Const(v) if special(*v)) && !lit[i])
    };
    let mut ok: Vec<Vec<bool>> = ir.funcs.iter().map(|f| vec![!ir.has_return; f.nparams as usize]).collect();
    // 引数がそのまま別の手続きの引数へ渡る箇所: (渡す側, 渡される側)
    let mut pass: Vec<((usize, u32), (u32, u32))> = Vec::new();
    // (式, 数値の文脈か)
    let mut q: Vec<(Eid, bool)> = Vec::new();
    if !ir.has_return {
        for f in 0..ir.funcs.len() {
            if ok[f].is_empty() { continue }
            for s in &ir.st[span(ir.funcs[f].st)] {
                match *s {
                    S::Repeat(e, _) | S::ForEach(_, e, _) | S::Wait(e) => q.push((e, true)),
                    S::Ins(_, i, e) | S::Rep(_, i, e) => { q.push((i, index_num)); q.push((e, false)) }
                    S::Del(_, i) => q.push((i, index_num)),
                    S::Call(p, (a, n)) => for i in 0..n {
                        let e = ir.args[(a + i) as usize];
                        if let E::Param(x) = ir.ex[e as usize] { pass.push(((f, x), (p, i))) } else { q.push((e, false)) }
                    },
                    S::Rt(r, a) | S::Poll(r, a) | S::Promise(r, a) => rt_ctx(ir, r, a, &mut q),
                    s => stmt_exprs(ir, s, &mut |e| q.push((e, false))),
                }
            }
            while let Some((e, num)) = q.pop() {
                match ir.ex[e as usize] {
                    E::Param(p) => if !num { ok[f][p as usize] = false },
                    E::Bin(b, x, y) => { let n = matches!(b, Bin::Add | Bin::Sub | Bin::Mul | Bin::Div | Bin::Mod); q.push((x, n)); q.push((y, n)) }
                    E::Un(u, x) => q.push((x, u != Un::Not)),
                    E::ListGet(_, i) => q.push((i, index_num)),
                    E::Rt(r, a) => rt_ctx(ir, r, a, &mut q),
                    _ => each_child(ir, e, &mut |c| q.push((c, false))),
                }
            }
        }
        loop {
            let mut ch = false;
            for &((f, x), (p, i)) in pass.iter().rev() { if ok[f][x as usize] && !ok[p as usize][i as usize] { ok[f][x as usize] = false; ch = true } }
            if !ch { break }
        }
    }
    for (f, o) in ir.funcs.iter_mut().zip(ok) { f.pnum = o }
}
fn rt_ctx(ir: &Ir, r: u16, a: Args, q: &mut Vec<(Eid, bool)>) {
    for (i, k) in RT[r as usize].1.bytes().filter(|&k| k != b't').enumerate() { q.push((ir.args[a.0 as usize + i], k == b'n' || k == b'm')) }
}

pub fn analyze(ir: &mut Ir) -> Analysis {
    let nf = ir.funcs.len();
    numeric_params(ir);
    if ir.has_return {
        for i in 0..ir.ex.len() { if let E::Call(p, _) = ir.ex[i] { ir.funcs[p as usize].params.fill(ANY); ir.funcs[p as usize].pfrac.fill(true) } }
    }
    // 型: 書き込まれる値の和集合の不動点。値の出どころが他の変数や引数に依らないものは1回だけ見ればよい
    let mut again: Vec<(u32, u32, u32, u32)> = Vec::new(); // 関数, 式, 行き先 (変数 or 手続き), 引数の番号+1
    fn join_ty(ir: &mut Ir, (f, e, d, i): (u32, u32, u32, u32)) -> bool {
        let (t0, f0) = if i == 0 { let v = &ir.vars[d as usize]; (v.ty, v.frac) } else { let q = &ir.funcs[d as usize]; (q.params[i as usize - 1], q.pfrac[i as usize - 1]) };
        let mut t = t0 | if t0 == ANY { ANY } else { ty(ir, f as usize, e) };
        if i > 0 && ir.funcs[d as usize].pnum[i as usize - 1] { t = t0 | NUM }
        let fr = f0 || frac(ir, f as usize, e);
        if t == t0 && fr == f0 { return false }
        if i == 0 { let v = &mut ir.vars[d as usize]; v.ty = t; v.frac = fr } else { let q = &mut ir.funcs[d as usize]; q.params[i as usize - 1] = t; q.pfrac[i as usize - 1] = fr }
        true
    }
    fn fixed(ir: &Ir, e: Eid) -> bool {
        match ir.ex[e as usize] {
            E::Const(_) | E::ListLen(_) | E::ListFind(..) | E::ListHas(..) | E::Attr(_) | E::OfAttr(..) | E::ListText(_) | E::Call(..) => true,
            E::Var(_) | E::OfVar(_) | E::Param(_) | E::ListGet(..) => false,
            E::Bin(_, x, y) => fixed(ir, x) && fixed(ir, y),
            E::Un(_, x) => fixed(ir, x),
            E::Rt(r, _) => !is!(r, "random"),
        }
    }
    for f in 0..nf {
        for si in span(ir.funcs[f].st) {
            match ir.st[si] {
                S::Set(v, e) | S::Add(v, e) | S::Ins(v, _, e) | S::Rep(v, _, e) => { let x = (f as u32, e, v, 0); join_ty(ir, x); if !fixed(ir, e) { again.push(x) } }
                S::ForEach(v, ..) => ir.vars[v as usize].ty |= NUM,
                S::Call(p, (a, n)) => for i in 0..n { let e = ir.args[(a + i) as usize]; let x = (f as u32, e, p, i + 1); join_ty(ir, x); if !fixed(ir, e) { again.push(x) } },
                _ => {}
            }
        }
    }
    loop {
        let mut changed = false;
        for &x in &again { changed |= join_ty(ir, x) }
        if !changed { break }
    }
    // yield / retire / alloc / 読み書き集合
    let words = ir.vars.len() / 64 + 1;
    let mut an = Analysis { sy: vec![false; ir.st.len()], reads: vec![vec![0; words]; nf], writes: vec![vec![0; words]; nf], items: vec![vec![0; words]; nf], canon: Vec::new(), deps: Vec::new(), has_param: Vec::new(), inline: Vec::new(), size: Vec::new(), has_random: false, mask: Vec::new() };
    let mut calls: Vec<Vec<u32>> = vec![Vec::new(); nf]; // 文としての呼び出し
    let mut ecalls: Vec<Vec<u32>> = vec![Vec::new(); nf]; // 式としての呼び出し
    let mut sites = vec![0u32; nf];
    for f in 0..nf {
        let (mut ret, mut al, mut yl) = (false, false, false);
        let warp = ir.funcs[f].warp;
        let (st, ex) = (span(ir.funcs[f].st), span(ir.funcs[f].ex));
        let mut n = (st.len() + ex.len()) as u32;
        for s in &ir.st[st] {
            match *s {
                S::Set(v, _) => put(&mut an.writes[f], v),
                S::Add(v, _) | S::Del(v, _) | S::Clear(v) | S::Ins(v, ..) => put(&mut an.writes[f], v),
                S::Rep(v, ..) => put(&mut an.items[f], v),
                S::Call(p, _) => { calls[f].push(p); sites[p as usize] += 1; n += 2; yl |= p as usize == f && !warp }
                S::StopAll | S::DeleteClone => ret = true,
                S::Rt(r, _) => if reads_all(r) { an.reads[f].fill(!0) },
                S::ForEach(v, ..) => { put(&mut an.writes[f], v); yl |= !warp }
                S::Repeat(..) | S::While(_, _, false) => yl |= !warp,
                S::While(_, _, true) | S::Wait(_) | S::WaitUntil(_) | S::Poll(..) | S::Promise(..) => yl = true,
                _ => {}
            }
        }
        for e in &ir.ex[ex] {
            match *e {
                E::Var(v) | E::OfVar(v) => put(&mut an.reads[f], v),
                E::Rt(r, _) => { al |= RT[r as usize].2 == 'v'; if reads_all(r) { an.reads[f].fill(!0) } }
                E::ListText(_) => al = true,
                E::Call(p, _) => ecalls[f].push(p),
                _ => {}
            }
        }
        for c in [&mut calls[f], &mut ecalls[f]] { c.sort_unstable(); c.dedup(); c.retain(|&p| p as usize != f) }
        an.size.push(n);
        let fun = &mut ir.funcs[f];
        if fun.proc { fun.retires = ret; fun.allocs = al; fun.yields = yl }
    }
    loop {
        let mut changed = false;
        // 呼び出し先は後ろの番号になりやすいので、後ろから
        for f in (0..nf).rev() {
            for (i, &p) in calls[f].iter().chain(&ecalls[f]).enumerate() {
                let p = p as usize;
                for s in [&mut an.reads, &mut an.writes, &mut an.items] {
                    for w in 0..words { let x = s[p][w]; if s[f][w] | x != s[f][w] { s[f][w] |= x; changed = true } }
                }
                let (r, a, y) = (ir.funcs[p].retires, ir.funcs[p].allocs, i < calls[f].len() && ir.funcs[p].yields);
                let g = &mut ir.funcs[f];
                if r && !g.retires || a && !g.allocs || y && !g.yields { g.retires |= r; g.allocs |= a; g.yields |= y; changed = true }
            }
        }
        if !changed { break }
    }
    // 各文が yield するか。内側の文が先に並ぶので1回で決まる
    for f in 0..nf {
        if !ir.funcs[f].yields { continue }
        let warp = ir.funcs[f].warp;
        for si in span(ir.funcs[f].st) {
            let s = ir.st[si];
            an.sy[si] = match s {
                S::Repeat(..) | S::ForEach(..) | S::While(_, _, false) if !warp => true,
                S::While(_, _, true) | S::Wait(_) | S::WaitUntil(_) | S::Poll(..) | S::Promise(..) => true,
                S::Call(p, _) => ir.funcs[p as usize].yields || (p as usize == f && !warp),
                _ => stmt_blocks(s).iter().any(|b| (b.a..b.a + b.n).any(|i| an.sy[i as usize])),
            };
        }
    }
    // 呼び出しで変わり得る変数 (折り畳んだ集合)
    for f in 0..nf {
        let mut m = ATTR;
        for s in [&an.writes[f], &an.items[f]] {
            for (w, &b) in s.iter().enumerate() { let mut b = b; while b != 0 { m |= bit(w as u32 * 64 + b.trailing_zeros()); b &= b - 1 } }
        }
        an.mask.push(m);
    }
    canonicalize(ir, &mut an);
    // 展開する手続きを選ぶ
    for (f, x) in ir.funcs.iter().enumerate() {
        an.inline.push(x.proc && !x.yields && !x.retires && !x.allocs && !ir.has_return && (an.size[f] <= 90 || sites[f] == 1 && an.size[f] <= 500));
    }
    an
}

const NOCACHE: u32 = u32::MAX;
const ATTR: u64 = 1 << 63;
fn bit(v: u32) -> u64 { 1 << (v % 63) }
/// 構造が同じ純粋な式に同じ番号を付ける。deps は依存する変数の集合 (63で折り畳んだ近似)
fn canonicalize(ir: &Ir, an: &mut Analysis) {
    let (random, any) = (latin(b"random"), latin(b"any"));
    an.has_random = ir.vars.iter().any(|v| v.rand) || ir.ex.iter().any(|e| matches!(*e, E::Const(v) if v == random || v == any));
    let mut map: std::collections::HashMap<(u8, u64, u32), u32, Fx> = Default::default();
    an.canon = vec![NOCACHE; ir.ex.len()];
    for (i, &e) in ir.ex.iter().enumerate() {
        let c = |x: Eid| an.canon[x as usize];
        let d = |x: Eid| an.deps[an.canon[x as usize] as usize];
        let (k, dep) = match e {
            E::Const(v) => ((0, v, 0), 0),
            E::Var(v) => ((1, v as u64, 0), bit(v)),
            E::OfVar(v) => ((2, v as u64, 0), bit(v)),
            E::Param(p) => ((3, p as u64, 0), 0),
            E::Bin(b, x, y) if c(x) != NOCACHE && c(y) != NOCACHE => ((8 + b as u8, c(x) as u64, c(y)), d(x) | d(y)),
            E::Un(u, x) if c(x) != NOCACHE => ((32 + u as u8, c(x) as u64, 0), d(x)),
            E::ListGet(l, x) if c(x) != NOCACHE => ((4, l as u64, c(x)), bit(l) | d(x)),
            E::ListLen(l) => ((5, l as u64, 0), bit(l)),
            E::Attr(a) => ((6, a as u64, 0), ATTR),
            E::OfAttr(t, a) => ((7, a as u64, t), ATTR),
            _ => continue,
        };
        let n = map.len() as u32;
        let id = *map.entry(k).or_insert(n);
        if id == n {
            an.deps.push(dep);
            let hp = |x: Eid| an.has_param[an.canon[x as usize] as usize];
            let p = match e { E::Param(_) => true, E::Bin(_, x, y) => hp(x) || hp(y), E::Un(_, x) | E::ListGet(_, x) => hp(x), _ => false };
            an.has_param.push(p);
        }
        an.canon[i] = id;
    }
}
#[derive(Default)]
pub struct Fx(u64);
impl std::hash::Hasher for Fx {
    fn write(&mut self, b: &[u8]) {
        let mut c = b.chunks_exact(8);
        for x in &mut c { self.write_u64(u64::from_le_bytes(x.try_into().unwrap())) }
        let mut t = [0; 8];
        t[..c.remainder().len()].copy_from_slice(c.remainder());
        self.write_u64(u64::from_le_bytes(t));
    }
    fn write_u8(&mut self, x: u8) { self.write_u64(x as u64) }
    fn write_u32(&mut self, x: u32) { self.write_u64(x as u64) }
    fn write_u64(&mut self, x: u64) { self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95) }
    fn finish(&self) -> u64 { self.0 ^ self.0 >> 32 }
}
impl std::hash::BuildHasher for Fx { type Hasher = Fx; fn build_hasher(&self) -> Fx { Fx(0) } }
pub fn reads_all(r: u16) -> bool { is!(r, "clone" | "sensing_of") }

// ---- 生成 ----

impl Analysis {
    /// 変数そのものを表す式の番号
    pub fn canon_var(&self, ir: &Ir, v: u32) -> u32 { let e = ir.var_ex[v as usize]; if e == u32::MAX { NOCACHE } else { self.canon[e as usize] } }
}

impl G<'_, '_> {
    #[inline(always)]
    fn op(&mut self, b: u8) { self.c.push(b) }
    fn u(&mut self, b: u8, n: u32) { self.c.push(b); leb(&mut self.c, n) }
    fn get(&mut self, l: u32) { self.u(0x20, l) }
    fn set(&mut self, l: u32) { self.u(0x21, l) }
    fn tee(&mut self, l: u32) { self.u(0x22, l) }
    fn ic(&mut self, n: i32) { self.op(0x41); sleb(&mut self.c, n as i64) }
    fn fc(&mut self, bits: u64) { self.op(0x44); self.c.extend_from_slice(&bits.to_le_bytes()) }
    fn mem(&mut self, op: u8, align: u8, off: u32) { self.op(op); self.op(align); leb(&mut self.c, off) }
    fn fload(&mut self, off: u32) { self.mem(0x2B, 3, off) }
    fn fstore(&mut self, off: u32) { self.mem(0x39, 3, off) }
    fn iload(&mut self, off: u32) { self.mem(0x28, 2, off) }
    fn istore(&mut self, off: u32) { self.mem(0x36, 2, off) }
    fn call(&mut self, r: u32) {
        self.u(0x10, r);
        if self.memo.any && crate::memo::impure(r) { let at = &raw const crate::memo::TAINT as u32; self.ic(0); self.ic(1); self.istore(at) }
    }
    fn trunc(&mut self) { self.op(0xFC); self.op(2) }
    /// 次に出す if か br_if の条件が、普通は likely になる
    fn hint(&mut self, likely: bool) { self.hints.push((self.c.len() as u32, likely)) }
    fn open(&mut self, op: u8, ty: u8) { self.op(op); self.op(ty); self.depth += 1 }
    fn end(&mut self) { self.op(o::END); self.depth -= 1 }

    fn local(&mut self, t: u8) -> u32 {
        let free = if t == F64 { &mut self.free_f } else if t == I64 { &mut self.free_l } else { &mut self.free_i };
        if let Some(l) = free.pop() { return l }
        self.locals.push(t);
        self.base + self.locals.len() as u32 - 1
    }
    fn lf(&mut self) -> u32 { self.local(F64) }
    fn li(&mut self) -> u32 { self.local(I32) }
    fn ff(&mut self, l: u32) { self.free_f.push(l) }
    fn fi(&mut self, l: u32) { self.free_i.push(l) }

    // ---- 計算済みの値の再利用 ----

    fn key(&self, e: Eid) -> u32 {
        let k = self.an.canon[e as usize];
        // 添字が文字列 "random" になり得るなら毎回読む
        if k != NOCACHE && self.an.has_random { if let E::ListGet(_, i) = self.ex(e) { if self.ty(i) & STR != 0 { return NOCACHE } } }
        k
    }
    fn find(&self, k: u32, mode: u8) -> Option<u32> { if k == NOCACHE { None } else { self.avail.iter().rev().find(|a| a.key == k && a.mode == mode).map(|a| a.local) } }
    /// スタック上の値を覚えておく。覚えたローカルを返す
    fn keep(&mut self, k: u32, mode: u8) -> Option<u32> {
        if k == NOCACHE || self.nocache > 0 { return None }
        let l = if mode == 1 { self.li() } else { self.lf() };
        self.tee(l);
        // 数値に直した値は、あると分かったうえで検査を省いた式が後で使うので、追い出さない
        if self.avail.len() >= 40 { if let Some(i) = self.avail.iter().position(|a| a.mode != 3) { let a = self.avail.remove(i); self.drop_av(a) } }
        self.avail.push(Av { key: k, mode, local: l });
        Some(l)
    }
    fn drop_av(&mut self, a: Av) {
        // 分岐の中で捨てたローカルは、別の枝でまだ使われるので合流まで再利用しない
        if self.scope > 0 { self.deferred.push((a.local, a.mode == 1)) } else if a.mode == 1 { self.fi(a.local) } else { self.ff(a.local) }
    }
    fn kill(&mut self, mask: u64) {
        if !self.checked.is_empty() { let d = &self.an.deps; self.checked.retain(|c| d[c.1 as usize] & mask == 0) }
        let mut i = 0;
        while i < self.avail.len() {
            if self.an.deps[self.avail[i].key as usize] & mask != 0 { let a = self.avail.remove(i); self.drop_av(a) } else { i += 1 }
        }
    }
    fn enter(&mut self) -> Vec<Av> { self.scope += 1; self.avail.clone() }
    /// 分岐やループの終わり。base のうち今も有効なものだけ残す
    fn rejoin(&mut self, base: &[Av]) {
        let cur = std::mem::take(&mut self.avail);
        for a in cur { if base.contains(&a) { self.avail.push(a) } else { self.drop_av(a) } }
    }
    /// 別の道をもう一度生成する前に、分かれる前の状態へ戻す
    fn again(&mut self, base: &[Av]) {
        let cur = std::mem::replace(&mut self.avail, base.to_vec());
        for a in cur { if !base.contains(&a) { self.drop_av(a) } }
    }
    fn exit(&mut self) {
        self.scope -= 1;
        if self.scope == 0 {
            let mut d = std::mem::take(&mut self.deferred);
            d.sort(); d.dedup();
            for (l, i) in d { if !self.avail.iter().any(|a| a.local == l) { if i { self.fi(l) } else { self.ff(l) } } }
        }
    }
    fn callee_mask(&self, p: u32) -> u64 { self.an.mask[p as usize] }
    fn block_mask(&self, b: Block) -> u64 {
        let mut m = 0;
        for i in b.a..b.a + b.n {
            let s = self.ir.st[i as usize];
            m |= match s {
                S::Set(v, _) | S::ForEach(v, ..) | S::Add(v, _) | S::Del(v, _) | S::Clear(v) | S::Ins(v, ..) | S::Rep(v, ..) => bit(v),
                S::Call(p, _) => self.callee_mask(p),
                S::Rt(..) => ATTR,
                _ => 0,
            };
            for c in stmt_blocks(s) { m |= self.block_mask(c) }
        }
        m
    }
    /// ループ内で変わらない部分式をループの前で計算しておく
    fn hoist(&mut self, b: Block, cond: Option<Eid>, mask: u64) {
        let mut v = Vec::new();
        if let Some(c) = cond { self.hoistable(c, mask, false, &mut v) }
        self.hoist_block(b, mask, true, &mut v);
        let mut seen = Vec::new();
        for (e, num) in v {
            let k = self.key(e);
            if seen.contains(&(k, num)) || seen.len() >= 16 { continue }
            seen.push((k, num));
            if num && self.as_num(e).is_some() { continue }
            self.val(e);
            if num { self.cast(self.ty(e)); self.keep(k, 3); }
            self.op(o::DROP);
        }
    }
    fn hoist_block(&self, b: Block, mask: u64, top: bool, out: &mut Vec<(Eid, bool)>) {
        for i in b.a..b.a + b.n {
            let s = self.ir.st[i as usize];
            stmt_exprs(self.ir, s, &mut |e| self.hoistable(e, mask, false, out));
            let kids = stmt_blocks(s);
            if matches!(s, S::If(..)) { if top { for c in kids { self.hoist_block(c, mask, false, out) } } } else { for c in kids { self.hoist_block(c, mask, top, out) } }
        }
    }
    /// num: 数値として使われるか。数値でないかもしれない値なら、数値に直したものも先に作っておく
    fn hoistable(&self, e: Eid, mask: u64, num: bool, out: &mut Vec<(Eid, bool)>) {
        let k = self.key(e);
        let still = k != NOCACHE && self.an.deps[k as usize] & mask == 0;
        let t = self.ty(e);
        if num && still && t != NUM && t != BOOL && matches!(self.ex(e), E::Var(_) | E::OfVar(_) | E::Param(_)) { out.push((e, true)); return }
        if still && (matches!(self.ex(e), E::ListGet(..)) || (self.is_arith(e) && t & (BOOL | STR) == 0)) {
            if !self.is_arith(e) || self.has_dep(e) { out.push((e, false)) }
            return;
        }
        let num = self.is_arith(e);
        each_child(self.ir, e, &mut |c| self.hoistable(c, mask, num, out));
    }
    fn has_dep(&self, e: Eid) -> bool { let mut r = matches!(self.ex(e), E::Var(_) | E::Param(_) | E::ListGet(..) | E::ListLen(_) | E::Attr(_)); each_child(self.ir, e, &mut |c| r = r || self.has_dep(c)); r }

    /// タグ付き値にならない整数 (NaN は可: 添字では 0 と同じ)
    fn int_leaf(&self, e: Eid) -> bool {
        self.ty(e) & (BOOL | STR) == 0 && !frac(self.ir, self.f, e) && if self.is_arith(e) { !self.risky(e) } else { true }
    }

    fn ty(&self, e: Eid) -> u8 { if let E::Var(v) = self.ex(e) { if self.int_of(v).is_some() { return NUM } } ty(self.ir, self.f, e) }
    fn ex(&self, e: Eid) -> E { self.ir.ex[e as usize] }
    fn is_arith(&self, e: Eid) -> bool {
        match self.ex(e) {
            E::Bin(b, ..) => matches!(b, Bin::Add | Bin::Sub | Bin::Mul | Bin::Div | Bin::Mod),
            E::Un(u, _) => u != Un::Not,
            _ => false,
        }
    }
    /// 数値専用リストの読み出し (範囲外は0にできる)
    fn num_item(&self, e: Eid) -> bool { matches!(self.ex(e), E::ListGet(l, _) if self.ir.vars[l as usize].ty == NUM) }

    /// raw() の結果が「正しい数値でないのに NaN」になり得るか
    fn risky(&self, e: Eid) -> bool {
        match self.ex(e) {
            E::Const(_) => false,
            E::Bin(_, x, y) if self.is_arith(e) => self.ir.nan[e as usize] || self.risky(x) || self.risky(y),
            E::Un(_, x) if self.is_arith(e) => self.ty(e) & NANT != 0 || self.risky(x),
            _ => { let t = self.ty(e); !(t == NUM || t == BOOL || t == STR || self.num_item(e) || !self.ir.has_return && self.as_num(e).is_some()) }
        }
    }
    /// 数値に直したものを既に持っていれば、そのローカル
    fn as_num(&self, e: Eid) -> Option<u32> { if self.is_arith(e) { return None } let k = self.key(e); self.find(k, 2).or_else(|| self.find(k, 3)) }
    /// 演算子のオペランドのどれかが risky か (自分の結果の NaN は正当)
    fn kids_risky(&self, e: Eid) -> bool {
        match self.ex(e) { E::Bin(_, x, y) => self.risky(x) || self.risky(y), E::Un(_, x) => self.risky(x), _ => false }
    }

    /// 変数の番地: スタックに基底を積み、オフセットを返す
    fn addr(&mut self, v: u32) -> u32 {
        let x = &self.ir.vars[v as usize];
        let (t, off) = (x.target, x.off);
        if self.ir.targets[t as usize].cloneable && t == self.ir.funcs[self.f].target {
            self.get_target();
            off
        } else {
            self.ic(0);
            self.env.targets[t as usize] + off
        }
    }
    fn get_target(&mut self) { let l = if self.coro { 1 } else { 0 }; self.get(l) }
    fn prom_of(&self, v: u32) -> Option<usize> { self.prom.iter().position(|p| p.var == v) }
    fn var_get(&mut self, v: u32) {
        if let Some(i) = self.int_of(v) {
            let k = self.an.canon_var(self.ir, v);
            if let Some(l) = self.find(k, 0) { return self.get(l) }
            let l = self.im.vars[i].local;
            self.get(l); self.to_f();
            self.keep(k, 0);
            return;
        }
        if let Some(p) = self.prom_of(v) { let l = self.prom[p].local; return self.get(l) }
        let k = self.an.canon_var(self.ir, v);
        if let Some(l) = self.find(k, 0) { return self.get(l) }
        let o = self.addr(v);
        self.fload(o);
        self.keep(k, 0);
    }
    fn param(&mut self, p: u32) {
        if let Some(i) = self.inl.last() { let l = i.0[p as usize]; return self.get(l) }
        if self.coro { self.get(0); self.fload(16 + 8 * p) } else { self.get(1 + p) }
    }
    fn list_ptr(&mut self, l: u32) {
        if let Some(p) = self.prom_of(l) { let l = self.prom[p].local; return self.get(l) }
        let o = self.addr(l);
        self.iload(o)
    }
    fn list_len(&mut self, l: u32) {
        if let Some(p) = self.prom_of(l) { let l = self.prom[p].len; return self.get(l) }
        let o = self.addr(l);
        self.iload(o + 4)
    }
    fn list_addr(&mut self, l: u32) {
        let o = self.addr(l);
        if self.c[self.c.len() - 2..] == [0x41, 0] { self.c.truncate(self.c.len() - 2); self.ic(o as i32) }
        else { self.ic(o as i32); self.op(o::I_ADD) }
    }
    fn attr(&mut self, a: Attr) {
        let f = self.env.off;
        match a {
            Attr::RawX => self.fload(f.x),
            Attr::RawY => self.fload(f.y),
            Attr::X | Attr::Y => {
                // limitPrecision
                let (l, r) = (self.lf(), self.lf());
                self.fload(if a == Attr::X { f.x } else { f.y });
                self.tee(l);
                self.round();
                self.tee(r);
                self.get(l);
                self.get(l); self.get(r); self.op(o::F_SUB); self.op(o::F_ABS); self.fc(1e-9f64.to_bits()); self.op(o::F_LT);
                self.op(o::SELECT);
                self.ff(l); self.ff(r);
            }
            Attr::Dir => self.fload(f.dir),
            Attr::Size => { self.fload(f.size); self.round() }
            Attr::RawSize => self.fload(f.size),
            Attr::Volume => self.fload(f.volume),
            Attr::Costume => { self.iload(f.costume); self.ic(1); self.op(o::I_ADD); self.op(o::F_FROM_I) }
        }
    }
    /// JS の Math.round
    fn round(&mut self) {
        let (x, r) = (self.lf(), self.lf());
        self.tee(x);
        self.op(o::F_FLOOR);
        self.tee(r);
        self.fc(1f64.to_bits()); self.fc(0);
        self.get(x); self.get(r); self.op(o::F_SUB); self.fc(0.5f64.to_bits()); self.op(o::F_GE);
        self.op(o::SELECT);
        self.op(o::F_ADD);
        // -0 の符号。整数に丸めた値の符号は 0 のときだけ x と異なり得る
        self.tee(r);
        self.get(r); self.get(x); self.op(o::F_COPYSIGN);
        self.get(r); self.fc(0); self.op(o::F_NE);
        self.op(o::SELECT);
        self.ff(x); self.ff(r);
    }
    fn nan0(&mut self) {
        let t = self.lf();
        self.tee(t); self.fc(0); self.get(t); self.get(t); self.op(o::F_EQ); self.op(o::SELECT);
        self.ff(t);
    }
    /// スタック上の値(型 t)を正しい数値へ
    fn cast(&mut self, t: u8) {
        if t == NUM { return }
        if t & (BOOL | STR) == 0 { return self.nan0() }
        if t & NUM == 0 { self.op(o::I64_BITS); return self.call(rid!("tonum")) }
        let l = self.lf();
        self.tee(l); self.get(l); self.op(o::F_EQ);
        self.open(o::IF, F64);
        self.get(l);
        self.op(o::ELSE);
        self.get(l); self.op(o::I64_BITS); self.call(rid!("tonum"));
        self.end();
        self.ff(l);
    }

    fn arith(&mut self, e: Eid) {
        match self.ex(e) {
            E::Bin(b, _, y) => match b {
                Bin::Add => self.op(o::F_ADD), Bin::Sub => self.op(o::F_SUB), Bin::Mul => self.op(o::F_MUL), Bin::Div => self.op(o::F_DIV),
                _ => self.modulo(y),
            },
            E::Un(u, _) => match u {
                Un::Round => self.round(), Un::Abs => self.op(o::F_ABS), Un::Floor => self.op(o::F_FLOOR), Un::Ceil => self.op(o::F_CEIL), Un::Sqrt => self.op(o::F_SQRT),
                Un::Sin => self.call(rid!("sin")), Un::Cos => self.call(rid!("cos")), Un::Tan => self.call(rid!("tan")),
                Un::Asin | Un::Acos | Un::Atan => {
                    self.call(match u { Un::Asin => rid!("asin"), Un::Acos => rid!("acos"), _ => rid!("atan") });
                    self.fc(180f64.to_bits()); self.op(o::F_MUL); self.fc(std::f64::consts::PI.to_bits()); self.op(o::F_DIV);
                }
                Un::Ln => self.call(rid!("log")),
                Un::Log => { self.call(rid!("log")); self.fc(std::f64::consts::LN_10.to_bits()); self.op(o::F_DIV) }
                Un::Exp => self.call(rid!("exp")),
                Un::Pow10 => { let l = self.lf(); self.set(l); self.fc(10f64.to_bits()); self.get(l); self.call(rid!("pow")); self.ff(l) }
                Un::Not => unreachable!(),
            },
            _ => unreachable!(),
        }
    }
    fn modulo(&mut self, y: Eid) {
        let k = if let E::Const(c) = self.ex(y) { to_num(c) } else { 0.0 };
        let (a, b) = (self.lf(), self.lf());
        if k >= 1.0 && k <= 9007199254740992.0 && k.log2().fract() == 0.0 {
            // 2の冪: a - floor(a/k)*k。結果が0なら a*0 で符号を合わせる
            self.op(o::DROP);
            self.tee(a);
            if k == 1.0 { self.get(a); self.op(o::F_FLOOR) } else {
                self.get(a); self.fc((1.0 / k).to_bits()); self.op(o::F_MUL); self.op(o::F_FLOOR); self.fc(k.to_bits()); self.op(o::F_MUL);
            }
            self.op(o::F_SUB); self.tee(b);
            self.get(a); self.fc(0); self.op(o::F_MUL);
            self.get(b); self.fc(0); self.op(o::F_NE); self.op(o::SELECT);
        } else {
            // 除数 y が1以上の整数で |n| < 2^53 なら、trunc(|n|/y)*y も引き算の結果も正確に表せる。
            // 商が丸めで1大きくなった場合だけ y を足して直す
            let (m, r) = (self.lf(), self.lf());
            let lit = k >= 1.0 && k < 9007199254740992.0 && k.fract() == 0.0;
            self.set(b); self.set(a);
            let y = |g: &mut Self| if lit { g.fc(k.to_bits()) } else { g.get(b) };
            self.open(o::BLOCK, F64);
            self.get(a); self.op(o::F_ABS); self.tee(m); self.fc(9007199254740992f64.to_bits()); self.op(o::F_LT);
            if !lit {
                self.get(b); self.fc(1f64.to_bits()); self.op(o::F_GE); self.op(o::I_AND);
                self.get(b); self.op(o::F_FLOOR); self.get(b); self.op(o::F_EQ); self.op(o::I_AND);
                self.get(b); self.fc(9007199254740992f64.to_bits()); self.op(o::F_LT); self.op(o::I_AND);
            }
            self.open(o::IF, VOID);
            self.get(m); self.get(m); y(self); self.op(o::F_DIV); self.op(o::F_FLOOR); y(self); self.op(o::F_MUL); self.op(o::F_SUB); self.tee(r);
            y(self); self.op(o::F_ADD); self.get(r); self.get(r); self.fc(0); self.op(o::F_LT); self.op(o::SELECT);
            self.get(a); self.op(o::F_COPYSIGN); self.tee(r);
            y(self); self.op(o::F_ADD); self.get(r); self.get(r); self.fc(0); self.op(o::F_LT); self.op(o::SELECT);
            self.u(o::BR, 1);
            self.end();
            self.get(a); y(self); self.call(rid!("fmod"));
            self.end();
            self.ff(m); self.ff(r);
        }
        self.ff(a); self.ff(b);
    }

    /// 投機的な数値。途中に変換が必要な値があれば必ず NaN になる
    fn raw(&mut self, e: Eid) {
        if self.int_on() && self.is_arith(e) && self.iv(e).is_some() {
            let k = self.key(e);
            if let Some(l) = self.find(k, 0) { return self.get(l) }
            self.ie(e); self.to_f();
            self.keep(k, 0);
            return;
        }
        if let Some(l) = self.as_num(e) { return self.get(l) }
        if self.is_arith(e) || self.ty(e) & NUM != 0 && self.ty(e) != BOOL {
            let k = self.key(e);
            if self.num_item(e) {} else if let Some(l) = self.find(k, 0) { return self.get(l) }
        }
        match self.ex(e) {
            E::Const(v) => { let n = to_num(v); self.fc(n.to_bits()) }
            E::Bin(_, x, y) if self.is_arith(e) => { self.raw(x); self.raw(y); self.arith(e) }
            E::Un(_, x) if self.is_arith(e) => { self.raw(x); self.arith(e) }
            E::Var(_) | E::OfVar(_) | E::Param(_) | E::Attr(_) | E::OfAttr(..) if self.ty(e) & NUM != 0 => self.val(e),
            _ => {
                let t = self.ty(e);
                if t == BOOL { self.bool(e); self.op(o::F_FROM_U) }
                else if t == STR { self.val(e); self.cast(STR) }
                else if let (E::ListGet(l, i), true) = (self.ex(e), self.num_item(e)) {
                    self.item(l, i, true);
                    let k = self.key(e);
                    if self.keep(k, 2).is_some() { return }
                } else if let E::ListGet(l, i) = self.ex(e) {
                    // 範囲外は 0 として読む。空文字のまま混ぜると、式全体を計算し直すことになる
                    let k = self.key(e);
                    if let Some(l) = self.find(k, 4) { return self.get(l) }
                    self.item(l, i, true);
                    if self.keep(k, 4).is_some() { return }
                } else {
                    self.val(e);
                    let k = self.key(e);
                    if self.find(k, 0).is_some() { return }
                }
                let l = self.lf();
                self.tee(l);
                self.saved.push((e, l));
            }
        }
    }
    /// 正確な数値 (変換あり)。raw の後に使う
    fn exact(&mut self, e: Eid) {
        if self.is_arith(e) {
            let k = self.key(e);
            if let Some(l) = self.find(k, 0) { self.get(l); if self.ty(e) & NANT != 0 { self.nan0() } return }
        }
        match self.ex(e) {
            E::Const(_) => self.raw(e),
            _ if self.is_arith(e) => {
                self.exact_op(e);
                if self.ty(e) & NANT != 0 { self.nan0() }
            }
            _ => {
                let t = self.ty(e);
                if let Some(l) = self.as_num(e) { return self.get(l) }
                if let Some(&(_, l)) = self.saved.iter().rev().find(|s| s.0 == e) {
                    self.get(l);
                    if t == BOOL || t == STR || self.num_item(e) { return }
                } else if t == BOOL { self.bool(e); self.op(o::F_FROM_U); return }
                else if let Some(l) = self.find(self.key(e), 4) { self.get(l) } else { self.val(e) }
                if t != NUM {
                    if t & (BOOL | STR) == 0 { self.nan0() } else { self.op(o::I64_BITS); self.call(rid!("tonum")) }
                }
            }
        }
    }
    /// 演算子の正確な結果 (NaN のまま)
    fn exact_op(&mut self, e: Eid) {
        match self.ex(e) { E::Bin(_, x, y) => { self.exact(x); self.exact(y) } E::Un(_, x) => self.exact(x), _ => {} }
        self.arith(e);
    }
    fn restore(&mut self, n: usize) { while self.saved.len() > n { let l = self.saved.pop().unwrap().1; self.ff(l) } }

    /// 演算式を評価。num なら NaN→0 も行う
    fn root(&mut self, e: Eid, cast: bool) {
        let n = self.saved.len();
        let own = self.ty(e) & NANT != 0;
        let k = self.key(e);
        if let Some(l) = self.find(k, 0) {
            self.get(l);
            if cast && own { self.nan0() }
            return;
        }
        if !self.kids_risky(e) {
            self.raw(e);
            self.keep(k, 0);
            if cast && own { self.nan0() }
        } else {
            let t = self.lf();
            self.open(o::BLOCK, F64);
            self.raw(e);
            self.tee(t); self.get(t); self.get(t); self.op(o::F_EQ); self.hint(true); self.u(o::BR_IF, 0); self.op(o::DROP);
            self.nocache += 1;
            self.exact_op(e);
            if cast && own { self.nan0() }
            self.nocache -= 1;
            self.end();
            self.ff(t);
            if !(cast && own) { self.keep(k, 0); }
        }
        self.restore(n);
    }

    /// 正しい数値 (NaN にならない)
    fn num(&mut self, e: Eid) {
        if self.is_arith(e) { return self.root(e, true) }
        if let Some(l) = self.as_num(e) { return self.get(l) }
        match self.ex(e) {
            E::Const(_) => self.raw(e),
            E::ListGet(l, i) if self.num_item(e) => {
                let k = self.key(e);
                if let Some(l) = self.find(k, 2) { return self.get(l) }
                self.item(l, i, true);
                self.keep(k, 2);
            }
            _ => {
                let t = self.ty(e);
                if t == BOOL { self.bool(e); self.op(o::F_FROM_U) } else { self.val(e); self.cast(t) }
            }
        }
    }
    /// 値 (boxed)
    fn val(&mut self, e: Eid) {
        match self.ex(e) {
            E::Const(v) => self.fc(v),
            E::Var(v) => self.var_get(v),
            E::OfVar(v) if self.int_of(v).is_some() => self.var_get(v),
            E::OfVar(v) => {
                if let Some(p) = self.prom_of(v) { if !self.ir.targets[self.ir.vars[v as usize].target as usize].cloneable { let l = self.prom[p].local; return self.get(l) } }
                self.ic(0);
                let x = &self.ir.vars[v as usize];
                let a = self.env.targets[x.target as usize] + x.off;
                self.fload(a)
            }
            E::Param(p) => self.param(p),
            E::ListGet(l, i) => {
                let k = self.key(e);
                if let Some(l) = self.find(k, 0) { return self.get(l) }
                self.item(l, i, false);
                self.keep(k, 0);
            }
            E::ListLen(l) => { self.list_len(l); self.op(o::F_FROM_U) }
            E::ListFind(l, x) => { self.list_addr(l); self.boxed(x); self.call(rid!("list_find")); self.op(o::F_FROM_I) }
            E::ListText(l) => { self.list_addr(l); self.call(rid!("list_text")); self.op(o::F_BITS) }
            E::Attr(a) => {
                let k = self.key(e);
                if let Some(l) = self.find(k, 0) { return self.get(l) }
                self.get_target(); self.attr(a);
                self.keep(k, 0);
            }
            E::OfAttr(t, a) => { let p = self.env.targets[t as usize]; self.ic(p as i32); self.attr(a) }
            E::Call(p, a) => {
                if self.stirs_f(p) { self.stir_here() }
                self.ic(0); self.fc(EMPTY); let r = self.env.ret; self.fstore(r);
                if !self.ir.funcs[p as usize].yields { self.plain_call(p, a) }
                self.ic(0); self.fload(r);
            }
            E::Rt(r, a) if self.join_of(r, a).is_some() => {
                // 連結してすぐ1文字/長さだけ使うなら、文字列を作らない
                let (p, q) = self.join_of(r, a).unwrap();
                if is!(r, "length") { self.str_len(p); self.str_len(q); self.op(o::F_ADD) }
                else { let i = self.ir.args[a.0 as usize]; self.letter(i, p, Some(q)) }
            }
            E::Rt(r, a) if is!(r, "length") => { let x = self.ir.args[a.0 as usize]; self.str_len(x) }
            E::Rt(r, a) if is!(r, "letter") => { let (i, x) = (self.ir.args[a.0 as usize], self.ir.args[a.0 as usize + 1]); self.letter(i, x, None) }
            E::Rt(r, a) if is!(r, "random") && self.random_kind(a).is_some() => {
                let k = self.random_kind(a).unwrap();
                self.stir_here();
                for i in 0..2 { let e = self.ir.args[(a.0 + i) as usize]; self.num(e) }
                self.call(if k { rid!("random_int") } else { rid!("random_float") });
            }
            E::Rt(r, a) if RT[r as usize].2 != 'b' => {
                if !steady(r) { self.stir_here() }
                self.rt_args(r, a);
                self.call(r as u32);
                match RT[r as usize].2 { 'v' => self.op(o::F_BITS), 'i' => self.op(o::F_FROM_I), _ => {} }
            }
            _ if self.is_arith(e) => self.root(e, false),
            _ => { // 真偽値 → boxed
                self.bool(e);
                self.op(0xAD); // i64.extend_i32_u
                self.op(0x42); sleb(&mut self.c, FALSE as i64);
                self.op(0x84); self.op(o::F_BITS);
            }
        }
    }
    /// スタックに (値が長い文字列か) を積む。t: 値のローカル
    fn is_heap(&mut self, t: u32) {
        self.get(t); self.op(o::I64_BITS); self.op(0x42); sleb(&mut self.c, 48); self.op(0x88); // i64.shr_u
        self.op(0x42); sleb(&mut self.c, T_HEAP as i64); self.op(0x51); // i64.eq
    }
    fn str_ptr(&mut self, t: u32) { self.get(t); self.op(o::I64_BITS); self.op(0xA7) }
    /// 文字数。長い文字列ならヘッダを直接読む
    fn str_len(&mut self, e: Eid) {
        if let E::Const(v) = self.ex(e) { return self.fc((length(v) as f64).to_bits()) }
        if self.ty(e) & STR == 0 { self.boxed(e); return self.call(rid!("length")) }
        let t = self.lf();
        self.val(e); self.set(t);
        self.is_heap(t);
        self.open(o::IF, F64);
        self.str_ptr(t); self.iload(0); self.op(o::F_FROM_U);
        self.op(o::ELSE);
        self.get(t); self.op(o::I64_BITS); self.call(rid!("length"));
        self.end();
        self.ff(t);
    }
    /// x (続きがあれば x と y の連結) の i 文字目。平らな Latin-1 文字列なら直接読む
    fn letter(&mut self, i: Eid, x: Eid, y: Option<Eid>) {
        let slow = if y.is_some() { rid!("letter2") } else { rid!("letter") };
        if self.ty(x) & STR == 0 || matches!(self.ex(x), E::Const(v) if tag(v) != T_HEAP) {
            self.num(i); self.boxed(x);
            if let Some(y) = y { self.boxed(y) }
            self.call(slow);
            return self.op(o::F_BITS);
        }
        let (n, t, u) = (self.lf(), self.lf(), self.lf());
        self.num(i); self.set(n);
        self.val(x); self.set(t);
        let lit = y.and_then(|y| if let E::Const(v) = self.ex(y) { Some(v) } else { None });
        if let (Some(y), None) = (y, lit) { self.val(y); self.set(u) }
        let (p, k) = (self.li(), self.li());
        self.open(o::BLOCK, F64);
        self.open(o::BLOCK, VOID);
        self.is_heap(t); self.op(o::I_EQZ); self.u(o::BR_IF, 0);
        self.str_ptr(t); self.tee(p); self.mem(0x2D, 0, 4); self.u(o::BR_IF, 0); // 種類が LATIN (0) 以外
        self.get(n); self.trunc(); self.ic(-1); self.op(o::I_ADD); self.tee(k);
        self.get(p); self.iload(0); self.op(o::I_GEU); self.u(o::BR_IF, 0);
        self.get(p); self.get(k); self.op(o::I_ADD); self.mem(0x2D, 0, 16); self.tee(k); self.op(o::I_EQZ); self.u(o::BR_IF, 0);
        self.get(k); self.op(0xAD); self.op(0x42); sleb(&mut self.c, EMPTY as i64); self.op(0x84); self.op(o::F_BITS);
        self.u(o::BR, 1);
        self.end();
        self.get(n); self.get(t); self.op(o::I64_BITS);
        if let Some(v) = lit { self.op(0x42); sleb(&mut self.c, v as i64) } else if y.is_some() { self.get(u); self.op(o::I64_BITS) }
        self.call(slow); self.op(o::F_BITS);
        self.end();
        self.fi(p); self.fi(k); self.ff(n); self.ff(t); self.ff(u);
    }
    /// 乱数の種類が静的に決まるなら 整数か否か
    fn random_kind(&self, a: Args) -> Option<bool> {
        let k = |i: u32| {
            let e = self.ir.args[(a.0 + i) as usize];
            if let E::Const(v) = self.ex(e) { return Some(if is_str(v) { !to_string(v).contains('.') } else { frac_of(v) == false }) }
            // ±∞ や NaN は Cast.isInt でも整数扱い
            if self.ty(e) & (STR | BOOL) == 0 && !frac(self.ir, self.f, e) { Some(true) } else { None }
        };
        match (k(0), k(1)) { (Some(true), Some(true)) => Some(true), (Some(false), _) | (_, Some(false)) => Some(false), _ => None }
    }
    fn join_of(&self, r: u16, a: Args) -> Option<(Eid, Eid)> {
        let i = if is!(r, "length") { a.0 } else if is!(r, "letter") { a.0 + 1 } else { return None };
        match self.ex(self.ir.args[i as usize]) { E::Rt(j, b) if is!(j, "join") => Some((self.ir.args[b.0 as usize], self.ir.args[b.0 as usize + 1])), _ => None }
    }
    fn boxed(&mut self, e: Eid) {
        if let E::Const(v) = self.ex(e) { self.op(0x42); return sleb(&mut self.c, v as i64) }
        self.val(e);
        self.op(o::I64_BITS)
    }
    fn rt_args(&mut self, r: u16, a: Args) {
        let mut i = a.0;
        for k in RT[r as usize].1.bytes() {
            if k == b't' { self.get_target(); continue }
            let e = self.ir.args[i as usize];
            i += 1;
            match k { b'n' => self.num(e), b'm' => if self.is_arith(e) { self.root(e, false) } else { self.num(e) }, b'b' => self.bool(e), _ => self.boxed(e) }
        }
    }

    /// 整数の葉 ± 定数 なら (葉, 定数)
    fn split_index(&self, i: Eid) -> Option<(Eid, i32)> {
        let c = |e: Eid| if let E::Const(v) = self.ex(e) { let n = to_num(v); if n.fract() == 0.0 && n.abs() < 1e9 { Some(n as i32) } else { None } } else { None };
        match self.ex(i) {
            E::Bin(Bin::Add, x, y) => { if let Some(k) = c(y) { if self.int_leaf(x) { return Some((x, k)) } } if let Some(k) = c(x) { if self.int_leaf(y) { return Some((y, k)) } } None }
            E::Bin(Bin::Sub, x, y) => c(y).filter(|_| self.int_leaf(x)).map(|k| (x, -k)),
            _ => None,
        }
    }
    /// 添字 (i32) + k を評価。0 は「範囲外または要変換」
    fn index_off(&mut self, i: Eid, k: i32) {
        if let E::Const(v) = self.ex(i) { if is_num(v) { return self.ic((f(v) as i32).wrapping_add(k)) } }
        if self.int_on() && self.index_int(i) {
            self.ie(i); self.op(0xA7);
            if k != 0 { self.ic(k); self.op(o::I_ADD) }
            return;
        }
        if let Some((x, c)) = self.split_index(i) { return self.index_off(x, k.wrapping_add(c)) }
        let key = self.key(i);
        if let Some(l) = self.find(key, 1) { self.get(l) } else { self.raw(i); self.trunc(); self.keep(key, 1); }
        if k != 0 { self.ic(k); self.op(o::I_ADD) }
    }
    fn index_slow(&mut self, i: Eid) {
        // 添字の正確な値 (boxed)
        if self.is_arith(i) { self.exact_op(i) }
        else if let Some(&(_, l)) = self.saved.iter().rev().find(|s| s.0 == i) {
            self.get(l);
        } else { self.val(i) }
        self.op(o::I64_BITS);
    }
    fn idx_risky(&self, i: Eid) -> bool {
        // 文字列定数 "last" なども遅い経路へ
        if self.int_on() && self.index_int(i) { return false }
        match self.ex(i) {
            E::Const(v) => !is_num(v),
            // NaN は 0 と同じく範囲外なので、タグ付きの値になり得なければ遅い経路は要らない
            _ if !self.is_arith(i) => self.ty(i) & (BOOL | STR) != 0,
            _ => self.split_index(i).is_none() && self.kids_risky(i),
        }
    }
    /// 添字を (変数の番号, 足す数) に分ける
    fn index_key(&self, i: Eid) -> Option<(u32, Eid, i32)> {
        let (x, k) = self.split_index(i).unwrap_or((i, 0));
        if !matches!(self.ex(x), E::Var(_)) || !self.int_leaf(x) || k.abs() >= 1 << 20 { return None }
        let key = self.key(x);
        if key == NOCACHE { None } else { Some((key, x, k)) }
    }
    /// 範囲内と分かっている要素の番地を積み、オフセットを返す
    fn checked_addr(&mut self, l: u32, i: Eid) -> Option<u32> {
        if self.checked.is_empty() && self.sure.is_empty() { return None }
        let (key, x, k) = self.index_key(i)?;
        if let Some(&(_, _, at)) = self.sure.iter().find(|s| s.0 == l && s.1 == key) {
            self.get(at); self.index_off(x, if k < 0 { k } else { 0 }); self.ic(3); self.op(o::I_SHL); self.op(o::I_ADD);
            return Some(k.max(0) as u32 * 8);
        }
        if !self.checked.iter().any(|c| c.0 == l && c.1 == key && c.2 <= k && k <= c.3) { return None }
        self.list_ptr(l); self.index_off(x, 0); self.ic(3); self.op(o::I_SHL); self.op(o::I_ADD);
        if k >= 1 { return Some((k as u32 - 1) * 8) }
        self.ic((k - 1) * 8); self.op(o::I_ADD);
        Some(0)
    }
    /// 最内ループの本体で読み書きする添字を集める。範囲検査をまとめる価値があれば (リスト, 番号, 変数, 最小, 最大) の列
    fn ranges(&self, b: Block) -> Vec<(u32, u32, Eid, i32, i32)> {
        let mut hits: Vec<(u32, u32, Eid, i32, bool)> = Vec::new();
        let mut size = 0;
        if self.nocache > 0 || !self.checked.is_empty() || !self.scan_ranges(b, &mut hits, &mut Vec::new(), &mut size) || size > 160 || size > self.dup { return Vec::new() }
        let mut out: Vec<(u32, u32, Eid, i32, i32)> = Vec::new();
        for &(l, key, x, k, _) in &hits {
            match out.iter_mut().find(|r| r.0 == l && r.1 == key) { Some(r) => { r.3 = r.3.min(k); r.4 = r.4.max(k) } None => out.push((l, key, x, k, k)) }
        }
        // 検査が減らないものは外す
        out.retain(|r| hits.iter().filter(|h| h.0 == r.0 && h.1 == r.1).count() > 1 + (r.3 != r.4) as usize);
        let checks: usize = out.iter().map(|r| 1 + (r.3 != r.4) as usize).sum();
        let total = hits.iter().filter(|h| out.iter().any(|r| r.0 == h.0 && r.1 == h.1)).count();
        if total < checks + 2 { out.clear() }
        out
    }
    /// 偽: ループや呼び出しなど、まとめられない文がある
    fn scan_ranges(&self, b: Block, hits: &mut Vec<(u32, u32, Eid, i32, bool)>, gone: &mut Vec<u32>, size: &mut u32) -> bool {
        for i in b.a..b.a + b.n {
            let s = self.ir.st[i as usize];
            *size += 1;
            let mut stack = Vec::new();
            stmt_exprs(self.ir, s, &mut |e| stack.push(e));
            let hit = |l: u32, i: Eid, w: bool, hits: &mut Vec<(u32, u32, Eid, i32, bool)>| {
                let Some((key, x, k)) = self.index_key(i) else { return };
                let E::Var(v) = self.ex(x) else { return };
                if self.prom_of(l).is_some() && !self.sure.iter().any(|s| s.0 == l && s.1 == key) && !gone.contains(&v) && !hits.iter().any(|h| (h.0, h.1, h.3, h.4) == (l, key, k, w)) { hits.push((l, key, x, k, w)) }
            };
            while let Some(e) = stack.pop() {
                *size += 1;
                if let E::ListGet(l, i) = self.ex(e) { hit(l, i, false, hits) }
                if let E::Call(..) = self.ex(e) { return false }
                each_child(self.ir, e, &mut |c| stack.push(c));
            }
            match s {
                S::Set(v, _) => gone.push(v),
                S::Rep(l, i, _) => hit(l, i, true, hits),
                S::If(_, x, y) => if !self.scan_ranges(x, hits, gone, size) || !self.scan_ranges(y, hits, gone, size) { return false },
                S::Rt(..) => {}
                _ => return false,
            }
        }
        true
    }
    /// ループの本体。添字の範囲を先にまとめて調べ、全て範囲内なら検査のない版を使う
    fn body(&mut self, b: Block) {
        let rs = self.ranges(b);
        if rs.is_empty() { return self.block(b, false) }
        self.dup -= self.block_size(b);
        let mut first = true;
        for &(l, _, x, lo, hi) in &rs {
            for k in [lo, hi] {
                self.index_off(x, k - 1); self.list_len(l); self.op(o::I_LTU);
                if !first { self.op(o::I_AND) }
                first = false;
                if lo == hi { break }
            }
        }
        let c: Vec<_> = rs.iter().map(|r| (r.0, r.1, r.3, r.4)).collect();
        self.branch(|g| { g.checked = c; g.block(b, false); g.checked.clear() }, Some(|g: &mut Self| g.block(b, false)));
    }
    fn block_size(&self, b: Block) -> u32 { let mut n = 0; self.scan_ranges(b, &mut Vec::new(), &mut Vec::new(), &mut n); n }
    /// スタックの真偽で分岐する
    fn branch(&mut self, a: impl FnOnce(&mut Self), b: Option<impl FnOnce(&mut Self)>) {
        let base = self.enter();
        self.open(o::IF, VOID);
        a(self);
        if let Some(b) = b {
            self.op(o::ELSE);
            // else 側は分岐前の状態から始める
            let mid = std::mem::replace(&mut self.avail, base.clone());
            for &x in &mid { if !base.contains(&x) { self.drop_av(x) } }
            b(self);
            self.end();
            self.rejoin(&base);
            let cur = std::mem::take(&mut self.avail);
            for x in cur { if mid.contains(&x) { self.avail.push(x) } else { self.drop_av(x) } }
        } else {
            self.end();
            self.rejoin(&base);
        }
        self.exit();
    }
    fn item(&mut self, l: u32, i: Eid, as_num: bool) {
        if let Some(a) = self.checked_addr(l, i) { return self.fload(a) }
        let n = self.saved.len();
        let string_idx = matches!(self.ex(i), E::Const(v) if !is_num(v)) || (self.ty(i) == STR);
        if string_idx {
            self.list_addr(l); self.boxed(i);
            if as_num { self.call(rid!("list_get_num")) } else { self.call(rid!("list_get")); self.op(o::F_BITS) }
            return;
        }
        let x = self.li();
        self.open(o::BLOCK, F64);
        self.open(o::BLOCK, VOID);
        self.index_off(i, -1);
        self.tee(x);
        self.list_len(l);
        self.op(o::I_GEU); self.hint(false); self.u(o::BR_IF, 0);
        self.list_ptr(l); self.get(x); self.ic(3); self.op(o::I_SHL); self.op(o::I_ADD); self.fload(0);
        self.u(o::BR, 1);
        self.end();
        if self.idx_risky(i) {
            self.nocache += 1;
            self.list_addr(l); self.index_slow(i);
            self.nocache -= 1;
            if as_num { self.call(rid!("list_get_num")) } else { self.call(rid!("list_get")); self.op(o::F_BITS) }
        } else { self.fc(if as_num { 0 } else { EMPTY }) }
        self.end();
        self.fi(x);
        self.restore(n);
    }

    fn bool(&mut self, e: Eid) {
        match self.ex(e) {
            E::Const(v) => self.ic(to_bool(v) as i32),
            E::Un(Un::Not, x) => { self.bool(x); self.op(o::I_EQZ) }
            E::Bin(b @ (Bin::And | Bin::Or), x, y) => {
                self.bool(x);
                if self.cheap(y) { self.bool(y); self.op(if b == Bin::And { o::I_AND } else { o::I_OR }); return }
                let base = self.enter();
                self.open(o::IF, I32);
                if b == Bin::And { self.bool(y) } else { self.ic(1) }
                self.op(o::ELSE);
                if b == Bin::And { self.ic(0) } else { self.bool(y) }
                self.end();
                self.rejoin(&base);
                self.exit();
            }
            E::Bin(b @ (Bin::Eq | Bin::Lt), x, y) => self.cmp(b, x, y),
            E::ListHas(l, x) => { self.list_addr(l); self.boxed(x); self.call(rid!("list_has")) }
            E::Rt(r, a) if RT[r as usize].2 == 'b' => { self.rt_args(r, a); self.call(r as u32) }
            _ => {
                let t = self.ty(e);
                self.val(e);
                if t == BOOL { self.op(o::I64_BITS); self.op(0xA7); self.ic(1); self.op(o::I_AND) }
                else if t & (BOOL | STR) == 0 {
                    // 0 と NaN は偽
                    self.op(o::F_ABS); self.fc(0); self.op(o::F_GT);
                } else { self.op(o::I64_BITS); self.call(rid!("tobool")) }
            }
        }
    }
    fn cheap(&self, e: Eid) -> bool {
        match self.ex(e) {
            E::Un(Un::Not, x) => self.cheap(x),
            E::Bin(Bin::Eq | Bin::Lt, x, y) => {
                let ok = |e| matches!(self.ex(e), E::Const(_) | E::Param(_) | E::Var(_) | E::Attr(Attr::Dir | Attr::Costume | Attr::RawX)) && self.ty(e) == NUM;
                ok(x) && ok(y)
            }
            _ => false,
        }
    }
    fn cmp(&mut self, b: Bin, x: Eid, y: Eid) {
        if self.cmp_int(b, x, y) { return }
        let r = if b == Bin::Eq { rid!("eq") } else { rid!("lt") };
        let (tx, ty) = (self.ty(x), self.ty(y));
        if b == Bin::Eq {
            for (c, z, tz) in [(x, y, ty), (y, x, tx)] {
                if let E::Const(v) = self.ex(c) {
                    let s = cmp_num(v);
                    let one = matches!(self.ex(z), E::Rt(r, _) if is!(r, "letter"));
                    if one && s >= 0.0 {
                        // 1文字以下の文字列と数の比較。数字と等しくなるのはその数字だけ (0 はタブとも等しい)
                        if s > 9.0 || s.fract() != 0.0 { self.val(z); self.op(o::DROP); return self.ic(0) }
                        if s > 0.0 { self.boxed(z); self.op(0x42); sleb(&mut self.c, (EMPTY | (48 + s as u64)) as i64); return self.op(0x51) }
                    }
                    if s == s && s.is_finite() && tz & NUM == 0 { self.boxed(z); self.fc(s.to_bits()); return self.call(rid!("eq_n")) }
                    if s != s && is_str(v) {
                        let l = to_string(v).to_lowercase();
                        if l == "infinity" || l == "-infinity" || l == "nan" { break }
                        if tz & (BOOL | STR) == 0 { self.val(z); self.op(o::DROP); return self.ic(0) }
                        // 短いASCII文字列: 英字の大小のビットを揃えてビット列を比べるだけでよい。
                        // 小文字にすると k になる非Latin-1の文字があるので k は除く
                        if tag(v) == T_INL && l.is_ascii() && !l.contains('k') && !(tz & BOOL != 0 && (l == "true" || l == "false")) {
                            let mask = l.bytes().enumerate().fold(0u64, |m, (i, c)| if c.is_ascii_alphabetic() { m | 0x20 << (i * 8) } else { m });
                            self.boxed(z);
                            if mask != 0 { self.op(0x42); sleb(&mut self.c, mask as i64); self.op(0x84) }
                            self.op(0x42); sleb(&mut self.c, (v | mask) as i64); return self.op(0x51);
                        }
                        if tag(v) == T_HEAP && l.is_ascii() && length(v) > 6 { return self.eq_long(z, v, l.len()) }
                        if tz & NUM == 0 { self.boxed(z); self.boxed(c); return self.call(rid!("eq_s")) }
                        // 数値なら必ず偽
                        let t = self.lf();
                        self.val(z); self.tee(t); self.get(t); self.op(o::F_EQ);
                        self.open(o::IF, I32); self.ic(0); self.op(o::ELSE);
                        self.get(t); self.op(o::I64_BITS); self.op(0x42); sleb(&mut self.c, v as i64); self.call(rid!("eq_s"));
                        self.end();
                        self.ff(t);
                        return;
                    }
                }
            }
        }
        let nonnum = |g: &Self, e: Eid, t: u8| t & NUM == 0 && !matches!(g.ex(e), E::Const(v) if cmp_num(v) == cmp_num(v));
        if nonnum(self, x, tx) || nonnum(self, y, ty) { self.boxed(x); self.boxed(y); return self.call(r) }
        let n = self.saved.len();
        let safe = |g: &Self, e: Eid| match g.ex(e) { E::Const(_) => true, _ => (if g.is_arith(e) { !g.kids_risky(e) } else { true }) && g.ty(e) == NUM };
        let (sx, sy) = (safe(self, x), safe(self, y));
        let (a, c) = (self.lf(), self.lf());
        if !(sx && sy) { self.open(o::BLOCK, I32) }
        for (e, l, s) in [(x, a, sx), (y, c, sy)] {
            if self.is_arith(e) || matches!(self.ex(e), E::Const(_)) { self.raw(e) } else { self.val(e) }
            if !s || !(sx && sy) && b == Bin::Lt { self.tee(l) }
        }
        self.op(if b == Bin::Eq { o::F_EQ } else { o::F_LT });
        if !(sx && sy) {
            let q = self.li();
            self.tee(q);
            self.get(q);
            if b == Bin::Lt { self.get(a); self.get(c); self.op(o::F_GE) } else {
                if !sx { self.get(a); self.get(a); self.op(o::F_EQ) }
                if !sy { self.get(c); self.get(c); self.op(o::F_EQ) }
                if !sx && !sy { self.op(o::I_AND) }
            }
            self.op(o::I_OR);
            self.hint(true);
            self.u(o::BR_IF, 0);
            self.op(o::DROP);
            self.nocache += 1;
            let k = |g: &Self, e: Eid| if let E::Const(v) = g.ex(e) { Some(cmp_num(v)).filter(|n| n.is_finite()) } else { None };
            // 定数の数との比較は専用の関数へ
            let special = if b != Bin::Eq { None } else if let Some(n) = k(self, y) { Some((x, a, n)) } else { k(self, x).map(|n| (y, c, n)) };
            if let Some((e, l, n)) = special {
                if self.is_arith(e) { self.exact_op(e) } else { self.get(l) }
                self.op(o::I64_BITS);
                self.fc(n.to_bits());
            } else { for (e, l) in [(x, a), (y, c)] {
                if let E::Const(v) = self.ex(e) { self.op(0x42); sleb(&mut self.c, v as i64); continue }
                if self.is_arith(e) { self.exact_op(e) } else if safe(self, e) && b == Bin::Eq { self.val_again(e) } else { self.get(l) }
                self.op(o::I64_BITS);
            } }
            self.nocache -= 1;
            self.call(if special.is_some() { rid!("eq_n") } else { r });
            self.end();
            self.fi(q);
        }
        self.ff(a); self.ff(c);
        self.restore(n);
    }
    /// 数でも真偽値でもない7文字以上の ASCII 文字列 v (n 文字) と等しいか。ほとんどは、長い文字列でないか長さが違うことで決まる
    fn eq_long(&mut self, z: Eid, v: V, n: usize) {
        let t = self.lf();
        self.val(z); self.set(t);
        self.open(o::BLOCK, I32);
        self.ic(0);
        self.is_heap(t); self.op(o::I_EQZ); self.u(o::BR_IF, 0); self.op(o::DROP);
        self.ic(1);
        self.get(t); self.op(o::I64_BITS); self.op(0x42); sleb(&mut self.c, v as i64); self.op(0x51); self.u(o::BR_IF, 0); self.op(o::DROP);
        // 種類 (LATIN = 0) と長さ
        self.ic(0);
        self.str_ptr(t); self.mem(0x2D, 0, 4); self.op(o::I_EQZ);
        self.str_ptr(t); self.iload(0); self.ic(n as i32); self.op(o::I_NE); self.op(o::I_AND); self.u(o::BR_IF, 0); self.op(o::DROP);
        self.get(t); self.op(o::I64_BITS); self.op(0x42); sleb(&mut self.c, v as i64); self.call(rid!("eq_s"));
        self.end();
        self.ff(t);
    }
    /// 副作用のない葉をもう一度読む
    fn val_again(&mut self, e: Eid) { self.val(e) }

    // ---- 文 ----

    fn stmt_y(&self, i: u32) -> bool { self.coro && self.an.sy[i as usize] }

    fn var_set(&mut self, v: u32, e: Eid) {
        if self.int_set(v, e) { return }
        if let Some(p) = self.prom_of(v) {
            self.val(e);
            let l = self.prom[p].local;
            self.set(l);
            self.kill(bit(v));
            if self.prom[p].through { let a = self.addr(v); self.get(l); self.fstore(a) }
        } else {
            let a = self.addr(v);
            self.val(e);
            self.kill(bit(v));
            let k = self.an.canon_var(self.ir, v);
            self.keep(k, 0);
            self.fstore(a);
        }
        if self.ir.vars[v as usize].cloud { self.ic(v as i32); self.call(rid!("cloud")) }
    }
    fn flush(&mut self, only: Option<u32>) { self.flush_from(0, only) }
    fn flush_from(&mut self, from: usize, only: Option<u32>) {
        for i in from..self.prom.len() {
            let p = &self.prom[i];
            if !p.dirty || p.through { continue }
            if let Some(f) = only { if !has(&self.an.reads[f as usize], p.var) && !has(&self.an.writes[f as usize], p.var) { continue } }
            let (v, l) = (p.var, p.local);
            let a = self.addr(v); self.get(l); self.fstore(a);
        }
    }
    fn reload(&mut self, f: u32) {
        for i in 0..self.prom.len() {
            let p = &self.prom[i];
            let (v, l) = (p.var, p.local);
            if self.ir.vars[v as usize].list || !has(&self.an.writes[f as usize], v) { continue }
            let a = self.addr(v); self.fload(a); self.set(l);
        }
    }
    /// 関数を抜ける。code: 状態機械の戻り値 (native では retires のとき 0/1)
    fn leave(&mut self, code: i32) {
        self.flush(None);
        if self.ss != u32::MAX { let (s, l) = (self.env.shadow, self.ss); self.ic(0); self.get(l); self.istore(s) }
        if self.coro { self.ic(code) } else if self.ir.funcs[self.f].retires { self.ic((code == 3) as i32) }
        self.op(o::RETURN);
    }
    /// この場所での呼び出しを再利用の対象にするなら、その番号
    fn memo_at(&self, p: u32) -> Option<u32> { if self.loops == 0 && self.memo.outer[self.f] { self.memo.calls[p as usize] } else { None } }
    fn can_inline(&self, p: u32) -> bool {
        self.memo_at(p).is_none() && self.an.inline[p as usize] && self.f != p as usize && !self.inl_f.contains(&(p as usize)) && self.inl.len() < 6 && self.budget >= self.an.size[p as usize]
    }
    fn inline_call(&mut self, p: u32, a: Args) {
        self.budget -= self.an.size[p as usize];
        let mut ls = Vec::new();
        for i in 0..a.1 { self.arg(p, a, i); let l = self.lf(); self.set(l); ls.push(l) }
        self.kill_params();
        let body = self.ir.funcs[p as usize].body;
        let early = self.has_return(body);
        let base = if early { self.enter() } else { Vec::new() };
        if early { self.open(o::BLOCK, VOID) }
        self.inl.push((ls, self.depth, self.prom.len()));
        self.inl_f.push(self.f);
        let f = std::mem::replace(&mut self.f, p as usize);
        self.block(body, false);
        self.f = f;
        self.inl_f.pop();
        let ls = self.inl.pop().unwrap().0;
        if early {
            self.end();
            self.rejoin(&base);
            self.exit();
            // 途中で抜けた場合に古くなり得るものを捨てる
            let m = self.callee_mask(p);
            self.kill(m);
        }
        self.kill_params();
        for l in ls { self.ff(l) }
    }
    fn kill_params(&mut self) {
        let mut i = 0;
        while i < self.avail.len() { if self.an.has_param[self.avail[i].key as usize] { let a = self.avail.remove(i); self.drop_av(a) } else { i += 1 } }
    }
    fn has_return(&self, b: Block) -> bool {
        (b.a..b.a + b.n).any(|i| { let s = self.ir.st[i as usize]; matches!(s, S::Return(_)) || stmt_blocks(s).iter().any(|&c| self.has_return(c)) })
    }
    fn plain_call(&mut self, p: u32, a: Args) {
        if self.can_inline(p) { return self.inline_call(p, a) }
        self.need(p);
        if let Some(id) = self.memo_at(p) {
            let ls: Vec<u32> = (0..a.1).map(|i| { self.arg(p, a, i); let l = self.lf(); self.set(l); l }).collect();
            self.flush(Some(p));
            for (i, &l) in ls.iter().enumerate() { self.ic(0); self.get(l); let at = self.env.args + 8 * i as u32; self.fstore(at) }
            let r = self.li();
            self.memo_begin(id); self.tee(r);
            self.ic(1); self.op(o::I_NE);
            self.open(o::IF, VOID);
            self.get_target();
            for &l in &ls { self.get(l) }
            self.c.push(0x10);
            self.c.extend_from_slice(&func_index(p));
            self.get(r);
            self.open(o::IF, VOID); self.ic(id as i32); self.call(rid!("memo_end")); self.end();
            self.end();
            self.fi(r);
            for l in ls { self.ff(l) }
            self.reload(p);
            let m = self.callee_mask(p) | ATTR;
            return self.kill(m);
        }
        self.get_target();
        for i in 0..a.1 { self.arg(p, a, i) }
        // 引数の評価後に書き戻す
        self.flush(Some(p));
        self.c.push(0x10);
        self.c.extend_from_slice(&func_index(p));
        if self.ir.funcs[p as usize].retires {
            self.open(o::IF, VOID);
            // 呼び出し先が変えた変数は既にメモリにあるので、書き戻しで壊さないよう読み直す
            self.reload(p);
            self.leave(3);
            self.end();
        }
        self.reload(p);
        let m = self.callee_mask(p);
        self.kill(m);
    }
    fn arg(&mut self, p: u32, a: Args, i: u32) {
        let e = self.ir.args[(a.0 + i) as usize];
        if self.ir.funcs[p as usize].pnum[i as usize] { self.num(e) } else { self.val(e) }
    }
    /// p への呼び出しを生成した
    fn need(&mut self, p: u32) { if !self.called[p as usize] { self.called[p as usize] = true; self.todo.push(p) } }
    fn gc_check(&mut self) {
        if self.ir.has_return { return }
        let a = self.env.gc_flag;
        self.ic(0); self.iload(a);
        self.open(o::IF, VOID); self.call(rid!("gc")); self.end();
    }

    fn block(&mut self, b: Block, last: bool) {
        let was = self.stirred;
        let sets = (b.a..b.a + b.n).filter(|&i| matches!(self.ir.st[i as usize], S::Set(..))).count();
        for i in b.a..b.a + b.n {
            let s = self.ir.st[i as usize];
            let l = last && i + 1 == b.a + b.n;
            let old = self.stir(i, s, sets);
            if self.loops == 0 && self.memo.loops.contains_key(&i) && !self.stmt_y(i) { self.memo_loop(i, s); continue }
            if self.loops == 0 && !self.memo.ids.is_empty() && self.memo.outer[self.f] { self.touch_lists(i, s) }
            if self.stmt_y(i) { self.ystmt(s, l) } else { self.stmt(s) }
            if let Some(o) = old { self.stir_set(s, o) }
        }
        self.stirred &= was;
    }
    /// 状態機械の中で、文 i が何かを変え得るなら BUSY を立てる。どの周でも BUSY が立たなければ、残りの周は省ける (rt::step_threads)。
    /// 変数への代入は前と同じ値かを後で比べるので、前の値を持つローカルを返す
    fn stir(&mut self, i: u32, s: S, sets: usize) -> Option<u32> {
        if !self.coro || self.loops > 0 || self.stirred { return None }
        match s {
            // 中の文が自分で立てる
            S::If(..) | S::WaitUntil(_) => return None,
            S::Repeat(..) | S::While(..) | S::ForEach(..) | S::Call(..) if self.stmt_y(i) => return None,
            S::Wait(_) => { self.stir_slot(); return None }
            S::Call(p, _) if self.can_inline(p) => return None,
            // 同じ瞬間に同じ音を鳴らし直しても、聞こえるものは変わらない。引数の中の乱数などは、式の側で立てる
            S::Rt(r, _) if is!(r, "play") => return None,
            // 音量などは、変わったときに命令の側で立てる。待つことになれば、スレッドの状態が変わる
            S::Promise(r, _) if is!(r, "set_volume" | "change_volume" | "sound_effect" | "play_wait") => return None,
            // 動いたらスレッドが終わる
            S::DeleteClone | S::StopAll => return None,
            S::Set(v, e) if sets <= 6 && !self.ir.vars[v as usize].cloud && self.prom_of(v).is_none() && !self.int_on() && !self.stirs_e(e) => {
                let old = self.local(I64);
                let a = self.addr(v); self.mem(0x29, 3, a); self.set(old);
                return Some(old);
            }
            _ => {}
        }
        if self.stirs_s(s) { self.stir_here(); self.stirred = true }
        None
    }
    fn stir_set(&mut self, s: S, old: u32) {
        let S::Set(v, _) = s else { return };
        let busy = &raw const crate::rt::BUSY as u32;
        self.ic(0);
        self.ic(0); self.iload(busy);
        let a = self.addr(v); self.mem(0x29, 3, a); self.get(old); self.op(0x52); self.op(o::I_OR); // i64.ne
        self.istore(busy);
        self.free_l.push(old);
    }
    /// スレッドのスタックだけを変える。1周の間に元に戻ることがあるので、BUSY とは分けて印を付ける
    fn stir_slot(&mut self) { let slot = &raw const crate::rt::SLOT as u32; self.ic(0); self.ic(1); self.istore(slot) }
    fn stir_here(&mut self) {
        if self.coro && !self.stirred { let busy = &raw const crate::rt::BUSY as u32; self.ic(0); self.ic(1); self.istore(busy) }
    }
    /// 実行すると何かが変わり得る文か。中の文も調べる
    fn stirs_s(&mut self, s: S) -> bool {
        match s {
            S::If(e, a, b) => self.stirs_e(e) || self.stirs_b(a) || self.stirs_b(b),
            S::Repeat(e, b) => self.stirs_e(e) || self.stirs_b(b),
            S::While(e, b, stuck) => stuck || self.stirs_e(e) || self.stirs_b(b),
            S::Call(p, (a, n)) => (a..a + n).any(|i| self.stirs_e(self.ir.args[i as usize])) || self.stirs_f(p),
            S::Return(e) => e.map_or(false, |e| self.stirs_e(e)),
            S::WaitUntil(e) => self.stirs_e(e),
            _ => true,
        }
    }
    fn stirs_b(&mut self, b: Block) -> bool { (b.a..b.a + b.n).any(|i| self.stirs_s(self.ir.st[i as usize])) }
    fn stirs_f(&mut self, p: u32) -> bool {
        if self.stirs[p as usize] == 0 {
            // 再帰は、変わり得るものとして扱う
            self.stirs[p as usize] = 1;
            let f = &self.ir.funcs[p as usize];
            if !f.yields && !self.stirs_b(f.body) { self.stirs[p as usize] = 2 }
        }
        self.stirs[p as usize] == 1
    }
    fn stirs_e(&mut self, e: Eid) -> bool {
        let own = match self.ir.ex[e as usize] { E::Rt(r, _) => !steady(r), E::Call(p, _) => self.stirs_f(p), _ => false };
        if own { return true }
        let mut l = Vec::new();
        each_child(self.ir, e, &mut |x| l.push(x));
        l.into_iter().any(|x| self.stirs_e(x))
    }
    /// 文 i が書き得るリストに新しい内容番号を振る。呼び出し先や分岐の中では、そこで振る
    fn touch_lists(&mut self, i: u32, s: S) {
        let mut w = Vec::new();
        match s {
            S::Add(l, _) | S::Del(l, _) | S::Clear(l) | S::Ins(l, ..) | S::Rep(l, ..) => w.push(l),
            S::Repeat(_, b) | S::While(_, b, _) | S::ForEach(_, _, b) if !self.stmt_y(i) => self.lists_in(b, &mut w),
            S::Call(p, _) if !self.memo.outer[p as usize] => self.lists_in(Block { a: i, n: 1 }, &mut w),
            _ => return,
        }
        w.sort_unstable(); w.dedup();
        w.retain(|l| self.memo.ids.contains_key(l));
        if w.is_empty() { return }
        let next = &raw const crate::memo::NEXT as u32;
        for l in w { let at = self.memo.ids[&l]; self.ic(0); self.ic(0); self.mem(0x29, 3, next); self.mem(0x37, 3, at) }
        self.ic(0); self.ic(0); self.mem(0x29, 3, next); self.op(0x42); self.op(1); self.op(0x7C); self.mem(0x37, 3, next);
    }
    fn lists_in(&self, b: Block, w: &mut Vec<u32>) {
        for i in b.a..b.a + b.n {
            let s = self.ir.st[i as usize];
            match s {
                S::Add(l, _) | S::Del(l, _) | S::Clear(l) | S::Ins(l, ..) | S::Rep(l, ..) => w.push(l),
                S::Call(p, _) => w.extend(self.memo.ids.keys().filter(|&&l| has(&self.an.writes[p as usize], l) || has(&self.an.items[p as usize], l))),
                _ => {}
            }
            for c in stmt_blocks(s) { self.lists_in(c, w) }
        }
    }
    /// クローンが動かしているときは再利用しない
    fn memo_begin(&mut self, id: u32) {
        let t = self.ir.funcs[self.f].target as usize;
        let own = self.ir.targets[t].cloneable;
        if own { self.get_target(); let at = self.env.targets[t]; self.ic(at as i32); self.op(0x46); self.open(o::IF, I32) }
        // 当分控えないと決まっている間は、残りの回数を減らすだけで済ませる
        let skip = crate::memo::skip_at(id);
        let k = self.li();
        self.ic(0); self.iload(skip); self.tee(k);
        self.open(o::IF, I32);
        self.ic(0); self.get(k); self.ic(1); self.op(0x6B); self.istore(skip); self.ic(0);
        self.op(o::ELSE);
        self.ic(id as i32); self.call(rid!("memo_begin"));
        self.end();
        self.fi(k);
        if own { self.op(o::ELSE); self.ic(0); self.end() }
    }
    /// ループを1つ、前回と同じ入力なら結果を書き戻して済ませる
    fn memo_loop(&mut self, i: u32, s: S) {
        let (id, params) = self.memo.loops[&i].clone();
        for (k, &p) in params.iter().enumerate() { self.ic(0); self.param(p); let at = self.env.args + 8 * k as u32; self.fstore(at) }
        let r = self.li();
        self.memo_begin(id); self.tee(r);
        self.ic(1); self.op(o::I_NE);
        self.branch(|g| {
            g.touch_lists(i, s);
            g.stmt(s);
            g.get(r);
            g.open(o::IF, VOID); g.ic(id as i32); g.call(rid!("memo_end")); g.end();
        }, None::<fn(&mut Self)>);
        self.fi(r);
        let m = self.block_mask(Block { a: i, n: 1 }) | ATTR;
        self.kill(m);
    }
    fn stmt(&mut self, s: S) {
        let l = matches!(s, S::Repeat(..) | S::While(..) | S::ForEach(..)) as u32;
        let blind = l == 1 && self.loops == 0 && self.memo.outer[self.f] && self.calls_memo(stmt_blocks(s)[0]);
        let at = &raw const crate::memo::BLIND as u32;
        let old = if blind { self.li() } else { 0 };
        // 途中で抜けた場合は立ったままになるが、再利用しなくなるだけで、次にスレッドが動くときに戻る
        if blind { self.ic(0); self.iload(at); self.set(old); self.ic(0); self.ic(1); self.istore(at) }
        self.loops += l;
        self.stmt_in(s);
        self.loops -= l;
        if blind { self.ic(0); self.get(old); self.istore(at); self.fi(old) }
    }
    fn calls_memo(&self, b: Block) -> bool {
        (b.a..b.a + b.n).any(|i| { let s = self.ir.st[i as usize]; matches!(s, S::Call(p, _) if self.memo.inside[p as usize]) || stmt_blocks(s).iter().any(|&c| self.calls_memo(c)) })
    }
    fn stmt_in(&mut self, s: S) {
        match s {
            S::Set(v, e) => self.var_set(v, e),
            S::Add(l, e) => {
                if matches!(self.ex(e), E::Const(_) | E::Var(_) | E::Param(_)) || true {
                    let (n, v, h) = (self.li(), self.lf(), self.li());
                    self.val(e); self.set(v);
                    self.list_addr(l); self.tee(h); self.iload(4); self.tee(n);
                    self.get(h); self.iload(8); self.op(o::I_LTU);
                    self.open(o::IF, VOID);
                    self.get(h); self.iload(0); self.get(n); self.ic(3); self.op(o::I_SHL); self.op(o::I_ADD); self.get(v); self.fstore(0);
                    self.get(h); self.get(n); self.ic(1); self.op(o::I_ADD); self.istore(4);
                    self.op(o::ELSE);
                    self.get(h); self.get(v); self.op(o::I64_BITS); self.call(rid!("list_add"));
                    self.end();
                    self.fi(n); self.ff(v); self.fi(h);
                    self.kill(bit(l));
                }
            }
            S::Del(l, e) => { self.list_addr(l); self.boxed(e); self.call(rid!("list_del")); self.kill(bit(l)) }
            S::Clear(l) => { self.list_addr(l); self.call(rid!("list_clear")); self.kill(bit(l)) }
            S::Ins(l, i, e) => { self.list_addr(l); self.boxed(i); self.boxed(e); self.call(rid!("list_ins")); self.kill(bit(l)) }
            S::Rep(l, i, e) => {
                if self.ty(i) == STR || matches!(self.ex(i), E::Const(v) if !is_num(v)) {
                    self.list_addr(l); self.boxed(i); self.boxed(e); self.call(rid!("list_set")); return self.kill(bit(l));
                }
                let n = self.saved.len();
                let (x, v) = (self.li(), self.lf());
                self.val(e); self.set(v);
                if let Some(a) = self.checked_addr(l, i) {
                    self.get(v); self.fstore(a);
                    self.fi(x); self.ff(v);
                    return self.kill(bit(l));
                }
                self.index_off(i, -1); self.tee(x); self.list_len(l); self.op(o::I_LTU);
                self.open(o::IF, VOID);
                self.list_ptr(l); self.get(x); self.ic(3); self.op(o::I_SHL); self.op(o::I_ADD); self.get(v); self.fstore(0);
                if self.idx_risky(i) {
                    self.op(o::ELSE);
                    self.nocache += 1;
                    self.list_addr(l); self.index_slow(i);
                    self.nocache -= 1;
                    self.get(v); self.op(o::I64_BITS); self.call(rid!("list_set"));
                }
                self.end();
                self.fi(x); self.ff(v);
                self.restore(n);
                self.kill(bit(l));
            }
            S::If(c, a, b) => {
                if let E::Const(v) = self.ex(c) { return self.block(if to_bool(v) { a } else { b }, false) }
                self.bool(c);
                if self.int_on() {
                    // 整数の区間は、分かれた両方の道のものを合わせる
                    let old = self.im.clone();
                    let mut mid = old.clone();
                    let m = &mut mid;
                    self.branch(|g| { g.block(a, false); *m = std::mem::replace(&mut g.im, old) }, if b.n > 0 { Some(|g: &mut Self| g.block(b, false)) } else { None });
                    return self.int_join(&mid);
                }
                self.branch(|g| g.block(a, false), if b.n > 0 { Some(|g: &mut Self| g.block(b, false)) } else { None });
            }
            S::Repeat(c, b) => {
                // 回数は丸めた整数なので i64 で数える (∞ は実質終わらない回数になる)
                let n = self.local(I64);
                self.num(c); self.round(); self.op(0xFC); self.op(6); self.set(n);
                let np = self.promote(b, None);
                let m = self.block_mask(b);
                self.kill(m);
                self.hoist(b, None, m);
                let base = self.enter();
                self.open(o::BLOCK, VOID);
                self.get(n); self.lc(1); self.op(0x53); self.u(o::BR_IF, 0);
                let ip = self.int_plan(b, None, None);
                if let Some(p) = ip { self.open(o::BLOCK, VOID); self.int_loop(p, b, None, Some(n), None, &base); self.end(); self.again(&base) }
                self.open(o::LOOP, VOID);
                self.body(b);
                self.backedge(b, None);
                self.get(n); self.lc(-1); self.op(0x7C); self.tee(n); self.op(0x50); self.op(o::I_EQZ); self.u(o::BR_IF, 0);
                self.end();
                self.end();
                self.rejoin(&base);
                self.exit();
                self.demote(np);
                self.free_l.push(n);
            }
            S::While(c, b, _) => {
                let np = self.promote(b, Some(c));
                let m = self.block_mask(b);
                self.kill(m);
                self.hoist(b, Some(c), m);
                let base = self.enter();
                self.open(o::BLOCK, VOID);
                let ip = self.int_plan(b, Some(c), None);
                if let Some(p) = ip { self.open(o::BLOCK, VOID); self.int_loop(p, b, Some(c), None, None, &base); self.end(); self.again(&base) }
                self.open(o::LOOP, VOID);
                if !matches!(self.ex(c), E::Const(v) if to_bool(v)) { self.bool(c); self.op(o::I_EQZ); self.u(o::BR_IF, 1) }
                self.body(b);
                self.backedge(b, Some(c));
                self.u(o::BR, 0);
                self.end();
                self.end();
                self.rejoin(&base);
                self.exit();
                self.demote(np);
            }
            S::ForEach(v, c, b) => {
                let n = self.lf();
                let np = self.promote_with(b, Some(c), Some(v));
                let m = self.block_mask(b) | bit(v);
                self.kill(m);
                self.fc(0); self.set(n);
                let base = self.enter();
                self.open(o::BLOCK, VOID);
                let ip = self.int_plan(b, Some(c), Some(v));
                if let Some(p) = ip { self.open(o::BLOCK, VOID); self.int_loop(p, b, None, None, Some((v, n, c)), &base); self.end(); self.again(&base) }
                self.open(o::LOOP, VOID);
                self.get(n); self.num(c); self.op(o::F_LT); self.op(o::I_EQZ); self.u(o::BR_IF, 1);
                self.inc_foreach(v, n);
                self.body(b);
                self.backedge(b, Some(c));
                self.u(o::BR, 0);
                self.end();
                self.end();
                self.rejoin(&base);
                self.exit();
                self.demote(np);
                self.ff(n);
            }
            S::Call(p, a) => self.plain_call(p, a),
            S::Return(_) if !self.inl.is_empty() => { let &(_, d, from) = self.inl.last().unwrap(); self.flush_from(from, None); let n = self.depth - d; self.u(o::BR, n) }
            S::Return(e) => {
                if let Some(e) = e { self.ic(0); self.val(e); let r = self.env.ret; self.fstore(r) }
                self.leave(0)
            }
            S::StopAll => { self.flush(None); self.c.push(0x10); leb(&mut self.c, RT.len() as u32); self.leave(3) }
            S::DeleteClone => {
                self.flush(None);
                self.get_target(); self.c.push(0x10); leb(&mut self.c, RT.len() as u32 + 1);
                self.open(o::IF, VOID); self.leave(3); self.end();
            }
            S::Rt(r, a) => { if reads_all(r) { self.flush(None) } self.rt_args(r, a); self.call(r as u32); self.kill(ATTR) }
            _ => {}
        }
    }
    fn inc_foreach(&mut self, v: u32, n: u32) {
        self.kill(bit(v));
        self.get(n); self.fc(1f64.to_bits()); self.op(o::F_ADD); self.set(n);
        if let Some(p) = self.prom_of(v) { let l = self.prom[p].local; self.get(n); self.set(l); if self.prom[p].through { let a = self.addr(v); self.get(n); self.fstore(a) } }
        else { let a = self.addr(v); self.get(n); self.fstore(a) }
    }
    fn backedge(&mut self, b: Block, c: Option<Eid>) {
        if unsafe { crate::DEBUG_LOOPS } { self.call(rid!("is_stuck")); self.open(o::IF, VOID); self.op(0); self.end() }
        if unsafe { crate::host::LOOP_LIMIT } > 0.0 {
            // 毎周の関数呼び出しは小さなループには重いので、数えるところまではここに書く
            let (at, n) = (&raw const crate::host::LOOP_TICKS as u32, self.li());
            self.ic(0); self.ic(0); self.iload(at); self.ic(1); self.op(o::I_ADD); self.tee(n); self.istore(at);
            self.get(n); self.ic(1023); self.op(o::I_AND); self.op(o::I_EQZ);
            self.open(o::IF, VOID); self.call(rid!("watch_loop")); self.end();
        }
        if self.block_allocs(b) || c.map_or(false, |c| self.ex_allocs(c)) { self.gc_check() }
    }
    fn ex_allocs(&self, e: Eid) -> bool {
        let mut r = match self.ex(e) { E::Rt(r, _) => RT[r as usize].2 == 'v', E::ListText(_) => true, E::Call(p, _) => self.ir.funcs[p as usize].allocs, _ => false };
        each_child(self.ir, e, &mut |c| r = r || self.ex_allocs(c));
        r
    }
    fn block_allocs(&self, b: Block) -> bool {
        (b.a..b.a + b.n).any(|i| {
            let s = self.ir.st[i as usize];
            // 呼び出し先が割り当てるなら、その関数の入口で検査される
            let mut r = stmt_blocks(s).iter().any(|&b| self.block_allocs(b));
            stmt_exprs(self.ir, s, &mut |e| r = r || self.ex_allocs(e));
            r
        })
    }

    // ---- 変数のローカル昇格 ----

    fn promote(&mut self, b: Block, cond: Option<Eid>) -> usize { self.promote_with(b, cond, None) }
    /// each: 毎回書かれる変数 (for each)
    fn promote_with(&mut self, b: Block, cond: Option<Eid>, each: Option<u32>) -> usize {
        let start = self.prom.len();
        let mut w: Vec<(u32, f64, bool, bool)> = Vec::new(); // var, 利得, 書く, リストの構造が変わる
        let mut calls: Vec<(u32, f64)> = Vec::new();
        let mut all_flush = 0.0;
        if let Some(c) = cond { self.count_ex(c, 1.0, &mut w, &mut calls, &mut all_flush) }
        self.count(b, 1.0, &mut w, &mut calls, &mut all_flush);
        if let Some(v) = each { bump(&mut w, v, 1.0, true, false) }
        for (v, mut gain, wr, resized) in w {
            if self.prom_of(v).is_some() { continue }
            let x = &self.ir.vars[v as usize];
            if x.cloud { continue }
            if x.list {
                if resized || calls.iter().any(|c| has(&self.an.writes[c.0 as usize], v)) { continue }
            } else {
                for c in &calls {
                    let (r, wt) = (has(&self.an.reads[c.0 as usize], v), has(&self.an.writes[c.0 as usize], v));
                    if wt { gain -= c.1 }
                    if wr && (r || wt) { gain -= c.1 }
                }
                if wr { gain -= all_flush }
            }
            if gain <= 0.3 { continue }
            let through = x.ty & STR != 0;
            let a = self.addr(v);
            if x.list {
                let (p, n) = (self.li(), self.li());
                self.iload(a); self.set(p);
                let a = self.addr(v); self.iload(a + 4); self.set(n);
                self.prom.push(Prom { var: v, local: p, len: n, dirty: false, through: false });
            } else {
                let l = self.lf();
                self.fload(a); self.set(l);
                // 呼び出しのつもりで数えた手続きが展開されることもあるので、その書き込みも考慮する
                let wr = wr || calls.iter().any(|c| has(&self.an.writes[c.0 as usize], v));
                self.prom.push(Prom { var: v, local: l, len: 0, dirty: wr, through });
            }
        }
        start
    }
    fn demote(&mut self, start: usize) {
        for i in start..self.prom.len() {
            let p = &self.prom[i];
            let (v, l, d) = (p.var, p.local, p.dirty && !p.through);
            if d { let a = self.addr(v); self.get(l); self.fstore(a) }
        }
        while self.prom.len() > start {
            let p = self.prom.pop().unwrap();
            if self.ir.vars[p.var as usize].list { self.fi(p.local); self.fi(p.len) } else { self.ff(p.local) }
        }
    }
    fn count_ex(&self, e: Eid, k: f64, w: &mut Vec<(u32, f64, bool, bool)>, calls: &mut Vec<(u32, f64)>, fl: &mut f64) {
        match self.ex(e) {
            E::Var(v) => bump(w, v, k, false, false),
            E::OfVar(v) => bump(w, v, if self.ir.targets[self.ir.vars[v as usize].target as usize].cloneable { -1e9 } else { k }, false, false),
            E::ListGet(l, _) => bump(w, l, k * 2.0, false, false),
            E::ListLen(l) => bump(w, l, k, false, false),
            E::Call(p, _) => calls.push((p, k)),
            E::Rt(r, _) if reads_all(r) => *fl += k,
            _ => {}
        }
        each_child(self.ir, e, &mut |c| self.count_ex(c, k, w, calls, fl));
    }
    fn count(&self, b: Block, k: f64, w: &mut Vec<(u32, f64, bool, bool)>, calls: &mut Vec<(u32, f64)>, fl: &mut f64) { self.count_d(b, k, w, calls, fl, 0) }
    fn count_d(&self, b: Block, k: f64, w: &mut Vec<(u32, f64, bool, bool)>, calls: &mut Vec<(u32, f64)>, fl: &mut f64, depth: u32) {
        for i in b.a..b.a + b.n {
            let s = self.ir.st[i as usize];
            let mut kk = k;
            match s {
                S::Set(v, _) => bump(w, v, k, true, false),
                S::ForEach(v, ..) => { bump(w, v, k * 8.0, true, false); kk = k * 8.0 }
                S::Rep(l, ..) => bump(w, l, k * 2.0, false, false),
                S::Add(l, _) | S::Del(l, _) | S::Clear(l) | S::Ins(l, ..) => bump(w, l, 0.0, false, true),
                S::Repeat(..) | S::While(..) => kk = k * 8.0,
                S::If(..) => kk = k * 0.5,
                S::Call(p, _) if self.can_inline(p) && depth < 4 => self.count_d(self.ir.funcs[p as usize].body, k, w, calls, fl, depth + 1),
                S::Call(p, _) => calls.push((p, k)),
                S::Rt(r, _) if reads_all(r) => *fl += k,
                S::DeleteClone | S::StopAll => *fl += k * 0.01,
                _ => {}
            }
            let ek = if matches!(s, S::While(..) | S::ForEach(..)) { kk } else { k };
            stmt_exprs(self.ir, s, &mut |e| self.count_ex(e, ek, w, calls, fl));
            for c in stmt_blocks(s) { self.count_d(c, kk, w, calls, fl, depth) }
        }
    }

    // ---- 状態機械 ----

    fn label(&mut self) -> u32 { self.labels.push(u32::MAX); self.labels.len() as u32 - 1 }
    fn bind(&mut self, l: u32) {
        self.stirred = false;
        self.kill(!0);
        // 依存のない値 (定数だけの式など) も捨てる
        while let Some(a) = self.avail.pop() { self.drop_av(a) }
        self.op(o::END);
        self.labels[l as usize] = self.seg_starts.len() as u32;
        self.seg_starts.push(self.c.len());
    }
    fn state_const(&mut self, l: u32) {
        self.op(0x41);
        self.fix_const.push((self.c.len(), l));
        self.c.extend_from_slice(&[0x80, 0x80, 0]);
    }
    fn goto(&mut self, l: u32) {
        self.state_const(l);
        let s = self.st;
        self.set(s);
        self.op(o::BR);
        self.fix_br.push((self.c.len(), self.seg_starts.len() as u32, self.depth));
        self.c.extend_from_slice(&[0x80, 0x80, 0]);
    }
    fn yield_to(&mut self, l: u32, code: i32) {
        self.get(0); self.state_const(l); self.istore(4);
        self.ic(code); self.op(o::RETURN);
    }
    fn slot(&mut self) -> u32 { self.nslots += 1; (self.nslots - 1) * 8 }
    fn unless_goto(&mut self, l: u32) { self.op(o::I_EQZ); self.open(o::IF, VOID); self.goto(l); self.end() }

    fn loop_back(&mut self, top: u32) {
        if self.ir.funcs[self.f].warp { self.goto(top) } else { self.yield_to(top, 1) }
    }
    fn ystmt(&mut self, s: S, last: bool) {
        match s {
            S::If(c, a, b) => {
                let (l1, l2) = (self.label(), self.label());
                self.bool(c);
                self.unless_goto(l1);
                self.block(a, last);
                if b.n > 0 { self.goto(l2) }
                self.bind(l1);
                self.block(b, last);
                self.bind(l2);
            }
            S::Repeat(c, b) => {
                let (top, end, cont, n) = (self.label(), self.label(), self.label(), self.slot());
                self.stir_slot();
                self.get(0); self.num(c); self.round(); self.fstore(n);
                self.bind(top);
                self.get(0); self.fload(n); self.fc(0); self.op(o::F_GT);
                self.unless_goto(end);
                self.cont.push(cont);
                self.block(b, true);
                self.cont.pop();
                let dec = |g: &mut Self| { g.stir_slot(); g.get(0); g.get(0); g.fload(n); g.fc((-1f64).to_bits()); g.op(o::F_ADD); g.fstore(n) };
                dec(self);
                self.loop_back(top);
                self.bind(cont);
                dec(self);
                self.goto(top);
                self.bind(end);
            }
            S::While(c, b, stuck) => {
                let (top, end, cont) = (self.label(), self.label(), self.label());
                self.bind(top);
                if !matches!(self.ex(c), E::Const(v) if to_bool(v)) { self.bool(c); self.unless_goto(end) }
                self.cont.push(cont);
                self.block(b, true);
                self.cont.pop();
                if stuck && self.ir.funcs[self.f].warp {
                    self.call(rid!("is_stuck"));
                    self.open(o::IF, VOID); self.yield_to(top, 1); self.end();
                }
                self.loop_back(top);
                self.bind(cont);
                self.goto(top);
                self.bind(end);
            }
            S::ForEach(v, c, b) => {
                let (top, end, cont, n) = (self.label(), self.label(), self.label(), self.slot());
                self.stir_slot();
                self.get(0); self.fc(0); self.fstore(n);
                self.bind(top);
                self.get(0); self.fload(n); self.num(c); self.op(o::F_LT);
                self.unless_goto(end);
                let l = self.lf();
                self.get(0); self.fload(n); self.set(l);
                self.stir_here();
                self.inc_foreach(v, l);
                self.get(0); self.get(l); self.fstore(n);
                self.ff(l);
                self.cont.push(cont);
                self.block(b, true);
                self.cont.pop();
                self.loop_back(top);
                self.bind(cont);
                self.goto(top);
                self.bind(end);
            }
            S::Wait(e) => {
                let (top, end, s, d) = (self.label(), self.label(), self.slot(), self.slot());
                self.get(0); self.fc(0); self.fc(1000f64.to_bits()); self.num(e); self.op(o::F_MUL); self.op(0xA5); self.fstore(d);
                self.get(0); self.call(rid!("wait_begin")); self.fstore(s);
                if !self.ir.funcs[self.f].warp { self.yield_to(top, 1) }
                self.bind(top);
                self.call(rid!("now")); self.get(0); self.fload(s); self.op(o::F_SUB); self.get(0); self.fload(d); self.op(o::F_LT);
                self.unless_goto(end);
                if self.ir.funcs[self.f].warp { self.call(rid!("stuck")) }
                self.yield_to(top, 1);
                self.bind(end);
            }
            S::WaitUntil(c) => {
                let (top, end) = (self.label(), self.label());
                self.bind(top);
                self.bool(c); self.op(o::I_EQZ);
                self.unless_goto(end);
                if self.ir.funcs[self.f].warp { self.call(rid!("stuck")) }
                self.yield_to(top, 1);
                self.bind(end);
            }
            S::Poll(r, a) => {
                let (top, end) = (self.label(), self.label());
                self.rt_args(r, a); self.call(r as u32);
                self.unless_goto(end);
                self.yield_to(top, 1);
                self.bind(top);
                self.get_target(); self.call(rid!("poll"));
                self.unless_goto(end);
                self.yield_to(top, 1);
                self.bind(end);
            }
            S::Promise(r, a) => {
                let (top, end) = (self.label(), self.label());
                self.rt_args(r, a); self.call(r as u32);
                self.unless_goto(end);
                self.yield_to(top, 1);
                self.bind(top);
                if last { if let Some(&c) = self.cont.last() { self.goto(c) } }
                self.bind(end);
            }
            S::Call(p, a) => {
                self.need(p);
                let after = self.label();
                let mut ls = Vec::new();
                for i in 0..a.1 { self.arg(p, a, i); let l = self.lf(); self.set(l); ls.push(l) }
                self.stir_slot();
                self.get(0); self.state_const(after); self.istore(4);
                let recursive = p as usize == self.f && !self.ir.funcs[self.f].warp;
                let fp = self.li();
                // テーブル番号。スロット数は後から実行時に引く
                self.ic((self.table + p) as i32); self.ic(p as i32); self.call(rid!("push")); self.set(fp);
                for (i, l) in ls.into_iter().enumerate() { self.get(fp); self.get(l); self.fstore(16 + 8 * i as u32); self.ff(l) }
                self.fi(fp);
                self.ic(if recursive { 1 } else { 2 }); self.op(o::RETURN);
                self.bind(after);
            }
            _ => self.stmt(s),
        }
    }
}
fn bump(w: &mut Vec<(u32, f64, bool, bool)>, v: u32, k: f64, wr: bool, rs: bool) {
    if let Some(x) = w.iter_mut().find(|x| x.0 == v) { x.1 += k; x.2 |= wr; x.3 |= rs } else { w.push((v, k, wr, rs)) }
}
/// 何も変わっていなければ、同じフレームの間は同じ値を返す式の命令
pub fn steady(r: u16) -> bool {
    is!(r, "eq_s" | "eq_n" | "join" | "letter" | "length" | "letter2" | "contains" | "last_key" | "backdrop_name" | "costume_name" | "answer" | "username" | "timer" | "mouse_x" | "mouse_y" | "mouse_down"
        | "counter" | "distance" | "key_down" | "touching" | "touching_color" | "color_touching" | "tempo" | "sensing_of")
}
/// 関数番号 (固定長LEB)
fn func_index(p: u32) -> [u8; 5] { leb5(RT.len() as u32 + 2 + p) }
fn leb5(n: u32) -> [u8; 5] { [n as u8 | 128, (n >> 7) as u8 | 128, (n >> 14) as u8 | 128, (n >> 21) as u8 | 128, (n >> 28) as u8] }
fn leb3(n: u32) -> [u8; 3] { [n as u8 | 128, (n >> 7) as u8 | 128, (n >> 14) as u8] }

fn section(out: &mut Vec<u8>, id: u8, body: Vec<u8>) { out.push(id); leb(out, body.len() as u32); out.extend(body) }

pub struct Output { pub wasm: Vec<u8>, pub slots: Vec<u32> }

/// 全関数を生成。table: 関数テーブルの開始位置
pub fn generate(ir: &Ir, an: &Analysis, env: &Env, table: u32) -> Output {
    // 型: 0=(i32 i32)->i32 状態機械, 以降は必要に応じて
    let mut types: Vec<Vec<u8>> = vec![vec![0x60, 2, I32, I32, 1, I32]];
    let mut type_of = |t: Vec<u8>| -> u32 { types.iter().position(|x| *x == t).unwrap_or_else(|| { types.push(t); types.len() - 1 }) as u32 };
    let mut imports = Vec::new();
    let imp = |imports: &mut Vec<u8>, name: &str, t: u32| { imports.extend_from_slice(b"\x01r"); leb(imports, name.len() as u32); imports.extend_from_slice(name.as_bytes()); imports.push(0); leb(imports, t) };
    leb(&mut imports, RT.len() as u32 + 4);
    for (name, args, ret, _) in RT {
        let mut t = vec![0x60, args.len() as u8];
        t.extend(args.bytes().map(|c| match c { b't' | b'i' | b'b' => I32, b'v' => I64, _ => F64 }));
        match ret { ' ' => t.push(0), 'v' => t.extend([1, I64]), 'b' | 'i' => t.extend([1, I32]), _ => t.extend([1, F64]) }
        let t = type_of(t);
        imp(&mut imports, name, t);
    }
    let t = type_of(vec![0x60, 0, 0]); imp(&mut imports, "stop_all", t);
    let t = type_of(vec![0x60, 1, I32, 1, I32]); imp(&mut imports, "delete_clone", t);
    imports.extend_from_slice(b"\x01r\x06memory\x02\x00\x01");
    imports.extend_from_slice(b"\x01r\x05table\x01\x70\x00\x01");

    let mut funcs = Vec::new();
    let mut code = Vec::new();
    let nf = ir.funcs.len();
    let npred = ir.hats.iter().filter(|h| h.pred.is_some()).count();
    leb(&mut funcs, (nf + npred) as u32);
    let mut ftypes = vec![0u32; nf];
    let mut bodies: Vec<std::ops::Range<usize>> = vec![0..0; nf]; // text の中の範囲
    let mut text: Vec<u8> = Vec::with_capacity(1 << 16);
    leb(&mut code, (nf + npred) as u32);
    let mut slots = vec![0; nf];
    #[cfg(feature = "native")] let mut states = vec![0; nf];
    let memo = crate::memo::choose(ir, &an.sy, &env.targets);
    let mut g = G {
        ir, env, an, f: 0, c: Vec::with_capacity(4096), locals: Vec::new(), base: 0, free_f: Vec::new(), free_i: Vec::new(), saved: Vec::new(), prom: Vec::new(), depth: 0,
        coro: false, ss: u32::MAX, seg_starts: Vec::new(), labels: Vec::new(), fix_br: Vec::new(), fix_const: Vec::new(), st: 0, nslots: 0, cont: Vec::new(), table,
        inl: Vec::new(), inl_f: Vec::new(), budget: 0, memo, loops: 0, im: Default::default(), free_l: Vec::new(), idup: 0, stirred: false, stirs: vec![0; nf],
        avail: Vec::new(), nocache: 0, scope: 0, deferred: Vec::new(), called: vec![false; nf], todo: Vec::new(), checked: Vec::new(), dup: 0, sure: Vec::new(), hints: Vec::new(),
    };
    for h in ir.hats.iter().rev() { g.need(h.func) }
    let finish = |g: &G, code: &mut Vec<u8>, head: &[u8]| -> Vec<u8> {
        let mut l = Vec::new();
        let mut runs: Vec<(u32, u8)> = Vec::new();
        for &t in &g.locals { match runs.last_mut() { Some(r) if r.1 == t => r.0 += 1, _ => runs.push((1, t)) } }
        leb(&mut l, runs.len() as u32);
        for (n, t) in runs { leb(&mut l, n); l.push(t) }
        leb(code, (l.len() + head.len() + g.c.len()) as u32);
        code.extend_from_slice(&l); code.extend_from_slice(head); code.extend_from_slice(&g.c);
        // 位置は本体の先頭から数える
        let mut h = Vec::with_capacity(g.hints.len() * 5 + 4);
        if g.hints.is_empty() { return h }
        leb(&mut h, g.hints.len() as u32);
        for &(at, likely) in &g.hints { leb(&mut h, (l.len() + head.len()) as u32 + at); h.extend([1, likely as u8]) }
        h
    };
    let reset = |g: &mut G, f: usize, base: u32, coro: bool| {
        g.f = f; g.c.clear(); g.hints.clear(); g.locals.clear(); g.base = base; g.free_f.clear(); g.free_i.clear(); g.saved.clear(); g.prom.clear(); g.depth = 0; g.coro = coro; g.ss = u32::MAX;
        g.seg_starts.clear(); g.labels.clear(); g.fix_br.clear(); g.fix_const.clear(); g.cont.clear(); g.avail.clear(); g.nocache = 0; g.scope = 0; g.deferred.clear(); g.inl.clear(); g.inl_f.clear(); g.budget = 1500; g.checked.clear(); g.sure.clear(); g.dup = 1200; g.loops = 0; g.free_l.clear(); g.im = Default::default(); g.idup = 1500; g.stirred = false;
    };
    let pt = type_of(vec![0x60, 1, I32, 1, I32]);
    let mut preds = Vec::new();
    // 先頭の npred 個は条件 (並びでは手続きの後ろ)、その後は作った順の手続き
    let mut hints: Vec<(u32, Vec<u8>)> = Vec::new();
    // 条件の中からも手続きが呼ばれ得るので先に作る
    for h in &ir.hats {
        if let Some(p) = h.pred {
            reset(&mut g, h.func as usize, 1, false);
            g.bool(p);
            g.op(o::END);
            let h = finish(&g, &mut preds, &[]);
            hints.push((hints.len() as u32, h));
        }
    }
    while let Some(f) = g.todo.pop() {
        let f = f as usize;
        let fun = &ir.funcs[f];
        let at = text.len();
        if fun.yields {
            reset(&mut g, f, 2, true);
            g.nslots = 2 + fun.nparams;
            g.st = g.li();
            g.block(fun.body, false);
            g.leave(0);
            g.op(o::END); // 最後の区間の loop を閉じる
            g.op(0x00);
            g.op(o::END);
            // 先頭の分岐表を作り、ジャンプ先を埋める
            let n = g.seg_starts.len() as u32; // 区間0の後ろにある区間の数
            let segs = std::mem::take(&mut g.labels);
            for &(at, l) in &g.fix_const { let s = leb3(segs[l as usize] + 1); g.c[at..at + 3].copy_from_slice(&s) }
            for &(at, seg, d) in &g.fix_br { let s = leb3(d + n - seg); g.c[at..at + 3].copy_from_slice(&s) }
            let mut head = Vec::new();
            head.extend_from_slice(&[0x20, 0, 0x28, 2, 4, 0x21]); leb(&mut head, g.st);
            head.extend_from_slice(&[o::LOOP, VOID]);
            for _ in 0..n + 1 { head.extend_from_slice(&[o::BLOCK, VOID]) }
            head.push(0x20); leb(&mut head, g.st);
            head.push(0x0E); leb(&mut head, n);
            for i in 0..=n { leb(&mut head, i) }
            head.push(o::END);
            let h = finish(&g, &mut text, &head);
            hints.push((f as u32, h));
            slots[f] = g.nslots;
            #[cfg(feature = "native")] { states[f] = g.seg_starts.len() as u32 + 1 }
        } else {
            let mut t = vec![0x60];
            leb(&mut t, 1 + fun.nparams);
            t.push(I32);
            t.extend(std::iter::repeat(F64).take(fun.nparams as usize));
            if fun.retires { t.extend([1, I32]) } else { t.push(0) }
            ftypes[f] = type_of(t);
            reset(&mut g, f, 1 + fun.nparams, false);
            if fun.allocs && !ir.has_return {
                let strs: Vec<u32> = (0..fun.nparams).filter(|&i| fun.params[i as usize] & STR != 0).collect();
                if !strs.is_empty() {
                    let s = g.li();
                    g.ss = s;
                    g.ic(0); g.iload(env.shadow); g.set(s);
                    for (k, &p) in strs.iter().enumerate() { g.get(s); g.get(1 + p); g.fstore(k as u32 * 8) }
                    g.ic(0); g.get(s); g.ic(strs.len() as i32 * 8); g.op(o::I_ADD); g.istore(env.shadow);
                }
                g.gc_check();
            }
            g.block(fun.body, false);
            g.leave(0);
            g.op(o::END);
            let h = finish(&g, &mut text, &[]);
            hints.push((f as u32, h));
        }
        bodies[f] = at..text.len();
    }
    #[cfg(feature = "native")] crate::native::pack(ir, an, env, &g.memo, table, &slots, &states);
    code.reserve(text.len() + preds.len() + nf * 3);
    for f in 0..nf {
        leb(&mut funcs, ftypes[f]);
        // 呼ばれない関数は unreachable だけ
        if bodies[f].is_empty() { code.extend_from_slice(&[3, 0, 0, o::END]) } else { code.extend_from_slice(&text[bodies[f].clone()]) }
    }
    for _ in 0..npred { leb(&mut funcs, pt) }
    code.extend_from_slice(&preds);
    let mut out = b"\0asm\x01\0\0\0".to_vec();
    let mut ts = Vec::new();
    leb(&mut ts, types.len() as u32);
    for t in types { ts.extend(t) }
    section(&mut out, 1, ts);
    section(&mut out, 2, imports);
    section(&mut out, 3, funcs);
    let mut el = vec![1, 0, 0x41];
    sleb(&mut el, table as i64);
    el.push(o::END);
    leb(&mut el, (nf + npred) as u32);
    for i in 0..(nf + npred) as u32 { leb(&mut el, RT.len() as u32 + 2 + i) }
    section(&mut out, 9, el);
    for h in &mut hints[..npred] { h.0 += nf as u32 }
    hints.retain(|h| !h.1.is_empty());
    hints.sort_unstable_by_key(|h| h.0);
    let mut hs = Vec::with_capacity(32 + hints.iter().map(|h| h.1.len() + 5).sum::<usize>());
    leb(&mut hs, 25); hs.extend_from_slice(b"metadata.code.branch_hint");
    leb(&mut hs, hints.len() as u32);
    for (f, h) in &hints { leb(&mut hs, RT.len() as u32 + 2 + f); hs.extend_from_slice(h) }
    section(&mut out, 0, hs);
    section(&mut out, 10, code);
    Output { wasm: out, slots }
}
