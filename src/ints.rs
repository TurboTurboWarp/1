//! 最内ループの整数化。
//! ループの入口で整数が入っていて、中でも整数しか代入されない変数を、ループの間だけ i64 で持つ。JS と結果が違い得る計算 (-0 になる積、2^53 を超える値など) は
//! 区間で調べて避ける。各周回の先頭で全ての変数が決めた範囲にあることを確かめ、外れたら小数のままの版のループへ途中から移る。
use super::*;

const I64: u8 = 0x7E;
const EXACT: i64 = 1 << 53;
type Iv = (i64, i64);

/// 整数で持っている変数: (変数, ローカル, 今の区間, ループの中で書くか)
#[derive(Clone)]
pub struct IntVar { var: u32, pub local: u32, now: Iv, wr: bool, /// 周回の先頭での下限
    lo: i64 }
#[derive(Clone, Default)]
pub struct IntMode { pub vars: Vec<IntVar> }

mod l { pub const EQZ: u8 = 0x50; pub const EQ: u8 = 0x51; pub const NE: u8 = 0x52; pub const LT: u8 = 0x53; pub const GT_U: u8 = 0x56; pub const ADD: u8 = 0x7C; pub const SUB: u8 = 0x7D; pub const MUL: u8 = 0x7E; pub const DIV_U: u8 = 0x80; pub const REM_U: u8 = 0x82; pub const OR: u8 = 0x84; }

fn const_int(v: V) -> Option<i64> {
    if !is_num(v) { return None }
    let n = f(v);
    if n.fract() == 0.0 && n.abs() < 1e15 && !(n == 0.0 && n.is_sign_negative()) { Some(n as i64) } else { None }
}
fn hull(a: Iv, b: Iv) -> Iv { (a.0.min(b.0), a.1.max(b.1)) }

impl G<'_, '_> {
    pub(super) fn lc(&mut self, n: i64) { self.op(0x42); sleb(&mut self.c, n) }
    fn ll(&mut self) -> u32 { if let Some(l) = self.free_l.pop() { return l } self.locals.push(I64); self.base + self.locals.len() as u32 - 1 }
    pub(super) fn int_of(&self, v: u32) -> Option<usize> { self.im.vars.iter().position(|x| x.var == v) }
    pub(super) fn int_on(&self) -> bool { !self.im.vars.is_empty() }

