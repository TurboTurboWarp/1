//! リスト。生成コードは {ptr,len} を直接読む。
use crate::value::*;
use std::alloc::{alloc, dealloc, Layout};

#[repr(C)]
pub struct List {
    pub ptr: u32,
    pub len: u32,
    pub cap: u32,  // ptr から数えた容量
    pub base: u32, // 確保した領域の先頭 (先頭削除で ptr が進む)
}

fn lay(n: usize) -> Layout { unsafe { Layout::from_size_align_unchecked(n * 8, 8) } }

/// p から n 個を1つ後ろへずらす。memory.copy は呼び出しが重いので、少なければ自分で動かす
unsafe fn up(p: *mut V, n: usize) {
    use std::arch::wasm32::*;
    if n > 48 { return std::ptr::copy(p, p.add(1), n) }
    let mut i = n;
    while i >= 2 { i -= 2; let x = v128_load(p.add(i) as *const v128); v128_store(p.add(i + 1) as *mut v128, x) }
    if i > 0 { *p.add(1) = *p }
}
/// p から n 個を1つ前へずらす
unsafe fn down(p: *mut V, n: usize) {
    use std::arch::wasm32::*;
    if n > 48 { return std::ptr::copy(p, p.sub(1), n) }
    let mut i = 0;
    while i + 2 <= n { let x = v128_load(p.add(i) as *const v128); v128_store(p.add(i).sub(1) as *mut v128, x); i += 2 }
    if i < n { *p.add(i).sub(1) = *p.add(i) }
}

