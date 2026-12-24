//! ゼロコピーのJSONパーサ。ノードは8バイトに詰め、子を親ごとに連続して1本の配列に置く。
use crate::value::{num, string, V};
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub enum N {
    Null,
    Bool(bool),
    Num(f64),
    Str(u32, u32, u8),   // 開始, 長さ, 中身の種類
    Arr(u32, u32),       // kids 内の範囲
    Obj(u32, u32),       // kids 内の範囲 (key, value の組)
    List(u32),           // "lists" の中身。値へ直接変換済み
}

/// 文字列の中身: ASCIIのみ / 非ASCIIあり / エスケープあり
const ASCII: u8 = 0;
const HI: u8 = 1;
const ESC: u8 = 2;

/// 詰めたノード: 上位3ビットが種類。文字列は 種類2 + 長さ27 + 開始32、配列等は 個数29 + 開始32
#[derive(Clone, Copy)]
struct P8(u64);
impl P8 {
    #[inline(always)]
    fn new(t: u64, n: u64, a: u32) -> P8 { P8(t << 61 | n << 32 | a as u64) }
}

pub struct Json<'a> { src: &'a [u8], root: P8, kids: Vec<P8>, nums: Vec<f64>, lists: Vec<std::cell::Cell<Vec<V>>> }

#[derive(Clone, Copy)]
pub struct J<'a> { d: &'a Json<'a>, v: P8 }

struct P<'a> { s: &'a [u8], p: usize, kids: Vec<P8>, nums: Vec<f64>, tmp: Vec<P8>, lists: Vec<std::cell::Cell<Vec<V>>>, in_lists: bool, depth: u32 }

/// 次の '"' か '\\' の位置。hi には途中に非ASCIIがあったかを足す
#[inline(always)]
fn scan(s: &[u8], mut p: usize, hi: &mut bool) -> Option<usize> {
    use std::arch::wasm32::*;
    while p + 16 <= s.len() {
        let v = unsafe { v128_load(s.as_ptr().add(p) as *const v128) };
        let m = u8x16_bitmask(v128_or(u8x16_eq(v, u8x16_splat(b'"')), u8x16_eq(v, u8x16_splat(b'\\')))) as u32;
        let h = u8x16_bitmask(v) as u32;
        if m != 0 { *hi |= h & (m - 1) & !m != 0; return Some(p + m.trailing_zeros() as usize) }
        *hi |= h != 0;
        p += 16;
    }
    loop { match *s.get(p)? { b'"' | b'\\' => return Some(p), c => { *hi |= c > 127; p += 1 } } }
}