    /// 式の値が必ず正確な整数 (-0 を除く) なら、その区間
    pub(super) fn iv(&self, e: Eid) -> Option<Iv> {
        if self.im.vars.is_empty() { return None }
        let r = match self.ex(e) {
            E::Const(v) => { let n = const_int(v)?; (n, n) }
            E::Var(v) => self.im.vars[self.int_of(v)?].now,
            E::ListLen(_) => (0, u32::MAX as i64),
            E::Bin(Bin::Add, x, y) => { let (a, b) = (self.iv(x)?, self.iv(y)?); (a.0 + b.0, a.1 + b.1) }
            E::Bin(Bin::Sub, x, y) => { let (a, b) = (self.iv(x)?, self.iv(y)?); (a.0 - b.1, a.1 - b.0) }
            E::Bin(Bin::Mul, x, y) => {
                let (a, b) = (self.iv(x)?, self.iv(y)?);
                // 0 × 負 は -0
                let zero = |a: Iv| a.0 <= 0 && a.1 >= 0;
                if zero(a) && b.0 < 0 || zero(b) && a.0 < 0 { return None }
                let p = [a.0 as i128 * b.0 as i128, a.0 as i128 * b.1 as i128, a.1 as i128 * b.0 as i128, a.1 as i128 * b.1 as i128];
                let (lo, hi) = (*p.iter().min()?, *p.iter().max()?);
                if lo <= -(EXACT as i128) || hi >= EXACT as i128 { return None }
                (lo as i64, hi as i64)
            }
            E::Bin(Bin::Mod, x, y) => { let (a, b) = (self.iv(x)?, self.iv(y)?); if a.0 < 0 || b.0 < 1 { return None } (0, a.1.min(b.1 - 1)) }
            E::Un(u @ (Un::Floor | Un::Round | Un::Ceil), x) => match self.quotient(x) {
                // 整数 ÷ 正の定数。x < 2^52 なら、丸めた商の切り捨て・四捨五入は正確な商のものと同じ
                Some((n, c)) if u != Un::Ceil => { let a = self.iv(n)?; if a.0 < 0 || a.1 >= EXACT / 4 || c >= 1 << 31 { return None } (0, a.1 / c + 1) }
                _ => self.iv(x)?,
            },
            E::Un(Un::Abs, x) => { let a = self.iv(x)?; (0, a.0.abs().max(a.1.abs())) }
            _ => return None,
        };
        if r.0 <= -EXACT || r.1 >= EXACT { None } else { Some(r) }
    }
    fn quotient(&self, e: Eid) -> Option<(Eid, i64)> {
        if let E::Bin(Bin::Div, x, y) = self.ex(e) { if let E::Const(c) = self.ex(y) { return const_int(c).filter(|&c| c >= 1).map(|c| (x, c)) } }
        None
    }
    /// iv(e) が Some の式を i64 で計算する
    pub(super) fn ie(&mut self, e: Eid) {
        match self.ex(e) {
            E::Const(v) => { let n = const_int(v).unwrap(); self.lc(n) }
            E::Var(v) => { let i = self.int_of(v).unwrap(); let l = self.im.vars[i].local; self.get(l) }
            E::ListLen(l) => { self.list_len(l); self.op(0xAD) }
            E::Bin(b, x, y) => { self.ie(x); self.ie(y); self.op(match b { Bin::Add => l::ADD, Bin::Sub => l::SUB, Bin::Mul => l::MUL, _ => l::REM_U }) }
            E::Un(Un::Abs, x) => {
                let t = self.ll();
                self.ie(x); self.set(t);
                self.lc(0); self.get(t); self.op(l::SUB); self.get(t); self.get(t); self.lc(0); self.op(l::LT); self.op(o::SELECT);
                self.free_l.push(t);
            }
            E::Un(u, x) => match self.quotient(x) {
                Some((n, c)) => {
                    self.ie(n);
                    if u == Un::Round { self.lc(2); self.op(l::MUL); self.lc(c); self.op(l::ADD); self.lc(2 * c) } else { self.lc(c) }
                    self.op(l::DIV_U)
                }
                None => self.ie(x),
            },
            _ => unreachable!(),
        }
    }
    /// 添字に使う整数。i32 に収まる区間なら、そのまま切り詰めてよい
    pub(super) fn index_int(&self, e: Eid) -> bool { matches!(self.iv(e), Some(r) if r.0 > -(1 << 31) && r.1 < 1 << 32) && !matches!(self.ex(e), E::Const(_)) }
    pub(super) fn to_f(&mut self) { self.op(0xB9) }

    /// 整数で比べられるなら比べる
    pub(super) fn cmp_int(&mut self, b: Bin, x: Eid, y: Eid) -> bool {
        if !self.int_on() || self.iv(x).is_none() || self.iv(y).is_none() { return false }
        self.ie(x);
        if b == Bin::Eq && matches!(self.ex(y), E::Const(v) if const_int(v) == Some(0)) { self.op(l::EQZ); return true }
        self.ie(y); self.op(if b == Bin::Eq { l::EQ } else { l::LT });
        true
    }
    /// 整数で持っている変数への代入
    pub(super) fn int_set(&mut self, v: u32, e: Eid) -> bool {
        let Some(i) = self.int_of(v) else { return false };
        let r = self.iv(e).unwrap();
        self.ie(e);
        let l = self.im.vars[i].local;
        self.set(l);
        self.im.vars[i].now = r;
        self.kill(bit(v));
        true
    }
    pub(super) fn int_join(&mut self, other: &IntMode) { for (a, b) in self.im.vars.iter_mut().zip(&other.vars) { a.now = hull(a.now, b.now) } }

    // ---- 整数にする変数を選ぶ ----

