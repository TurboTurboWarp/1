//! native 版 (デスクトップ) の生成器 (native/src/gen.cpp) に渡す表。Ir と Analysis と、値の再利用の計画を、u32 の列に並べる。
//! 並びを変えたら prog.cpp も直すこと
use crate::codegen::{self, reads_all, Analysis, Env, RT};
use crate::ir::*;
use crate::value::*;

static mut TABLE: Vec<u32> = Vec::new();
#[no_mangle]
extern "C" fn native_ir() -> u32 { unsafe { (*(&raw const TABLE)).as_ptr() as u32 } }
#[no_mangle]
extern "C" fn native_ir_len() -> u32 { unsafe { (*(&raw const TABLE)).len() as u32 } }
#[no_mangle]
extern "C" fn native_ir_free() { unsafe { TABLE = Vec::new() } }

fn two(o: &mut Vec<u32>, x: u64) { o.push(x as u32); o.push((x >> 32) as u32) }

/// states: 状態機械ごとの区間の数 (確かめるため)
pub fn pack(ir: &Ir, an: &Analysis, env: &Env, plan: &crate::memo::Plan, table: u32, slots: &[u32], states: &[u32]) {
    let mut o: Vec<u32> = Vec::with_capacity(ir.ex.len() * 7 + ir.st.len() * 8 + 4096);
    let at = |p: *const u32| p as u32;
    let preds: Vec<&Hat> = ir.hats.iter().filter(|h| h.pred.is_some()).collect();
    let ncanon = an.deps.len();
    o.extend([0x7474_7731, table, RT.len() as u32, ir.targets.len() as u32, ir.vars.len() as u32, ir.funcs.len() as u32, ir.ex.len() as u32, ir.st.len() as u32, ir.args.len() as u32, ncanon as u32, ir.hats.len() as u32, preds.len() as u32]);
    o.push(ir.has_return as u32 | (an.has_random as u32) << 1 | (unsafe { crate::DEBUG_LOOPS } as u32) << 2 | (unsafe { crate::host::LOOP_LIMIT > 0.0 } as u32) << 3 | (plan.any as u32) << 4 | (!plan.ids.is_empty() as u32) << 5);
    let f = env.off;
    o.extend([env.gc_flag, env.shadow, env.ret, env.args, f.x, f.y, f.dir, f.size, f.volume, f.costume]);
    o.extend([at(&raw const crate::memo::TAINT), at(&raw const crate::rt::BUSY), at(&raw const crate::rt::SLOT), &raw const crate::memo::NEXT as u32, at(&raw const crate::memo::BLIND), at(&raw const crate::host::LOOP_TICKS), crate::memo::skip_at(0), crate::memo::skip_at(u32::MAX)]);
    // 実行部の関数: 名前 (16 バイト)、引数の数と文字 (7 バイト)、戻り値、型、性質
    for (i, (name, args, ret, ty)) in RT.iter().enumerate() {
        let mut b = [0u8; 40];
        b[..name.len()].copy_from_slice(name.as_bytes());
        b[24..24 + args.len()].copy_from_slice(args.as_bytes());
        b[32] = *ret as u8; b[33] = *ty; b[34] = crate::memo::impure(i as u32) as u8 | (codegen::steady(i as u16) as u8) << 1 | (reads_all(i as u16) as u8) << 2;
        for c in b.chunks(4) { o.push(u32::from_le_bytes(c.try_into().unwrap())) }
    }
    for (t, &p) in ir.targets.iter().zip(&env.targets) { o.extend([p, t.cloneable as u32]) }
    for (i, v) in ir.vars.iter().enumerate() {
        o.extend([v.target, v.off, v.ty as u32 | (v.frac as u32) << 8 | (v.list as u32) << 9 | (v.cloud as u32) << 10, an.canon_var(ir, i as u32), plan.ids.get(&(i as u32)).copied().unwrap_or(0)]);
    }
    let words = ir.vars.len() / 64 + 1;
    for (i, x) in ir.funcs.iter().enumerate() {
        let fl = [x.warp, x.yields, x.retires, x.allocs, an.inline[i], plan.outer[i], plan.inside[i], x.proc];
        o.extend([x.target, fl.iter().enumerate().fold(0, |n, (k, &b)| n | (b as u32) << k), x.nparams, x.body.a, x.body.n, an.size[i], plan.calls[i].map_or(0, |c| c + 1), slots[i], states[i]]);
        two(&mut o, an.mask[i]);
        for k in 0..x.nparams as usize { o.push(x.params.get(k).copied().unwrap_or(NUM) as u32 | (x.pfrac.get(k).copied().unwrap_or(false) as u32) << 8 | (x.pnum[k] as u32) << 9) }
        for s in [&an.reads[i], &an.writes[i], &an.items[i]] { for w in 0..words { two(&mut o, s[w]) } }
    }
    let mut owner = vec![0usize; ir.ex.len()];
    for (i, x) in ir.funcs.iter().enumerate() { for e in x.ex.0..x.ex.1 { owner[e as usize] = i } }
    // 式: [種類 | 細目 << 8 | 型 << 16 | (小数になり得る | 変数の型によらず NaN になり得る << 1) << 24, a, b, 番号]
    let mut consts: Vec<u32> = Vec::new();
    for (i, &e) in ir.ex.iter().enumerate() {
        let (op, sub, a, b) = match e {
            E::Const(v) => {
                let k = consts.len() as u32 / 14;
                two(&mut consts, v); two(&mut consts, to_num(v).to_bits()); two(&mut consts, cmp_num(v).to_bits());
                let s = if is_str(v) { to_string(v) } else { String::new() };
                let l = s.to_lowercase();
                let (inl, ascii) = (tag(v) == T_INL, l.is_ascii());
                let mask = if inl && ascii { l.bytes().enumerate().fold(0u64, |m, (i, c)| if c.is_ascii_alphabetic() { m | 0x20 << (i * 8) } else { m }) } else { 0 };
                two(&mut consts, mask);
                let fl = [to_bool(v), is_str(v), is_num(v), tag(v) == T_HEAP, l == "infinity" || l == "-infinity" || l == "nan", inl && ascii && !l.contains('k'), l == "true" || l == "false", tag(v) == T_HEAP && ascii && length(v) > 6, s.contains('.'), to_num(v).fract() != 0.0];
                let ink = crate::rt::fast::const_ink(v).unwrap_or((0, 0));
                let kind = ["color", "saturation", "brightness", "transparency"].iter().position(|&k| k == to_string(v)).unwrap_or(4) as u32;
                consts.extend([fl.iter().enumerate().fold(0, |n, (k, &b)| n | (b as u32) << k), length(v) as u32, l.len() as u32, ink.0, ink.1, kind]);
                (0, 0, k, 0)
            }
            E::Var(v) => (1, 0, v, 0), E::OfVar(v) => (2, 0, v, 0), E::Param(p) => (3, 0, p, 0),
            E::Bin(k, x, y) => (4, k as u32, x, y), E::Un(k, x) => (5, k as u32, x, 0),
            E::ListGet(l, x) => (6, 0, l, x), E::ListLen(l) => (7, 0, l, 0), E::ListHas(l, x) => (8, 0, l, x), E::ListFind(l, x) => (9, 0, l, x), E::ListText(l) => (10, 0, l, 0),
            E::Attr(k) => (11, k as u32, 0, 0), E::OfAttr(t, k) => (12, k as u32, t, 0),
            // 引数の数は呼ぶ相手から分かる
            E::Rt(r, (a, _)) => (13, 0, a, r as u32), E::Call(p, (a, _)) => (14, 0, a, p),
        };
        let f = owner[i];
        o.extend([op | sub << 8 | (codegen::ty(ir, f, i as u32) as u32) << 16 | (codegen::frac(ir, f, i as u32) as u32) << 24 | (ir.nan[i] as u32) << 25, a, b, an.canon[i]]);
    }
    for i in 0..ncanon { two(&mut o, an.deps[i]) }
    for i in 0..ncanon { o.push(an.has_param[i] as u32) }
    // 文: [種類 | 中断する << 8 | 印 << 9, a, b, c, d, e, 再利用の番号 + 1, 引数の並びの始まり]
    let mut lists: Vec<u32> = Vec::new();
    for (i, &s) in ir.st.iter().enumerate() {
        let (op, fl, r) = match s {
            S::Set(v, e) => (0, 0, [v, e, 0, 0, 0]), S::Add(l, e) => (1, 0, [l, e, 0, 0, 0]), S::Del(l, e) => (2, 0, [l, e, 0, 0, 0]), S::Clear(l) => (3, 0, [l, 0, 0, 0, 0]),
            S::Ins(l, i, e) => (4, 0, [l, i, e, 0, 0]), S::Rep(l, i, e) => (5, 0, [l, i, e, 0, 0]),
            S::If(c, x, y) => (6, 0, [c, x.a, x.n, y.a, y.n]), S::Repeat(c, x) => (7, 0, [c, x.a, x.n, 0, 0]), S::While(c, x, stuck) => (8, stuck as u32, [c, x.a, x.n, 0, 0]), S::ForEach(v, c, x) => (9, 0, [c, x.a, x.n, v, 0]),
            S::Call(p, (a, _)) => (10, 0, [p, a, 0, 0, 0]), S::Return(e) => (11, e.is_some() as u32, [e.unwrap_or(0), 0, 0, 0, 0]), S::StopAll => (12, 0, [0; 5]), S::DeleteClone => (13, 0, [0; 5]),
            S::Rt(r, (a, _)) => (14, 0, [r as u32, a, 0, 0, 0]), S::Wait(e) => (15, 0, [e, 0, 0, 0, 0]), S::WaitUntil(e) => (16, 0, [e, 0, 0, 0, 0]),
            S::Poll(r, (a, _)) => (17, 0, [r as u32, a, 0, 0, 0]), S::Promise(r, (a, _)) => (18, 0, [r as u32, a, 0, 0, 0]),
        };
        let m = plan.loops.get(&(i as u32));
        o.push(op | (an.sy[i] as u32) << 8 | fl << 9);
        o.extend(r);
        o.extend([m.map_or(0, |m| m.0 + 1), lists.len() as u32]);
        if let Some((_, p)) = m { lists.push(p.len() as u32); lists.extend(p) }
    }
    o.extend(&ir.args);
    o.extend(ir.hats.iter().map(|h| h.func));
    for h in preds { o.extend([h.func, h.pred.unwrap()]) }
    o.push(consts.len() as u32 / 14); o.extend(consts);
    o.push(lists.len() as u32); o.extend(lists);
    o.push(0x7474_7731);
    unsafe { TABLE = o }
}
