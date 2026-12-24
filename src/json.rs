//! ゼロコピーのJSONパーサ。全ノードを1本の配列に置く。
use crate::value::{num, string, V};
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub enum N {
    Null,
    Bool(bool),
    Num(f64),
    Str(u32, u32, bool), // 開始, 長さ, エスケープあり
    Arr(u32, u32),       // kids 内の範囲
    Obj(u32, u32),       // kids 内の範囲 (key, value の組)
}

pub struct Json<'a> { src: &'a [u8], nodes: Vec<N>, kids: Vec<u32> }

#[derive(Clone, Copy)]
pub struct J<'a> { d: &'a Json<'a>, i: u32 }

struct P<'a> { s: &'a [u8], p: usize, nodes: Vec<N>, kids: Vec<u32>, tmp: Vec<u32> }

impl P<'_> {
    #[inline(always)]
    fn ws(&mut self) { while self.p < self.s.len() && self.s[self.p] <= 32 { self.p += 1 } }
    #[inline(always)]
    fn add(&mut self, n: N) -> u32 { self.nodes.push(n); self.nodes.len() as u32 - 1 }
    fn str(&mut self) -> Option<u32> {
        self.p += 1;
        let a = self.p;
        let mut esc = false;
        loop {
            match *self.s.get(self.p)? {
                b'"' => break,
                b'\\' => { esc = true; self.p += 2 }
                _ => self.p += 1,
            }
        }
        self.p += 1;
        Some(self.add(N::Str(a as u32, (self.p - 1 - a) as u32, esc)))
    }
    fn val(&mut self) -> Option<u32> {
        self.ws();
        match *self.s.get(self.p)? {
            b'"' => self.str(),
            c @ (b'{' | b'[') => {
                self.p += 1;
                let base = self.tmp.len();
                let end = if c == b'{' { b'}' } else { b']' };
                self.ws();
                if *self.s.get(self.p)? == end { self.p += 1 } else {
                    loop {
                        if c == b'{' {
                            self.ws();
                            let k = self.str()?;
                            self.tmp.push(k);
                            self.ws();
                            self.p += 1;
                        }
                        let v = self.val()?;
                        self.tmp.push(v);
                        self.ws();
                        let e = *self.s.get(self.p)?;
                        self.p += 1;
                        if e == end { break }
                        if e != b',' { return None }
                    }
                }
                let at = self.kids.len() as u32;
                let n = (self.tmp.len() - base) as u32;
                self.kids.extend_from_slice(&self.tmp[base..]);
                self.tmp.truncate(base);
                Some(self.add(if c == b'{' { N::Obj(at, n) } else { N::Arr(at, n) }))
            }
            b't' => { self.p += 4; Some(self.add(N::Bool(true))) }
            b'f' => { self.p += 5; Some(self.add(N::Bool(false))) }
            b'n' => { self.p += 4; Some(self.add(N::Null)) }
            _ => {
                let a = self.p;
                while self.p < self.s.len() && matches!(self.s[self.p], b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E') { self.p += 1 }
                if a == self.p { return None }
                let n = crate::value::parse(crate::value::Chars::L(&self.s[a..self.p]));
                Some(self.add(N::Num(n)))
            }
        }
    }
}

pub fn parse(s: &[u8]) -> Option<Json<'_>> {
    let mut p = P { s, p: 0, nodes: Vec::with_capacity(s.len() / 8), kids: Vec::with_capacity(s.len() / 8), tmp: Vec::new() };
    p.val()?;
    Some(Json { src: s, nodes: p.nodes, kids: p.kids })
}

impl<'a> Json<'a> {
    pub fn root(&'a self) -> J<'a> { J { d: self, i: self.nodes.len() as u32 - 1 } }
    fn raw(&self, a: u32, n: u32) -> &'a [u8] { &self.src[a as usize..(a + n) as usize] }
}

impl<'a> J<'a> {
    #[inline(always)]
    pub fn n(&self) -> N { self.d.nodes[self.i as usize] }
    pub fn get(&self, k: &str) -> Option<J<'a>> {
        if let N::Obj(a, n) = self.n() {
            for i in 0..n / 2 {
                let key = self.d.kids[(a + i * 2) as usize];
                if let N::Str(p, l, false) = self.d.nodes[key as usize] {
                    if l as usize == k.len() && self.d.raw(p, l) == k.as_bytes() {
                        return Some(J { d: self.d, i: self.d.kids[(a + i * 2 + 1) as usize] });
                    }
                }
            }
        }
        None
    }
    pub fn len(&self) -> usize { match self.n() { N::Arr(_, n) => n as usize, N::Obj(_, n) => n as usize / 2, _ => 0 } }
    pub fn at(&self, i: usize) -> Option<J<'a>> {
        match self.n() {
            N::Arr(a, n) if i < n as usize => Some(J { d: self.d, i: self.d.kids[a as usize + i] }),
            _ => None,
        }
    }
    pub fn iter(self) -> impl Iterator<Item = J<'a>> { (0..if self.is_arr() { self.len() } else { 0 }).map(move |i| self.at(i).unwrap()) }
    pub fn entries(self) -> impl Iterator<Item = (Cow<'a, str>, J<'a>)> {
        let (a, n) = if let N::Obj(a, n) = self.n() { (a, n / 2) } else { (0, 0) };
        (0..n).map(move |i| {
            let g = |o| J { d: self.d, i: self.d.kids[(a + i * 2 + o) as usize] };
            (g(0).str(), g(1))
        })
    }
    pub fn is_arr(&self) -> bool { matches!(self.n(), N::Arr(..)) }
    pub fn is_null(&self) -> bool { matches!(self.n(), N::Null) }
    pub fn is_str(&self) -> bool { matches!(self.n(), N::Str(..)) }
    pub fn str(&self) -> Cow<'a, str> {
        match self.n() {
            N::Str(a, n, false) => String::from_utf8_lossy(self.d.raw(a, n)),
            N::Str(a, n, true) => Cow::Owned(String::from_utf16_lossy(&unescape(self.d.raw(a, n)))),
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
            N::Str(a, n, false) => {
                let s = self.d.raw(a, n);
                if s.is_ascii() { crate::value::latin(s) } else { string(&String::from_utf8_lossy(s)) }
            }
            N::Str(a, n, true) => crate::value::wide(&unescape(self.d.raw(a, n))),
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