impl List {
    pub const EMPTY: List = List { ptr: 8, len: 0, cap: 0, base: 8 };
    pub fn from_vec(v: Vec<V>) -> List {
        if v.capacity() == 0 { return List::EMPTY }
        let mut v = std::mem::ManuallyDrop::new(v);
        let p = v.as_mut_ptr() as u32;
        List { ptr: p, len: v.len() as u32, cap: v.capacity() as u32, base: p }
    }
    #[inline(always)]
    pub fn items(&self) -> &[V] { unsafe { std::slice::from_raw_parts(self.ptr as *const V, self.len as usize) } }
    #[inline(always)]
    pub fn items_mut(&mut self) -> &mut [V] { unsafe { std::slice::from_raw_parts_mut(self.ptr as *mut V, self.len as usize) } }
    fn total(&self) -> usize { self.cap as usize + (self.ptr - self.base) as usize / 8 }
    pub fn free(&mut self) {
        let t = self.total();
        if t > 0 { unsafe { dealloc(self.base as *mut u8, lay(t)) } }
        *self = List::EMPTY;
    }
    #[cold]
    pub fn reserve(&mut self, need: usize) {
        if self.cap as usize >= need { return }
        let slack = (self.ptr - self.base) as usize / 8;
        let total = self.total();
        unsafe {
            if total >= need && slack * 2 >= total {
                std::ptr::copy(self.ptr as *const V, self.base as *mut V, self.len as usize);
                self.ptr = self.base;
                self.cap = total as u32;
                return;
            }
            let cap = need.max(self.len as usize * 2).max(16);
            let p = alloc(lay(cap)) as u32;
            if p == 0 { std::process::abort() }
            std::ptr::copy_nonoverlapping(self.ptr as *const V, p as *mut V, self.len as usize);
            if total > 0 { dealloc(self.base as *mut u8, lay(total)) }
            self.ptr = p; self.base = p; self.cap = cap as u32;
        }
    }
    #[inline]
    pub fn push(&mut self, v: V) {
        if self.len == self.cap { self.reserve(self.len as usize + 1) }
        unsafe { *((self.ptr as *mut V).add(self.len as usize)) = v }
        self.len += 1;
    }
    /// 前後のうち、短い側をずらす
    pub fn insert(&mut self, i: usize, v: V) {
        let n = self.len as usize;
        if i <= n / 2 && (self.ptr > self.base || n >= 32 && self.front_room()) {
            self.ptr -= 8; self.cap += 1; self.len += 1;
            unsafe { down((self.ptr as *mut V).add(1), i) }
        } else {
            self.push(v);
            unsafe { up((self.ptr as *mut V).add(i), n - i) }
        }
        unsafe { *(self.ptr as *mut V).add(i) = v }
    }
    pub fn remove(&mut self, i: usize) {
        let n = self.len as usize;
        if i <= n / 2 {
            unsafe { up(self.ptr as *mut V, i) }
            self.ptr += 8; self.cap -= 1; self.len -= 1;
            if self.len == 0 { self.cap += (self.ptr - self.base) / 8; self.ptr = self.base }
            return;
        }
        unsafe { down((self.ptr as *mut V).add(i + 1), n - i - 1) }
        self.len -= 1;
    }
    /// 先頭の側に空きを作る。前の方への挿入が続くとき、毎回全体をずらさずに済む
    #[cold]
    fn front_room(&mut self) -> bool {
        let n = self.len as usize;
        let room = n / 2;
        let cap = room + n + n / 4;
        unsafe {
            let p = alloc(lay(cap)) as u32;
            if p == 0 { return false }
            std::ptr::copy_nonoverlapping(self.ptr as *const V, (p as *mut V).add(room), n);
            let t = self.total();
            if t > 0 { dealloc(self.base as *mut u8, lay(t)) }
            self.base = p; self.ptr = p + room as u32 * 8; self.cap = (cap - room) as u32;
        }
        true
    }
    /// listIndex: 0 始まりの添字
    pub fn index(&self, i: V, len: u32) -> Option<usize> {
        if i == EMPTY { return None }
        if is_str(i) && !(tag(i) == T_INL && (i as u8).wrapping_sub(b'0') < 10) {
            let mut t = Tmp::new();
            match view(i, &mut t) {
                Chars::L(b"last") => return if len > 0 { Some(len as usize - 1) } else { None },
                Chars::L(b"random") | Chars::L(b"any") => {
                    crate::memo::taint();
                    return if len > 0 { Some((crate::rt::random() * len as f64) as usize) } else { None }
                }
                _ => {}
            }
        }
        let n = crate::math::to_i32(to_num(i));
        if n < 1 || n as u32 > len { None } else { Some(n as usize - 1) }
    }
    pub fn find(&self, item: V) -> i32 {
        let s = self.items();
        use std::arch::wasm32::*;
        let r = match needle(item) {
            Needle::Num(n) => {
                let k = f64x2_splat(n);
                let p = s.as_ptr() as *const v128;
                let mut i = 0;
                loop {
                    if i + 4 > s.len() { break s[i..].iter().position(|&v| cmp_num(v) == n).map(|j| i + j) }
                    // 等しいか、数値でない (要変換) ものが無ければ4件まとめて飛ばす
                    let (a, b) = unsafe { (v128_load(p.add(i / 2)), v128_load(p.add(i / 2 + 1))) };
                    let m = v128_or(v128_or(f64x2_eq(a, k), f64x2_ne(a, a)), v128_or(f64x2_eq(b, k), f64x2_ne(b, b)));
                    if v128_any_true(m) { if let Some(j) = s[i..i + 4].iter().position(|&v| cmp_num(v) == n) { break Some(i + j) } }
                    i += 4;
                }
            }
            Needle::Inl(k) => {
                // 大文字小文字のビットを無視した比較で候補を絞る
                let (kv, mask) = (u64x2_splat(k), u64x2_splat(!0x2020_2020_2020));
                let p = s.as_ptr() as *const v128;
                let mut i = 0;
                loop {
                    if i + 4 > s.len() { break s[i..].iter().position(|&v| tag(v) == T_INL && lower_inl(v) == k).map(|j| i + j) }
                    let (a, b) = unsafe { (v128_load(p.add(i / 2)), v128_load(p.add(i / 2 + 1))) };
                    let z = u64x2_splat(0);
                    let m = v128_or(i64x2_eq(v128_and(v128_xor(a, kv), mask), z), i64x2_eq(v128_and(v128_xor(b, kv), mask), z));
                    if v128_any_true(m) { if let Some(j) = s[i..i + 4].iter().position(|&v| tag(v) == T_INL && lower_inl(v) == k) { break Some(i + j) } }
                    i += 4;
                }
            }
            Needle::Slow => s.iter().position(|&v| eq(v, item)),
            Needle::Str(_) => s.iter().position(|&v| if tag(v) == T_HEAP { eq(v, item) } else if tag(v) == T_INL || f(v).is_finite() { false } else { eq(v, item) }),
        };
        r.map_or(-1, |i| i as i32)
    }
    pub fn contents(&self) -> V {
        // 1文字ずつの Latin-1 リスト
        if self.items().iter().all(|&v| tag(v) == T_INL && v & 0xFFFF_FFFF_FF00 == 0 && v != EMPTY) {
            return latin(&self.items().iter().map(|&v| v as u8).collect::<Vec<_>>());
        }
        let sep = self.items().iter().any(|&v| length(v) != 1);
        let mut out: Vec<u16> = Vec::new();
        for (i, &v) in self.items().iter().enumerate() {
            if i > 0 && sep { out.push(32) }
            match view(v, &mut Tmp::new()) { Chars::L(s) => out.extend(s.iter().map(|&c| c as u16)), Chars::W(s) => out.extend_from_slice(s) }
        }
        wide(&out)
    }
}