    /// 文を順に追い、区間と損得を数える。整数で持てない変数が見つかったら Err(その変数)
    fn int_walk(&mut self, b: Block, score: &mut i32) -> Result<(), u32> {
        for i in b.a..b.a + b.n {
            let s = self.ir.st[i as usize];
            match s {
                S::Set(v, e) => match self.int_of(v) {
                    Some(k) => {
                        let Some(r) = self.iv(e) else { return Err(v) };
                        self.gain(e, true, score);
                        self.im.vars[k].now = r;
                    }
                    None => self.gain(e, false, score),
                },
                S::If(c, x, y) => {
                    self.gain(c, false, score);
                    let old = self.im.clone();
                    self.int_walk(x, score)?;
                    let a = std::mem::replace(&mut self.im, old);
                    self.int_walk(y, score)?;
                    self.int_join(&a);
                }
                _ => { let mut v = Vec::new(); stmt_exprs(self.ir, s, &mut |e| v.push(e)); for e in v { self.gain(e, false, score) } if let S::Rep(_, i, _) = s { if self.index_int(i) { *score += 3 } } }
            }
        }
        Ok(())
    }
    /// 整数にしたときの得 (おおよそのサイクル数)。want: 整数のまま使われるか
    fn gain(&self, e: Eid, want: bool, score: &mut i32) {
        let int = self.iv(e).is_some();
        if int && !want && !matches!(self.ex(e), E::Const(_)) { *score -= 3 }
        match self.ex(e) {
            E::Bin(Bin::Eq | Bin::Lt, x, y) => { let k = self.iv(x).is_some() && self.iv(y).is_some(); self.gain(x, k, score); self.gain(y, k, score) }
            E::Bin(b, x, y) if int => { *score += match b { Bin::Mod => 8, Bin::Mul => 0, _ => 2 }; self.gain(x, true, score); self.gain(y, true, score) }
            E::Un(_, x) if int => match self.quotient(x) { Some((n, _)) => { *score += 4; self.gain(n, true, score) } None => { *score += 2; self.gain(x, true, score) } },
            E::ListGet(_, i) => { let k = self.index_int(i); if k { *score += 3 } self.gain(i, k, score) }
            _ => { let mut v = Vec::new(); each_child(self.ir, e, &mut |c| v.push(c)); for c in v { self.gain(c, false, score) } }
        }
    }
    /// 中に別のループ・呼び出し・途中で抜ける文がなく、小さいか
    fn int_ok(&self, b: Block, size: &mut u32) -> bool {
        (b.a..b.a + b.n).all(|i| {
            let s = self.ir.st[i as usize];
            *size += 1;
            let mut ok = true;
            let mut st = Vec::new();
            stmt_exprs(self.ir, s, &mut |e| st.push(e));
            while let Some(e) = st.pop() { *size += 1; ok &= !matches!(self.ex(e), E::Call(..)) && !matches!(self.ex(e), E::Rt(r, _) if reads_all(r)); each_child(self.ir, e, &mut |c| st.push(c)) }
            ok && *size < 200 && match s {
                S::Set(..) | S::Add(..) | S::Del(..) | S::Clear(_) | S::Ins(..) | S::Rep(..) => true,
                S::If(_, x, y) => self.int_ok(x, size) && self.int_ok(y, size),
                S::Rt(r, _) => !reads_all(r),
                _ => false,
            }
        })
    }
    /// ループで整数にする変数と範囲 (幅のビット数)。得にならなければ None。each: for each が書く変数
    pub(super) fn int_plan(&mut self, b: Block, c: Option<Eid>, each: Option<u32>) -> Option<(IntMode, u32)> {
        let mut size = 0;
        if self.int_on() || self.nocache > 0 || !self.int_ok(b, &mut size) || size > self.idup { return None }
        let mask_of = |g: &Self, v: u32| { let mut w = false; let mut st = vec![b]; while let Some(b) = st.pop() { for i in b.a..b.a + b.n { let s = g.ir.st[i as usize]; if let S::Set(x, _) = s { w |= x == v } st.extend(stmt_blocks(s).iter().filter(|b| b.n > 0)) } } w };
        let cand: Vec<IntVar> = self.prom.iter().filter(|p| { let x = &self.ir.vars[p.var as usize]; !x.list && !x.cloud })
            .map(|p| IntVar { var: p.var, local: 0, now: (0, 0), wr: Some(p.var) == each || mask_of(self, p.var), lo: 0 }).collect();
        if cand.is_empty() { return None }
        let mut best: Option<(IntMode, u32, i32)> = None;
        // 割る数に使う変数は 0 を除く
        let mut div = Vec::new();
        let mut st: Vec<Eid> = c.into_iter().collect();
        let mut bs = vec![b];
        while let Some(b) = bs.pop() { for i in b.a..b.a + b.n { let s = self.ir.st[i as usize]; stmt_exprs(self.ir, s, &mut |e| st.push(e)); bs.extend(stmt_blocks(s).iter().filter(|b| b.n > 0)) } }
        while let Some(e) = st.pop() { if let E::Bin(Bin::Mod, _, y) = self.ex(e) { if let E::Var(v) = self.ex(y) { div.push(v) } } each_child(self.ir, e, &mut |c| st.push(c)) }
        // 負も許す範囲、0以上だけ、小さめの順に試す
        for (lo, bits) in [(-(1i64 << 31), 32), (0, 31), (0, 26)] {
            let mut vars = cand.clone();
            let mut score = 0;
            loop {
                for v in &mut vars { v.lo = if div.contains(&v.var) { lo.max(1) } else { lo }; v.now = (v.lo, v.lo + (1 << bits) - 1); if Some(v.var) == each { v.now = (1, 1 << 31) } }
                self.im = IntMode { vars: vars.clone() };
                score = 0;
                if vars.is_empty() { break }
                if let Some(c) = c { self.gain(c, false, &mut score) }
                match self.int_walk(b, &mut score) { Ok(()) => break, Err(v) => vars.retain(|x| x.var != v) }
            }
            // 使われないものは持ち込まない
            vars.retain(|x| self.uses(b, c, x.var));
            if vars.iter().any(|x| x.wr) || score > 6 { if score > 0 && best.as_ref().map_or(true, |b| score > b.2) { best = Some((IntMode { vars }, bits, score)) } }
        }
        self.im = IntMode::default();
        let (mut m, bits, _) = best?;
        for v in &mut m.vars { v.now = (v.lo, v.lo + (1 << bits) - 1); if Some(v.var) == each { v.now = (1, 1 << 31) } v.local = self.ll() }
        self.idup -= size;
        Some((m, bits))
    }
    fn uses(&self, b: Block, c: Option<Eid>, v: u32) -> bool {
        let mut st: Vec<Eid> = c.into_iter().collect();
        let mut bs = vec![b];
        while let Some(b) = bs.pop() { for i in b.a..b.a + b.n { let s = self.ir.st[i as usize]; if matches!(s, S::Set(x, _) if x == v) { return true } stmt_exprs(self.ir, s, &mut |e| st.push(e)); bs.extend(stmt_blocks(s).iter().filter(|b| b.n > 0)) } }
        while let Some(e) = st.pop() { if matches!(self.ex(e), E::Var(x) if x == v) { return true } each_child(self.ir, e, &mut |c| st.push(c)) }
        false
    }
    /// 整数版のループを出す。直前に開いた $done, $slow のブロックの中で呼ぶ。
    /// head: 周回を続けるか (0なら終わり) を積む。tail: 周回の終わりの処理。どちらも Some のものだけ呼ぶ
    /// each: for each の (変数, 数え終えた回数のローカル f64, 回数の式)
    pub(super) fn int_loop(&mut self, (m, bits): (IntMode, u32), b: Block, c: Option<Eid>, count: Option<u32>, each: Option<(u32, u32, Eid)>, base: &[Av]) {
        let own = each.map(|x| x.0);
        for v in &m.vars {
            if Some(v.var) == own { continue }
            let p = self.prom_of(v.var).unwrap();
            let f = self.prom[p].local;
            // 整数でない・大きすぎる・-0・数値でない (NaN の仲間) なら小数版へ
            self.get(f); self.op(0xFC); self.op(6); self.tee(v.local); self.to_f(); self.op(o::I64_BITS); self.get(f); self.op(o::I64_BITS); self.op(l::NE); self.u(o::BR_IF, 0);
            if !v.wr { self.get(v.local); self.lc(v.lo); self.op(l::SUB); self.lc((1 << bits) - 1); self.op(l::GT_U); self.u(o::BR_IF, 0) }
        }
        let k = each.map(|x| { let k = self.ll(); self.get(x.1); self.op(0xFC); self.op(6); self.set(k); k });
        // 回数の決まったループで、一定の幅で進む変数の添字が最後まで範囲内なら、検査の無い版を回す
        if let Some(n) = count {
            self.im = m.clone();
            let (steps, sure) = self.sure_ranges(b);
            let size = self.block_size(b);
            if !sure.is_empty() && size <= self.idup {
                self.idup -= size;
                self.open(o::BLOCK, VOID);
                self.get(n); self.lc(32); self.op(0x88); self.op(l::EQZ); self.op(o::I_EQZ); self.u(o::BR_IF, 0);
                let mut lasts = Vec::new();
                for v in m.vars.iter().filter(|v| sure.iter().any(|s| s.1 == v.var) || steps.iter().any(|s| s.0 == v.var)) {
                    // 始めの値と、最後の周の値
                    let step = steps.iter().find(|s| s.0 == v.var).map_or(0, |s| s.1);
                    let last = self.ll();
                    self.get(v.local); self.lc(32); self.op(0x88); self.op(l::EQZ); self.op(o::I_EQZ); self.u(o::BR_IF, 0);
                    self.get(v.local); self.get(n); self.lc(-1); self.op(l::ADD); self.lc(step); self.op(l::MUL); self.op(l::ADD); self.tee(last);
                    self.lc(v.lo + (1 << bits)); self.op(l::LT); self.op(o::I_EQZ); self.u(o::BR_IF, 0);
                    self.get(v.local); self.lc(v.lo); self.op(l::LT); self.u(o::BR_IF, 0);
                    lasts.push((v.var, v.local, last));
                }
                let mut list = Vec::new();
                for &(l, v, key, lo, hi) in &sure {
                    let &(_, first, last) = lasts.iter().find(|x| x.0 == v).unwrap();
                    self.get(first); self.lc(1 - lo); self.op(l::LT); self.u(o::BR_IF, 0);
                    self.list_len(l); self.op(0xAD); self.get(last); self.lc(hi); self.op(l::ADD); self.op(l::LT); self.u(o::BR_IF, 0);
                    // 1番目の要素の手前
                    let at = match list.iter().find(|x: &&(u32, u32, u32)| x.0 == l) { Some(x) => x.2, None => { let at = self.li(); self.list_ptr(l); self.ic(-8); self.op(o::I_ADD); self.set(at); at } };
                    list.push((l, key, at));
                }
                self.sure = list;
                self.int_body(&m, bits, b, c, count, each, k, &steps, 1);
                for x in lasts { self.free_l.push(x.2) }
                let mut free: Vec<u32> = std::mem::take(&mut self.sure).iter().map(|x| x.2).collect();
                free.sort_unstable(); free.dedup();
                for x in free { self.deferred.push((x, true)) }
                self.end();
                self.again(base);
            }
        }
        self.int_body(&m, bits, b, c, count, each, k, &[], 0);
        if let Some(k) = k { self.free_l.push(k) }
        for v in &m.vars { self.free_l.push(v.local) }
    }
    /// 必ず範囲内になると入口で確かめられる添字を集める: ([(毎周一定の幅だけ進む変数, 幅)], [(リスト, 変数, 変数の番号, 足す数の最小, 最大)])
    fn sure_ranges(&self, b: Block) -> (Vec<(u32, i64)>, Vec<(u32, u32, u32, i64, i64)>) {
        // 一番外の並びで1度だけ、定数を足す変数
        let mut steps: Vec<(u32, i64, u32)> = Vec::new();
        for i in b.a..b.a + b.n {
            let S::Set(v, e) = self.ir.st[i as usize] else { continue };
            let E::Bin(Bin::Add, x, y) = self.ex(e) else { continue };
            let k = match (self.ex(x), self.ex(y)) { (E::Var(a), E::Const(c)) | (E::Const(c), E::Var(a)) if a == v => const_int(c), _ => None };
            if let Some(k) = k { if k >= 1 && k < 1 << 20 && self.int_of(v).is_some() && self.writes(b, v) == 1 { steps.push((v, k, i)) } }
        }
        let mut out: Vec<(u32, u32, u32, i64, i64)> = Vec::new();
        for i in b.a..b.a + b.n {
            let mut hits = Vec::new();
            self.indexes(Block { a: i, n: 1 }, &mut hits);
            for (l, e) in hits {
                let Some((key, x, k)) = self.index_key(e) else { continue };
                let E::Var(v) = self.ex(x) else { continue };
                if self.prom_of(l).is_none() || self.int_of(v).is_none() { continue }
                let k = match steps.iter().find(|s| s.0 == v) { Some(s) => k as i64 + if i > s.2 { s.1 } else { 0 }, None if self.writes(b, v) == 0 => k as i64, None => continue };
                match out.iter_mut().find(|r| r.0 == l && r.1 == v) { Some(r) => { r.3 = r.3.min(k); r.4 = r.4.max(k) } None => out.push((l, v, key, k, k)) }
            }
        }
        if !out.iter().any(|r| steps.iter().any(|s| s.0 == r.1)) { out.clear() }
        (steps.into_iter().map(|s| (s.0, s.1)).collect(), out)
    }
    fn writes(&self, b: Block, v: u32) -> u32 {
        (b.a..b.a + b.n).map(|i| { let s = self.ir.st[i as usize]; matches!(s, S::Set(x, _) if x == v) as u32 + stmt_blocks(s).iter().map(|&c| if c.n > 0 { self.writes(c, v) } else { 0 }).sum::<u32>() }).sum()
    }
    /// 読み書きするリストと添字
    fn indexes(&self, b: Block, out: &mut Vec<(u32, Eid)>) {
        for i in b.a..b.a + b.n {
            let s = self.ir.st[i as usize];
            let mut st = Vec::new();
            stmt_exprs(self.ir, s, &mut |e| st.push(e));
            while let Some(e) = st.pop() { if let E::ListGet(l, i) = self.ex(e) { out.push((l, i)) } each_child(self.ir, e, &mut |c| st.push(c)) }
            if let S::Rep(l, i, _) = s { out.push((l, i)) }
            for c in stmt_blocks(s) { if c.n > 0 { self.indexes(c, out) } }
        }
    }
    /// 整数版のループ1つ。extra: $slow までの間に余分に開いているブロックの数。steps: 範囲を入口で確かめた変数
    fn int_body(&mut self, m: &IntMode, bits: u32, b: Block, c: Option<Eid>, count: Option<u32>, each: Option<(u32, u32, Eid)>, k: Option<u32>, steps: &[(u32, i64)], extra: u32) {
        let own = each.map(|x| x.0);
        self.im = m.clone();
        self.open(o::BLOCK, VOID); // $exit
        self.open(o::BLOCK, VOID); // $spill
        self.open(o::LOOP, VOID);
        let w: Vec<(u32, i64)> = m.vars.iter().filter(|v| v.wr && Some(v.var) != own && !steps.iter().any(|s| s.0 == v.var)).map(|v| (v.local, v.lo)).chain(k.map(|k| (k, 0))).collect();
        for (i, &(v, lo)) in w.iter().enumerate() { self.get(v); if lo != 0 { self.lc(-lo); self.op(l::ADD) } if i > 0 { self.op(l::OR) } }
        if !w.is_empty() { self.lc(bits as i64); self.op(0x88); self.op(l::EQZ); self.op(o::I_EQZ); self.u(o::BR_IF, 1) }
        if let Some(c) = c { if !matches!(self.ex(c), E::Const(v) if to_bool(v)) { self.bool(c); self.op(o::I_EQZ); self.u(o::BR_IF, 2) } }
        if let (Some((v, n, e)), Some(k)) = (each, k) {
            if self.iv(e).is_some() { self.get(k); self.ie(e); self.op(l::LT) } else { self.get(k); self.to_f(); self.num(e); self.op(o::F_LT) }
            self.op(o::I_EQZ); self.u(o::BR_IF, 2);
            // 整数にする得がなかった変数なら小数のまま書く
            let own = self.int_of(v).map(|i| self.im.vars[i].local);
            if own.is_none() { self.get(k); self.to_f(); self.set(n); self.inc_foreach(v, n) }
            self.get(k); self.lc(1); self.op(l::ADD); self.set(k);
            if let Some(l) = own { self.get(k); self.set(l); self.kill(bit(v)) }
        }
        self.body(b);
        self.backedge(b, c);
        match count { Some(n) => { self.get(n); self.lc(-1); self.op(l::ADD); self.tee(n); self.op(l::EQZ); self.op(o::I_EQZ); self.u(o::BR_IF, 0); self.u(o::BR, 2) } None => self.u(o::BR, 0) }
        self.end();
        self.end();
        self.im = IntMode::default();
        // for each の変数は、1周もしなければ元の値のまま
        let back = |g: &mut Self| { if let (Some(x), Some(k)) = (each, k) { g.get(k); g.to_f(); g.set(x.1) } for v in m.vars.iter().filter(|v| v.wr) { let p = g.prom_of(v.var).unwrap(); let (f, t) = (g.prom[p].local, g.prom[p].through); let one = Some(v.var) == own; g.get(v.local); g.to_f(); if one { g.get(f); g.get(k.unwrap()); g.lc(0); g.op(l::NE); g.op(o::SELECT) } g.set(f); if t { let a = g.addr(v.var); g.get(f); g.fstore(a) } } };
        back(self);
        self.u(o::BR, 1 + extra);
        self.end();
        back(self);
        self.u(o::BR, 1 + extra);
    }
}