impl P<'_> {
    /// リストの中身 [値, 値, ...] を値の列へ直接変換する
    fn values(&mut self) -> Option<P8> {
        self.p += 1;
        let mut out: Vec<V> = Vec::new();
        // 小分けに呼ぶ: 長いリストの途中でも最適化済みのコードへ切り替わるようにする
        if !self.some_values(&mut out)? {
            out.reserve_exact(self.count());
            while !self.some_values(&mut out)? {}
        }
        self.lists.push(std::cell::Cell::new(out));
        Some(P8::new(6, 0, self.lists.len() as u32 - 1))
    }
    /// 残りの要素数の見積もり (最初の ']' までのカンマの数)
    #[inline(never)]
    fn count(&self) -> usize {
        use std::arch::wasm32::*;
        let (mut p, mut n) = (self.p, 1);
        while p + 16 <= self.s.len() {
            let v = unsafe { v128_load(self.s.as_ptr().add(p) as *const v128) };
            n += u8x16_bitmask(u8x16_eq(v, u8x16_splat(b','))).count_ones() as usize;
            if v128_any_true(u8x16_eq(v, u8x16_splat(b']'))) { break }
            p += 16;
        }
        n
    }
    #[inline(never)]
    fn some_values(&mut self, out: &mut Vec<V>) -> Option<bool> {
        for _ in 0..2048 {
            self.ws();
            let c = *self.s.get(self.p)?;
            match c {
                b']' => { self.p += 1; return Some(true) }
                b',' => self.p += 1,
                b'"' => {
                    self.p += 1;
                    let a = self.p;
                    // 6文字以下のASCIIは8バイトまとめて読み、そのまま埋め込み文字列にする
                    if a + 8 <= self.s.len() {
                        const L: u64 = 0x0101_0101_0101_0101;
                        const H: u64 = L << 7;
                        let x = unsafe { (self.s.as_ptr().add(a) as *const u64).read_unaligned() };
                        let q = x ^ (L * b'"' as u64);
                        let n = (q.wrapping_sub(L) & !q & H).trailing_zeros() / 8;
                        if n <= 6 {
                            let y = x & ((1 << (n * 8)) - 1);
                            let b = y ^ (L * b'\\' as u64);
                            // エスケープ・非ASCII・0 (使う範囲のみ) が無いこと
                            if (y | (b.wrapping_sub(L) & !b) | (y.wrapping_sub(L) & ((1 << (n * 8)) - 1))) & H == 0 {
                                out.push(crate::value::EMPTY | y);
                                self.p = a + n as usize + 1;
                                continue;
                            }
                        }
                    }
                    let (mut esc, mut hi) = (false, false);
                    loop {
                        self.p = scan(self.s, self.p, &mut hi)?;
                        if self.s[self.p] == b'"' { break }
                        esc = true;
                        self.p += 2;
                    }
                    let s = self.s.get(a..self.p)?;
                    self.p += 1;
                    out.push(if esc { crate::value::wide(&unescape(s)) } else if hi { string(&String::from_utf8_lossy(s)) } else { crate::value::latin(s) });
                }
                b't' => { self.p += 4; out.push(crate::value::TRUE) }
                b'f' => { self.p += 5; out.push(crate::value::FALSE) }
                b'n' => { self.p += 4; out.push(string("null")) }
                b'0'..=b'9' | b'-' => { let n = self.number()?; out.push(num(n)) }
                _ => return None,
            }
        }
        Some(false)
    }
    #[inline(always)]
    fn number(&mut self) -> Option<f64> {
        let a = self.p;
        // 短い整数
        let mut n = 0u32;
        while let Some(d) = self.s.get(self.p).map(|c| c.wrapping_sub(b'0')).filter(|&d| d < 10) {
            if self.p - a == 9 { break }
            n = n * 10 + d as u32;
            self.p += 1;
        }
        let more = |c: Option<&u8>| matches!(c, Some(b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'));
        if self.p > a && !more(self.s.get(self.p)) { return Some(n as f64) }
        while more(self.s.get(self.p)) { self.p += 1 }
        if a == self.p { return None }
        Some(crate::value::parse(crate::value::Chars::L(&self.s[a..self.p])))
    }
    #[inline(always)]
    fn ws(&mut self) { while self.p < self.s.len() && self.s[self.p] <= 32 { self.p += 1 } }
    fn str(&mut self) -> Option<P8> {
        self.p += 1;
        let a = self.p;
        let (mut esc, mut hi) = (false, false);
        loop {
            self.p = scan(self.s, self.p, &mut hi)?;
            if self.s[self.p] == b'"' { break }
            esc = true;
            self.p += 2;
        }
        self.p += 1;
        let n = self.p - 1 - a;
        if n >= 1 << 27 { return None }
        Some(P8::new(3, (if esc { ESC } else { hi as u8 } as u64) << 27 | n as u64, a as u32))
    }
    fn val(&mut self) -> Option<P8> {
        self.ws();
        match *self.s.get(self.p)? {
            b'"' => self.str(),
            c @ (b'{' | b'[') => {
                if c == b'[' && self.in_lists && self.depth > 0 { return self.values() }
                self.p += 1;
                self.depth += (c == b'[') as u32;
                let base = self.tmp.len();
                let end = if c == b'{' { b'}' } else { b']' };
                self.ws();
                if *self.s.get(self.p)? == end { self.p += 1 } else {
                    loop {
                        let mut lists = false;
                        if c == b'{' {
                            self.ws();
                            let k = self.str()?;
                            self.tmp.push(k);
                            lists = !self.in_lists && k.0 >> 32 == (3 << 29 | 5) && self.s[k.0 as u32 as usize..].starts_with(b"lists");
                            self.ws();
                            self.p += 1;
                        }
                        if lists { self.in_lists = true; self.depth = 0 }
                        let v = self.val()?;
                        if lists { self.in_lists = false }
                        self.tmp.push(v);
                        self.ws();
                        let e = *self.s.get(self.p)?;
                        self.p += 1;
                        if e == end { break }
                        if e != b',' { return None }
                    }
                }
                self.depth = self.depth.wrapping_sub((c == b'[') as u32);
                let at = self.kids.len() as u32;
                let n = (self.tmp.len() - base) as u32;
                self.kids.extend_from_slice(&self.tmp[base..]);
                self.tmp.truncate(base);
                Some(P8::new(if c == b'{' { 5 } else { 4 }, n as u64, at))
            }
            b't' => { self.p += 4; Some(P8::new(1, 0, 1)) }
            b'f' => { self.p += 5; Some(P8::new(1, 0, 0)) }
            b'n' => { self.p += 4; Some(P8::new(0, 0, 0)) }
            _ => {
                let n = self.number()?;
                self.nums.push(n);
                Some(P8::new(2, 0, self.nums.len() as u32 - 1))
            }
        }
    }
}

pub fn parse(s: &[u8]) -> Option<Json<'_>> {
    let mut p = P { s, p: 0, kids: Vec::with_capacity((s.len() / 16).min(1 << 20)), nums: Vec::new(), tmp: Vec::new(), lists: Vec::new(), in_lists: false, depth: 0 };
    let root = p.val()?;
    Some(Json { src: s, root, kids: p.kids, nums: p.nums, lists: p.lists })
}

