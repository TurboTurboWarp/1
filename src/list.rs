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
    pub fn insert(&mut self, i: usize, v: V) {
        if i == 0 && self.ptr > self.base {
            self.ptr -= 8; self.cap += 1; self.len += 1;
            self.items_mut()[0] = v;
            return;
        }
        self.push(v);
        let s = self.items_mut();
        let n = s.len();
        s.copy_within(i..n - 1, i + 1);
        s[i] = v;
    }
    pub fn remove(&mut self, i: usize) {
        if i == 0 {
            self.ptr += 8; self.cap -= 1; self.len -= 1;
            if self.len == 0 { self.cap += (self.ptr - self.base) / 8; self.ptr = self.base }
            return;
        }
        self.items_mut().copy_within(i + 1.., i);
        self.len -= 1;
    }
    /// listIndex: 0 始まりの添字
    pub fn index(&self, i: V, len: u32) -> Option<usize> {
        if is_str(i) {
            let mut t = Tmp::new();
            match view(i, &mut t) {
                Chars::L(b"last") => return if len > 0 { Some(len as usize - 1) } else { None },
                Chars::L(b"random") | Chars::L(b"any") => {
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
        let n = cmp_num(item);
        if n == n {
            for (i, &v) in s.iter().enumerate() {
                let x = f(v);
                if x == n { return i as i32 }
                if x != x {
                    if v == item { return i as i32 }
                    let y = cmp_num(v);
                    if if y == y { y == n } else { eq_ci(view(v, &mut Tmp::new()), view(item, &mut Tmp::new())) } { return i as i32 }
                }
            }
            return -1;
        }
        let mut t = Tmp::new();
        let c = view(item, &mut t);
        for (i, &v) in s.iter().enumerate() {
            if v == item { return i as i32 }
            let x = f(v);
            if x != x && length(v) as usize == c.len() && eq_ci(view(v, &mut Tmp::new()), c) { return i as i32 }
            if x != x && matches!(c, Chars::W(_)) && eq_ci(view(v, &mut Tmp::new()), c) { return i as i32 }
        }
        -1
    }
    pub fn contents(&self) -> V {
        let sep = self.items().iter().any(|&v| length(v) != 1);
        let mut out: Vec<u16> = Vec::new();
        for (i, &v) in self.items().iter().enumerate() {
            if i > 0 && sep { out.push(32) }
            match view(v, &mut Tmp::new()) { Chars::L(s) => out.extend(s.iter().map(|&c| c as u16)), Chars::W(s) => out.extend_from_slice(s) }
        }
        wide(&out)
    }
}