impl<'a> Json<'a> {
    pub fn root(&'a self) -> J<'a> { J { d: self, v: self.root } }
    fn raw(&self, a: u32, n: u32) -> &'a [u8] { &self.src[a as usize..(a + n) as usize] }
}

impl<'a> J<'a> {
    #[inline(always)]
    pub fn n(&self) -> N {
        let v = self.v.0;
        let (a, n) = (v as u32, (v >> 32) as u32 & 0x1FFF_FFFF);
        match v >> 61 {
            0 => N::Null,
            1 => N::Bool(a != 0),
            2 => N::Num(self.d.nums[a as usize]),
            3 => N::Str(a, n & 0x7FF_FFFF, (n >> 27) as u8),
            4 => N::Arr(a, n),
            5 => N::Obj(a, n),
            _ => N::List(a),
        }
    }
    pub fn get(&self, k: &str) -> Option<J<'a>> {
        if let N::Obj(a, n) = self.n() {
            let want = 3 << 29 | k.len() as u64;
            for e in self.d.kids[a as usize..(a + n) as usize].chunks_exact(2) {
                if e[0].0 >> 32 == want && self.d.raw(e[0].0 as u32, k.len() as u32) == k.as_bytes() { return Some(J { d: self.d, v: e[1] }) }
            }
        }
        None
    }
    pub fn len(&self) -> usize { match self.n() { N::Arr(_, n) => n as usize, N::Obj(_, n) => n as usize / 2, _ => 0 } }
    pub fn at(&self, i: usize) -> Option<J<'a>> {
        match self.n() {
            N::Arr(a, n) if i < n as usize => Some(J { d: self.d, v: self.d.kids[a as usize + i] }),
            _ => None,
        }
    }
    pub fn iter(self) -> impl Iterator<Item = J<'a>> { (0..if self.is_arr() { self.len() } else { 0 }).map(move |i| self.at(i).unwrap()) }
    pub fn entries(self) -> impl Iterator<Item = (Cow<'a, str>, J<'a>)> {
        let (a, n) = if let N::Obj(a, n) = self.n() { (a, n / 2) } else { (0, 0) };
        (0..n).map(move |i| {
            let g = |o| J { d: self.d, v: self.d.kids[(a + i * 2 + o) as usize] };
            (g(0).str(), g(1))
        })
    }
    /// 変換済みリストの所有権を取り出す
    pub fn take_list(&self) -> Vec<V> { if let N::List(i) = self.n() { self.d.lists[i as usize].take() } else { Vec::new() } }
    pub fn is_arr(&self) -> bool { matches!(self.n(), N::Arr(..)) }
    pub fn is_null(&self) -> bool { matches!(self.n(), N::Null) }
    pub fn is_str(&self) -> bool { matches!(self.n(), N::Str(..)) }
    pub fn str(&self) -> Cow<'a, str> {
        match self.n() {
            N::Str(a, n, ASCII) => Cow::Borrowed(unsafe { std::str::from_utf8_unchecked(self.d.raw(a, n)) }),
            N::Str(a, n, HI) => String::from_utf8_lossy(self.d.raw(a, n)),
            N::Str(a, n, _) => Cow::Owned(String::from_utf16_lossy(&unescape(self.d.raw(a, n)))),
            N::Num(n) => Cow::Owned(ryu_js::Buffer::new().format(n).to_string()),
            N::Bool(b) => Cow::Borrowed(if b { "true" } else { "false" }),
            _ => Cow::Borrowed(""),
        }
    }
    pub fn f64(&self) -> Option<f64> { if let N::Num(n) = self.n() { Some(n) } else { None } }
    pub fn bool(&self) -> bool { match self.n() { N::Bool(b) => b, N::Str(..) => self.str() == "true", _ => false } }
    /// Scratch の値へ
    pub fn value(&self) -> V {
        match self.n() {
            N::Num(n) => num(n),
            N::Bool(b) => crate::value::boolean(b),
            N::Str(a, n, ASCII) => crate::value::latin(self.d.raw(a, n)),
            N::Str(a, n, HI) => string(&String::from_utf8_lossy(self.d.raw(a, n))),
            N::Str(a, n, _) => crate::value::wide(&unescape(self.d.raw(a, n))),
            _ => string("null"),
        }
    }
}

fn unescape(s: &[u8]) -> Vec<u16> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] != b'\\' {
            let a = i;
            while i < s.len() && s[i] != b'\\' { i += 1 }
            out.extend(String::from_utf8_lossy(&s[a..i]).encode_utf16());
            continue;
        }
        i += 1;
        out.push(match s[i] {
            b'n' => 10, b't' => 9, b'r' => 13, b'b' => 8, b'f' => 12,
            b'u' => { i += 4; u16::from_str_radix(std::str::from_utf8(&s[i - 3..=i]).unwrap_or("0"), 16).unwrap_or(0) }
            c => c as u16,
        });
        i += 1;
    }
    out
}
