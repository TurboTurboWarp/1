//! 値 (NaN-boxing)、文字列ヒープ、GC、Scratch の型変換。
use std::alloc::{alloc, dealloc, Layout};
use std::arch::wasm32::*;

pub type V = u64;

pub const T_HEAP: u64 = 0xFFF9;
pub const T_BOOL: u64 = 0xFFFA;
pub const T_INL: u64 = 0xFFFB;
pub const EMPTY: V = T_INL << 48;
pub const FALSE: V = T_BOOL << 48;
pub const TRUE: V = FALSE | 1;
pub const NAN: V = 0x7FF8_0000_0000_0000;

#[inline(always)]
pub fn tag(v: V) -> u64 { v >> 48 }
#[inline(always)]
pub fn is_num(v: V) -> bool { !(T_HEAP..=T_INL).contains(&tag(v)) }
#[inline(always)]
pub fn is_str(v: V) -> bool { tag(v) == T_HEAP || tag(v) == T_INL }
#[inline(always)]
pub fn num(n: f64) -> V { if n == n { n.to_bits() } else { NAN } }
#[inline(always)]
pub fn boolean(b: bool) -> V { FALSE | b as u64 }
#[inline(always)]
pub fn f(v: V) -> f64 { f64::from_bits(v) }

const LATIN: u8 = 0;
const WIDE: u8 = 1;
const ROPE: u8 = 2;
const FWD: u8 = 3; // 平坦化済みロープ。本体への参照
const FREE: u8 = 255;

#[repr(C)]
struct Obj {
    len: u32,
    kind: u8,
    mark: u8, // 0:未 1:済 2:不滅
    num_known: u8,
    class: u8,
    num: f64, // 数値変換の結果 (NaN=数値でない)
}
const HDR: usize = 16;

const CLASSES: [u32; 14] = [32, 48, 64, 96, 128, 192, 256, 384, 512, 768, 1024, 1536, 2048, 4096];
const BLOCK: usize = 65536;

struct Heap {
    free: [u32; 14],
    bump: [(u32, u32); 14],
    blocks: Vec<(u32, u8)>,
    large: Vec<u32>,
    allocated: usize,
    limit: usize,
    stack: Vec<u32>,
}
static mut H: Heap = Heap {
    free: [0; 14], bump: [(0, 0); 14], blocks: Vec::new(), large: Vec::new(),
    allocated: 0, limit: 48 << 20, stack: Vec::new(),
};
/// 0以外なら次のセーフポイントでGCする
pub static mut GC_FLAG: u32 = 0;

#[inline(always)]
fn heap() -> &'static mut Heap { unsafe { &mut *(&raw mut H) } }

#[inline]
fn class_of(size: usize) -> usize { if size <= 32 { 0 } else if size <= 48 { 1 } else { CLASSES.iter().position(|&c| c as usize >= size).unwrap() } }

fn alloc_obj(kind: u8, len: u32, bytes: usize) -> *mut Obj {
    let size = HDR + bytes;
    let h = heap();
    h.allocated += size;
    if h.allocated > h.limit { unsafe { GC_FLAG = 1 } }
    unsafe {
        let (p, class) = if size <= 4096 {
            let c = class_of(size);
            let p = if h.free[c] != 0 {
                let p = h.free[c];
                h.free[c] = *((p + 8) as *const u32);
                p
            } else {
                if h.bump[c].0 >= h.bump[c].1 {
                    let b = alloc(Layout::from_size_align_unchecked(BLOCK, 16)) as u32;
                    if b == 0 { std::process::abort() }
                    h.blocks.push((b, c as u8));
                    let n = BLOCK as u32 / CLASSES[c];
                    let mut i = 0;
                    while i < n { (*((b + i * CLASSES[c]) as *mut Obj)).kind = FREE; (*((b + i * CLASSES[c]) as *mut Obj)).mark = 3; i += 1; }
                    h.bump[c] = (b, b + n * CLASSES[c]);
                }
                let p = h.bump[c].0;
                h.bump[c].0 += CLASSES[c];
                p
            };
            (p, c as u8)
        } else {
            let p = alloc(Layout::from_size_align_unchecked(size, 8)) as u32;
            if p == 0 { std::process::abort() }
            h.large.push(p);
            (p, 255)
        };
        let o = p as *mut Obj;
        *o = Obj { len, kind, mark: 0, num_known: 0, class, num: 0.0 };
        o
    }
}

#[inline(always)]
fn ptr_of(v: V) -> *mut Obj { v as u32 as *mut Obj }
#[inline(always)]
fn from_ptr(o: *mut Obj) -> V { (T_HEAP << 48) | o as u32 as u64 }
#[inline(always)]
unsafe fn data(o: *mut Obj) -> *mut u8 { (o as *mut u8).add(HDR) }

// ---- GC ----

#[inline(always)]
pub fn mark(v: V) {
    if tag(v) == T_HEAP { mark_slow(v) }
}
fn mark_slow(v: V) {
    unsafe {
        let o = ptr_of(v);
        if (*o).mark != 0 { return }
        (*o).mark = 1;
        if (*o).kind >= ROPE { heap().stack.push(o as u32) }
        while let Some(p) = heap().stack.pop() {
            let o = p as *mut Obj;
            let kids = data(o) as *const V;
            for i in 0..if (*o).kind == ROPE { 2 } else { 1 } {
                let k = *kids.add(i);
                if tag(k) == T_HEAP {
                    let c = ptr_of(k);
                    if (*c).mark == 0 {
                        (*c).mark = 1;
                        if (*c).kind >= ROPE { heap().stack.push(c as u32) }
                    }
                }
            }
        }
    }
}

pub fn sweep() {
    unsafe {
        let h = heap();
        let mut live = 0usize;
        h.free = [0; 14];
        for &(b, c) in &h.blocks {
            let sz = CLASSES[c as usize];
            for i in 0..BLOCK as u32 / sz {
                let o = (b + i * sz) as *mut Obj;
                if (*o).kind == FREE {
                    if (*o).mark == 3 { continue } // まだ bump に渡していない領域
                } else if (*o).mark != 0 {
                    if (*o).mark == 1 { (*o).mark = 0 }
                    live += sz as usize;
                    continue;
                }
                (*o).kind = FREE;
                (*o).mark = 0;
                *((o as u32 + 8) as *mut u32) = h.free[c as usize];
                h.free[c as usize] = o as u32;
            }
        }
        h.large.retain(|&p| {
            let o = p as *mut Obj;
            let size = HDR + match (*o).kind { WIDE => (*o).len as usize * 2, _ => (*o).len as usize };
            if (*o).mark == 0 {
                dealloc(p as *mut u8, Layout::from_size_align_unchecked(size, 8));
                return false;
            }
            if (*o).mark == 1 { (*o).mark = 0 }
            live += size;
            true
        });
        h.allocated = live;
        h.limit = (live * 5 / 2).max(48 << 20);
        GC_FLAG = 0;
    }
}

/// 定数文字列など、解放しない値にする
pub fn immortal(v: V) -> V {
    if tag(v) == T_HEAP { unsafe { (*ptr_of(v)).mark = 2 } }
    v
}

/// ビット列だけで同一性が決まり、解放されない値か
#[inline]
pub fn stable(v: V) -> bool { tag(v) != T_HEAP || unsafe { (*ptr_of(v)).mark == 2 } }

// ---- 文字列 ----

#[derive(Clone, Copy)]
pub enum Chars<'a> { L(&'a [u8]), W(&'a [u16]) }
use Chars::*;

impl Chars<'_> {
    #[inline(always)]
    pub fn len(&self) -> usize { match self { L(s) => s.len(), W(s) => s.len() } }
    #[inline(always)]
    pub fn at(&self, i: usize) -> u16 { match self { L(s) => s[i] as u16, W(s) => s[i] } }
    pub fn to_string(&self) -> String {
        match self { L(s) => s.iter().map(|&c| c as char).collect(), W(s) => String::from_utf16_lossy(s) }
    }
}

/// 数値の文字列化などに使う一時領域 (未初期化のままでよい)
pub struct Tmp([u8; 32]);
impl Tmp { #[inline(always)] pub fn new() -> Self { #[allow(invalid_value)] unsafe { std::mem::MaybeUninit::uninit().assume_init() } } }

#[inline(always)]
fn inl_len(v: V) -> usize { (6 - ((v << 16) | 0xFFFF).leading_zeros().min(48) as usize / 8).min(6) }

unsafe fn flatten(o: *mut Obj) -> *mut Obj {
    if (*o).kind == FWD { return ptr_of(*(data(o) as *const V)) }
    let len = (*o).len as usize;
    // 幅を決める
    let mut stack = vec![from_ptr(o)];
    let mut wide = false;
    while let Some(v) = stack.pop() {
        if tag(v) != T_HEAP { continue }
        let p = ptr_of(v);
        match (*p).kind {
            WIDE => { wide = true; break }
            LATIN => {}
            k => { let d = data(p) as *const V; stack.push(*d); if k == ROPE { stack.push(*d.add(1)) } }
        }
    }
    stack.clear();
    stack.push(from_ptr(o));
    let r = alloc_obj(if wide { WIDE } else { LATIN }, len as u32, if wide { len * 2 } else { len });
    let mut end = len;
    while let Some(v) = stack.pop() {
        if tag(v) == T_HEAP {
            let p = ptr_of(v);
            let d = data(p) as *const V;
            if (*p).kind == ROPE { stack.push(*d); stack.push(*d.add(1)); continue }
            if (*p).kind == FWD { stack.push(*d); continue }
        }
        let mut t = Tmp::new();
        let c = view(v, &mut t);
        end -= c.len();
        match (wide, c) {
            (false, L(s)) => std::ptr::copy_nonoverlapping(s.as_ptr(), data(r).add(end), s.len()),
            (true, L(s)) => { let d = (data(r) as *mut u16).add(end); for (i, &c) in s.iter().enumerate() { *d.add(i) = c as u16 } }
            (true, W(s)) => std::ptr::copy_nonoverlapping(s.as_ptr(), (data(r) as *mut u16).add(end), s.len()),
            _ => {}
        }
    }
    (*o).kind = FWD;
    *(data(o) as *mut V) = from_ptr(r);
    r
}

/// 任意の値を文字列として見る (割り当てなし)
#[inline(always)]
pub fn view<'a>(v: V, tmp: &'a mut Tmp) -> Chars<'a> {
    if tag(v) == T_INL {
        tmp.0[..8].copy_from_slice(&v.to_le_bytes());
        return L(&tmp.0[..inl_len(v)]);
    }
    if tag(v) == T_HEAP {
        unsafe {
            let o = ptr_of(v);
            if (*o).kind == LATIN { return L(std::slice::from_raw_parts(data(o), (*o).len as usize)) }
        }
    }
    view_slow(v, tmp)
}
#[inline(never)]
fn view_slow<'a>(v: V, tmp: &'a mut Tmp) -> Chars<'a> {
    match tag(v) {
        T_HEAP => unsafe {
            let mut o = ptr_of(v);
            if (*o).kind >= ROPE { o = flatten(o) }
            let n = (*o).len as usize;
            if (*o).kind == LATIN { L(std::slice::from_raw_parts(data(o), n)) }
            else { W(std::slice::from_raw_parts(data(o) as *const u16, n)) }
        },
        T_BOOL => L(if v & 1 == 1 { b"true" } else { b"false" }),
        _ => {
            // 同じ数を続けて文字列として読む使い方 (1文字ずつ取り出す等) が多いので、最近の結果を覚えておく
            let e = unsafe { &mut (*(&raw mut FMT))[(v.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 60) as usize] };
            if e.0 != v || e.1 == 0 { let n = fmt_num(f(v), &mut e.2); e.0 = v; e.1 = n }
            tmp.0 = e.2;
            L(&tmp.0[..e.1])
        }
    }
}
static mut FMT: [(V, usize, [u8; 32]); 16] = [(0, 0, [0; 32]); 16];

pub fn fmt_num(n: f64, out: &mut [u8; 32]) -> usize {
    let i = n as i64;
    if i as f64 == n && i.unsigned_abs() < 1 << 53 {
        let mut u = i.unsigned_abs();
        let mut b = [0u8; 20];
        let mut p = 20;
        loop { p -= 1; b[p] = b'0' + (u % 10) as u8; u /= 10; if u == 0 { break } }
        let mut k = 0;
        if i < 0 { out[0] = b'-'; k = 1 }
        out[k..k + 20 - p].copy_from_slice(&b[p..]);
        return k + 20 - p;
    }
    let mut b = ryu_js::Buffer::new();
    let s = b.format(n).as_bytes();
    out[..s.len()].copy_from_slice(s);
    s.len()
}

pub fn latin(s: &[u8]) -> V {
    if s.len() <= 6 {
        let (mut v, mut zero) = (EMPTY, false);
        for (i, &c) in s.iter().enumerate() { v |= (c as u64) << (i * 8); zero |= c == 0 }
        if !zero { return v }
    }
    let o = alloc_obj(LATIN, s.len() as u32, s.len());
    unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), data(o), s.len()) }
    from_ptr(o)
}
/// 1文字だけの文字列 (Latin-1 以外)。同じ文字を何度も取り出すので、一度作ったら使い回す
static mut SINGLE: [Option<Box<[V; 256]>>; 256] = [const { None }; 256];
fn single(c: u16) -> V {
    let e = unsafe { &mut (*(&raw mut SINGLE))[c as usize >> 8].get_or_insert_with(|| Box::new([0; 256]))[c as usize & 255] };
    if *e == 0 { *e = immortal(wide_new(&[c])) }
    *e
}
pub fn wide(s: &[u16]) -> V {
    if let &[c] = s { if c >= 256 { return single(c) } }
    wide_new(s)
}
fn wide_new(s: &[u16]) -> V {
    if s.iter().all(|&c| c < 256) {
        let v: Vec<u8> = s.iter().map(|&c| c as u8).collect();
        return latin(&v);
    }
    if s.iter().any(|c| matches!(c, 0x130 | 0x212A | 0x212B)) { unsafe { ODD_WIDE = true } }
    let o = alloc_obj(WIDE, s.len() as u32, s.len() * 2);
    unsafe { std::ptr::copy_nonoverlapping(s.as_ptr(), data(o) as *mut u16, s.len()) }
    from_ptr(o)
}
pub fn string(s: &str) -> V {
    if s.is_ascii() { return latin(s.as_bytes()) }
    wide(&s.encode_utf16().collect::<Vec<_>>())
}
pub fn to_string(v: V) -> String { view(v, &mut Tmp::new()).to_string() }
#[inline(always)]
pub fn to_str(v: V) -> V { if is_str(v) { v } else { to_str_slow(v) } }
#[inline(never)]
fn to_str_slow(v: V) -> V {
    match view(v, &mut Tmp::new()) { L(s) => latin(s), W(s) => wide(s) }
}

#[inline]
pub fn length(v: V) -> u32 {
    match tag(v) {
        T_INL => inl_len(v) as u32,
        T_HEAP => unsafe { (*ptr_of(v)).len },
        _ => view(v, &mut Tmp::new()).len() as u32,
    }
}

pub fn join(a: V, b: V) -> V {
    if tag(a) == T_INL && tag(b) == T_INL {
        let (x, y) = (inl_len(a), inl_len(b));
        if x + y <= 6 { return a | ((b & 0xFFFF_FFFF_FFFF) << (x * 8)) }
    }
    if tag(a) == T_HEAP && tag(b) == T_INL { unsafe {
        // 文字列の後ろに少しずつ足していく使い方
        let (o, m) = (ptr_of(a), inl_len(b));
        let n = (*o).len as usize;
        if (*o).kind == LATIN && n + m < 128 {
            if m == 0 { return a }
            let r = alloc_obj(LATIN, (n + m) as u32, n + 8);
            let (p, q) = (data(o), data(r));
            // 場所は16の倍数に切り上げてあるので、余分に写してよい
            let mut i = 0;
            while i < n { v128_store(q.add(i) as *mut v128, v128_load(p.add(i) as *const v128)); i += 16 }
            (q.add(n) as *mut u64).write_unaligned(b & 0xFFFF_FFFF_FFFF);
            return from_ptr(r);
        }
    } }
    let (a, b) = (to_str(a), to_str(b));
    if a == EMPTY { return b }
    if b == EMPTY { return a }
    let n = length(a) as usize + length(b) as usize;
    if n >= 128 {
        let o = alloc_obj(ROPE, n as u32, 16);
        unsafe { let d = data(o) as *mut V; *d = a; *d.add(1) = b; }
        return from_ptr(o);
    }
    let (mut t, mut u) = (Tmp::new(), Tmp::new());
    match (view(a, &mut t), view(b, &mut u)) {
        (L(x), L(y)) if n > 6 => unsafe {
            let o = alloc_obj(LATIN, n as u32, n);
            let d = data(o);
            std::ptr::copy_nonoverlapping(x.as_ptr(), d, x.len());
            std::ptr::copy_nonoverlapping(y.as_ptr(), d.add(x.len()), y.len());
            from_ptr(o)
        },
        (L(x), L(y)) => {
            let mut buf = [0u8; 6];
            buf[..x.len()].copy_from_slice(x);
            buf[x.len()..n].copy_from_slice(y);
            latin(&buf[..n])
        }
        (x, y) => {
            let mut buf = [0u16; 128];
            for i in 0..x.len() { buf[i] = x.at(i) }
            for i in 0..y.len() { buf[x.len() + i] = y.at(i) }
            wide(&buf[..n])
        }
    }
}

/// i は 1 始まり
#[inline]
pub fn letter(i: i32, s: V) -> V {
    let k = (i as u32).wrapping_sub(1);
    if tag(s) == T_INL { return if k < 6 { EMPTY | (s >> (k * 8)) & 255 } else { EMPTY } }
    if tag(s) == T_HEAP {
        unsafe {
            let o = ptr_of(s);
            if (*o).kind == LATIN {
                if k >= (*o).len { return EMPTY }
                let c = *data(o).add(k as usize);
                if c != 0 { return EMPTY | c as u64 }
            }
            // 浅いロープは平坦化せずに辿る (連結した直後に1文字読む使い方が多い)
            if (*o).kind == ROPE {
                if k >= (*o).len { return EMPTY }
                let (mut p, mut k) = (o, k);
                for _ in 0..24 {
                    let d = data(p) as *const V;
                    let n = length(*d);
                    let v = if k < n { *d } else { k -= n; *d.add(1) };
                    if tag(v) == T_HEAP && (*ptr_of(v)).kind == ROPE { p = ptr_of(v); continue }
                    return letter(k as i32 + 1, v);
                }
            }
        }
    }
    let mut t = Tmp::new();
    let c = view(s, &mut t);
    let i = (i as usize).wrapping_sub(1);
    if i >= c.len() { return EMPTY }
    let c = c.at(i);
    if c != 0 && c < 256 { EMPTY | c as u64 } else { wide(&[c]) }
}

#[inline(always)]
fn lo8(c: u8) -> u8 {
    if c.is_ascii_uppercase() || (c >= 0xC0 && c <= 0xDE && c != 0xD7) { c + 32 } else { c }
}
fn lower_wide(s: &[u16]) -> Vec<u16> {
    if s.iter().any(|&c| (0xD800..0xE000).contains(&c)) {
        let mut out = Vec::with_capacity(s.len());
        for r in char::decode_utf16(s.iter().copied()) {
            match r {
                Ok(c) => for l in c.to_lowercase() { out.extend_from_slice(l.encode_utf16(&mut [0; 2])) },
                Err(e) => out.push(e.unpaired_surrogate()),
            }
        }
        return out;
    }
    String::from_utf16_lossy(s).to_lowercase().encode_utf16().collect()
}
/// 1文字だけを見て小文字にできるもの。None なら文字列全体で考える
#[inline(always)]
fn lo16(c: u16) -> Option<u16> {
    match c {
        0..=0xFF => Some(lo8(c as u8) as u16),
        // 記号・かな・漢字・ハングルなど、大文字と小文字の区別が無いもの
        0x2000..=0x20FF | 0x2200..=0x23FF | 0x2500..=0x2BFF | 0x2E80..=0xA63F | 0xAC00..=0xD7FF | 0xE000..=0xFAFF => Some(c),
        // 前後の文字で決まるもの (語末の Σ)、2文字になるもの (İ)、2つで1文字のもの
        0x130 | 0x3A3 | 0xD800..=0xDFFF => None,
        _ => Some(lo_page(c)),
    }
}
/// 大文字と小文字の区別が無い文字か (lo16 で変わらないだけでなく、変えるとこれになる文字も無い)
fn caseless(c: u16) -> bool { matches!(c, 0x2000..=0x20FF | 0x2200..=0x23FF | 0x2500..=0x2BFF | 0x2E80..=0xA63F | 0xAC00..=0xD7FF | 0xE000..=0xFAFF) }
/// 小文字の表。256文字ずつ、初めて使うときに作る
static mut LOW: [Option<Box<[u16; 256]>>; 256] = [const { None }; 256];
#[inline(never)]
fn lo_page(c: u16) -> u16 {
    let p = unsafe { &mut (*(&raw mut LOW))[c as usize >> 8] };
    p.get_or_insert_with(|| Box::new(std::array::from_fn(|i| {
        let c = c & 0xFF00 | i as u16;
        let mut l = char::from_u32(c as u32).into_iter().flat_map(|c| c.to_lowercase());
        match (l.next(), l.next()) { (Some(a), None) if (a as u32) < 0x10000 => a as u32 as u16, _ => c }
    })))[c as usize & 255]
}
fn simple(c: Chars) -> bool { match c { L(_) => true, W(s) => s.iter().all(|&c| lo16(c).is_some()) } }
/// 小文字にした i 番目。simple なものにだけ使う
#[inline(always)]
fn low_at(c: Chars, i: usize) -> u16 { match c { L(s) => lo8(s[i]) as u16, W(s) => lo16(s[i]).unwrap_or(0) } }
fn lower(c: Chars) -> Vec<u16> {
    match c { L(s) => s.iter().map(|&c| lo8(c) as u16).collect(), W(s) => lower_wide(s) }
}
pub fn cmp_ci(a: Chars, b: Chars) -> std::cmp::Ordering {
    if let (L(x), L(y)) = (a, b) {
        for i in 0..x.len().min(y.len()) {
            let (p, q) = (lo8(x[i]), lo8(y[i]));
            if p != q { return p.cmp(&q) }
        }
        return x.len().cmp(&y.len());
    }
    if simple(a) && simple(b) {
        for i in 0..a.len().min(b.len()) {
            let (p, q) = (low_at(a, i), low_at(b, i));
            if p != q { return p.cmp(&q) }
        }
        return a.len().cmp(&b.len());
    }
    lower(a).cmp(&lower(b))
}
/// 同じ長さの Latin-1 の列が、大文字小文字を無視して等しいか。8文字以上は16バイトずつ (端は重ねて) 比べる
fn eq_latin(x: &[u8], y: &[u8]) -> bool {
    let n = x.len();
    if n < 8 { return x.iter().zip(y).all(|(&p, &q)| p == q || lo8(p) == lo8(q)) }
    // Some(等しいか)。ASCII でない文字の食い違いは None
    let same = |a: v128, b: v128| {
        if !v128_any_true(v128_xor(a, b)) { return Some(true) }
        let low = |v| v128_or(v, v128_and(u8x16_lt(u8x16_sub(v, u8x16_splat(b'A')), u8x16_splat(26)), u8x16_splat(32)));
        if !v128_any_true(v128_xor(low(a), low(b))) { return Some(true) }
        if u8x16_bitmask(v128_or(a, b)) != 0 { None } else { Some(false) }
    };
    let (p, q) = (x.as_ptr(), y.as_ptr());
    let mut i = 0;
    loop {
        let r = unsafe {
            if n < 16 { same(v128_load64_zero(p.add(i) as *const u64), v128_load64_zero(q.add(i) as *const u64)) }
            else { same(v128_load(p.add(i) as *const v128), v128_load(q.add(i) as *const v128)) }
        };
        match r { Some(true) => {} Some(false) => return false, None => return x.iter().zip(y).all(|(&p, &q)| p == q || lo8(p) == lo8(q)) }
        let w = if n < 16 { 8 } else { 16 };
        if i + w >= n { return true }
        i = (i + w).min(n - w);
    }
}
pub fn eq_ci(a: Chars, b: Chars) -> bool {
    match (a, b) {
        (L(x), L(y)) => x.len() == y.len() && eq_latin(x, y),
        (W(x), W(y)) if x == y => true,
        _ if simple(a) && simple(b) => a.len() == b.len() && (0..a.len()).all(|i| low_at(a, i) == low_at(b, i)),
        _ => lower(a) == lower(b),
    }
}
pub fn str_eq(a: Chars, b: Chars) -> bool {
    match (a, b) { (L(x), L(y)) => x == y, (W(x), W(y)) => x == y, _ => false }
}
pub fn same(a: V, b: V) -> bool {
    if a == b { return true }
    if tag(a) != T_HEAP || tag(b) != T_HEAP { return false }
    str_eq(view(a, &mut Tmp::new()), view(b, &mut Tmp::new()))
}
/// b が1文字のときの contains。文字を1つずつ取り出して、区切りかどうかを調べる使い方が多い。None なら普通に調べる
#[inline(always)]
fn has_char(a: V, b: V) -> Option<bool> {
    let c = if tag(b) == T_INL { if (b >> 8) as u8 != 0 { return None } lo8(b as u8) as u16 }
        else if tag(b) == T_HEAP { unsafe { let o = ptr_of(b); if (*o).len != 1 || (*o).kind != WIDE { return None } let c = *(data(o) as *const u16); if !caseless(c) { return None } c } }
        else { return None };
    if tag(a) == T_INL {
        let mut x = a & 0xFFFF_FFFF_FFFF;
        while x != 0 { if lo8(x as u8) as u16 == c { return Some(true) } x >>= 8 }
        return Some(false);
    }
    if tag(a) != T_HEAP { return None }
    unsafe {
        let o = ptr_of(a);
        let n = (*o).len as usize;
        if n > 64 { return None }
        match (*o).kind {
            LATIN => Some(std::slice::from_raw_parts(data(o), n).iter().any(|&x| lo8(x) as u16 == c)),
            // 小文字にすると Latin-1 になる文字があり得るので、ASCII とそれ以外の、区別の無い文字だけ
            WIDE if c < 128 && !ODD_WIDE || c >= 256 => Some(std::slice::from_raw_parts(data(o) as *const u16, n).iter().any(|&x| x == c || x < 256 && lo8(x as u8) as u16 == c)),
            _ => None,
        }
    }
}
pub fn contains(a: V, b: V) -> bool {
    if b == EMPTY { return true }
    if let Some(r) = has_char(a, b) { return r }
    let (mut t, mut u) = (Tmp::new(), Tmp::new());
    let (a, b) = (view(a, &mut t), view(b, &mut u));
    if let (L(x), L(y)) = (a, b) {
        if y.len() > x.len() { return false }
        let c = lo8(y[0]);
        let up = if lo8(c.wrapping_sub(32)) == c { c - 32 } else { c };
        let last = x.len() - y.len();
        let hit = |i: usize| x[i + 1..i + y.len()].iter().zip(&y[1..]).all(|(&p, &q)| lo8(p) == lo8(q));
        let mut i = 0;
        // 先頭の文字を16バイトずつ探す
        while i + 16 <= last + 1 {
            let v = unsafe { v128_load(x.as_ptr().add(i) as *const v128) };
            let mut m = u8x16_bitmask(v128_or(u8x16_eq(v, u8x16_splat(c)), u8x16_eq(v, u8x16_splat(up))));
            while m != 0 { if hit(i + m.trailing_zeros() as usize) { return true } m &= m - 1 }
            i += 16;
        }
        while i <= last { if (x[i] == c || x[i] == up) && hit(i) { return true } i += 1 }
        return false;
    }
    if simple(a) && simple(b) {
        if b.len() > a.len() { return false }
        let c = low_at(b, 0);
        return (0..=a.len() - b.len()).any(|i| low_at(a, i) == c && (1..b.len()).all(|k| low_at(a, i + k) == low_at(b, k)));
    }
    let (a, b) = (lower(a), lower(b));
    a.windows(b.len()).any(|w| w == &b[..])
}

// ---- 数値変換 ----

fn js_space(c: u16) -> bool {
    matches!(c, 9..=13 | 32 | 160 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000 | 0xFEFF)
}
const P10: [f64; 23] = [1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15, 1e16, 1e17, 1e18, 1e19, 1e20, 1e21, 1e22];

/// JS の Number(string)
pub fn parse(c: Chars) -> f64 {
    let mut buf;
    let s: &[u8] = match c {
        L(s) => s,
        W(s) => {
            let (mut a, mut b) = (0, s.len());
            while a < b && js_space(s[a]) { a += 1 }
            while b > a && js_space(s[b - 1]) { b -= 1 }
            if s[a..b].iter().any(|&c| c > 127) { return f64::NAN }
            buf = Vec::with_capacity(b - a);
            buf.extend(s[a..b].iter().map(|&c| c as u8));
            &buf
        }
    };
    let (mut a, mut b) = (0, s.len());
    while a < b && js_space(s[a] as u16) { a += 1 }
    while b > a && js_space(s[b - 1] as u16) { b -= 1 }
    let s = &s[a..b];
    if s.is_empty() { return 0.0 }
    // 速い経路: 15桁以下の単純な10進数
    let neg = s[0] == b'-';
    let d = if neg { &s[1..] } else { s };
    if !d.is_empty() && d.len() <= 16 {
        let (mut m, mut dot, mut ok) = (0u64, usize::MAX, true);
        for (i, &c) in d.iter().enumerate() {
            if c.wrapping_sub(b'0') < 10 { m = m * 10 + (c - b'0') as u64 }
            else if c == b'.' && dot == usize::MAX && d.len() > 1 { dot = i }
            else { ok = false; break }
        }
        if ok && m < 1 << 53 {
            let r = if dot == usize::MAX { m as f64 } else { m as f64 / P10[d.len() - 1 - dot] };
            return if neg { -r } else { r };
        }
    }
    if s.len() > 2 && s[0] == b'0' {
        let radix = match s[1] | 32 { b'x' => 16, b'o' => 8, b'b' => 2, _ => 0 };
        if radix > 0 {
            let mut r = 0f64;
            for &c in &s[2..] {
                match (c as char).to_digit(radix) { Some(d) => r = r * radix as f64 + d as f64, None => return f64::NAN }
            }
            return r;
        }
    }
    match d.strip_prefix(b"+").filter(|_| !neg).unwrap_or(d) {
        b"Infinity" => return if neg { f64::NEG_INFINITY } else { f64::INFINITY },
        _ => {}
    }
    if !s.iter().all(|c| matches!(c, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')) { return f64::NAN }
    unsafe { std::str::from_utf8_unchecked(s) }.parse().unwrap_or(f64::NAN)
}

/// 数値の先頭になり得ない文字か (空白・数字・符号・小数点・Infinity 以外)
#[inline(always)]
fn never_num(c: u8) -> bool { c > b'9' && c != b'I' && c != 160 || c > b' ' && c < b'+' || c == b',' || c == b'/' }

/// native 版だけ: すぐに済まないものを別の関数にして、速い道がスタックを使わないようにする
#[cfg(feature = "native")]
#[inline]
fn inl_num(v: V) -> f64 {
    let x = v & 0xFFFF_FFFF_FFFF;
    let neg = x as u8 == b'-';
    let y = if neg { x >> 8 } else { x };
    match decimal(y) { Some(r) => if neg { -r } else { r }, None => if x == 0 { 0.0 } else { inl_odd(v) } }
}
#[cfg(feature = "native")]
#[inline(never)]
fn inl_odd(v: V) -> f64 { if never_num(v as u8) { f64::NAN } else { parse(view(v, &mut Tmp::new())) } }
#[cfg(feature = "native")]
#[inline(never)]
unsafe fn heap_num(v: V) -> f64 {
    let o = ptr_of(v);
    (*o).num = parse(view(v, &mut Tmp::new()));
    (*o).num_known = 1;
    (*o).num
}
/// 埋め込み文字列の数値化
#[cfg(not(feature = "native"))]
#[inline]
fn inl_num(v: V) -> f64 {
    let mut x = v & 0xFFFF_FFFF_FFFF;
    if x == 0 { return 0.0 }
    // 数字だけなら、桁を上に寄せて8桁の数としてまとめて読む。空いた上の桁は 0 になる
    let pad = x.leading_zeros() & !7;
    let d = (x << pad).wrapping_sub(0x3030_3030_3030_3030 << pad);
    if (d.wrapping_add(0x7676_7676_7676_7676) | d) & 0x8080_8080_8080_8080 == 0 {
        let d = d.wrapping_mul(10).wrapping_add(d >> 8);
        let (a, b) = (d & 0x0000_00FF_0000_00FF, d >> 16 & 0x0000_00FF_0000_00FF);
        return (a.wrapping_mul(0x000F_4240_0000_0064).wrapping_add(b.wrapping_mul(0x0000_2710_0000_0001)) >> 32) as u32 as f64;
    }
    let neg = x as u8 == b'-';
    if neg { x >>= 8 }
    let (mut m, mut n, mut dot) = (0u32, 0u32, u32::MAX);
    while x != 0 {
        let d = (x as u8).wrapping_sub(b'0');
        if d < 10 { m = m * 10 + d as u32; n += 1 }
        else if x as u8 == b'.' && dot == u32::MAX { dot = n }
        else { return if never_num(v as u8) { f64::NAN } else { parse(view(v, &mut Tmp::new())) } }
        x >>= 8;
    }
    if n == 0 { return f64::NAN } // "-" "." "-."
    let r = if dot == u32::MAX { m as f64 } else { m as f64 / P10[(n - dot) as usize] };
    if neg { -r } else { r }
}

/// 数字と、多くて1つの小数点だけなら、その値。長さや点の場所で分岐しない (native 版だけ)
#[cfg(feature = "native")]
#[inline(always)]
fn decimal(x: u64) -> Option<f64> {
    // 点のある所の最上位ビット (下から見て最初のものは正しい)
    let z = x ^ 0x2E2E_2E2E_2E2E_2E2E;
    let at = z.wrapping_sub(0x0101_0101_0101_0101) & !z & 0x8080_8080_8080_8080;
    // 点を抜いて詰める。点が無ければ low が全体になる
    let low = (at & at.wrapping_neg()).wrapping_sub(1) >> 7;
    let y = x & low | x >> 8 & !low;
    if y == 0 { return None }
    let pad = y.leading_zeros() & !7;
    let d = (y << pad).wrapping_sub(0x3030_3030_3030_3030 << pad);
    if (d.wrapping_add(0x7676_7676_7676_7676) | d) & 0x8080_8080_8080_8080 != 0 { return None }
    let d = d.wrapping_mul(10).wrapping_add(d >> 8);
    let (a, b) = (d & 0x0000_00FF_0000_00FF, d >> 16 & 0x0000_00FF_0000_00FF);
    let m = (a.wrapping_mul(0x000F_4240_0000_0064).wrapping_add(b.wrapping_mul(0x0000_2710_0000_0001)) >> 32) as u32 as f64;
    // 点より後ろの桁の数
    let n = (64 - pad) / 8;
    let k = if at == 0 { 0 } else { n - at.trailing_zeros() / 8 };
    Some(m / P10[k as usize])
}
/// 検査用: 1〜6文字の埋め込み文字列で decimal を通る道と通らない道が同じか。違った数を返す
#[cfg(feature = "native")]
#[no_mangle]
extern "C" fn check_decimal(n: u32) -> u32 {
    let mut x = 0x1234_5678_9ABC_DEFFu64;
    let mut r = || { x ^= x << 13; x ^= x >> 7; x ^= x << 17; x };
    (0..n).filter(|_| {
        let k = r();
        let mut v = 0u64;
        for i in 0..1 + k % 6 { let c = r(); v |= (if c % 11 < 9 { b'0' + (c >> 8) as u8 % 10 } else { b"..--+e I."[(c >> 8) as usize % 9] }) as u64 * (1u64 << (i * 8)) }
        let s: Vec<u8> = v.to_le_bytes()[..6].iter().copied().take_while(|&c| c != 0).collect();
        let (a, b) = (inl_num(EMPTY | v), parse(L(&s)));
        a.to_bits() != b.to_bits() && !(a != a && b != b)
    }).count() as u32
}

/// 数値化。変換できなければ NaN
#[inline]
pub fn to_num_nan(v: V) -> f64 {
    match tag(v) {
        T_INL => inl_num(v),
        T_BOOL => (v & 1) as f64,
        T_HEAP => unsafe {
            let o = ptr_of(v);
            #[cfg(feature = "native")]
            if (*o).num_known == 0 { return heap_num(v) }
            #[cfg(not(feature = "native"))]
            if (*o).num_known == 0 {
                (*o).num = parse(view(v, &mut Tmp::new()));
                (*o).num_known = 1;
            }
            (*o).num
        },
        _ => f(v),
    }
}
#[inline]
pub fn to_num(v: V) -> f64 { let n = to_num_nan(v); if n == n { n } else { 0.0 } }

pub fn to_bool(v: V) -> bool {
    match tag(v) {
        T_BOOL => v & 1 == 1,
        T_INL => {
            if v == EMPTY || v == EMPTY | b'0' as u64 { return false }
            !(inl_len(v) == 5 && eq_ci(view(v, &mut Tmp::new()), L(b"false")))
        }
        T_HEAP => true, // 7文字以上、または非Latin-1
        _ => { let n = f(v); n == n && n != 0.0 }
    }
}

// ---- 比較 (TurboWarp の compareEqual 等と同じ) ----

fn not_zero(v: V) -> bool {
    if !is_str(v) { return false }
    let mut t = Tmp::new();
    let c = view(v, &mut t);
    !(0..c.len()).any(|i| matches!(c.at(i), 48..=57 | 9))
}
/// 比較用の数値。数値として扱えなければ NaN
#[inline]
pub fn cmp_num(v: V) -> f64 {
    if is_num(v) { return f(v) }
    if tag(v) == T_INL {
        let c = v as u8;
        if never_num(c) || v == EMPTY { return f64::NAN }
        if c.wrapping_sub(b'0') < 10 { return inl_num(v) }
    }
    let n = to_num_nan(v);
    if n == 0.0 && not_zero(v) { f64::NAN } else { n }
}

/// 埋め込み文字列を小文字に
#[inline]
pub fn lower_inl(v: V) -> V {
    let x = v & 0xFFFF_FFFF_FFFF;
    if x & 0x8080_8080_8080 != 0 {
        let mut b = v.to_le_bytes();
        for c in &mut b[..6] { *c = lo8(*c) }
        return u64::from_le_bytes(b);
    }
    // 各バイトが 'A'..='Z' なら 0x20 を立てる
    let ge = x + 0x3F3F_3F3F_3F3F; // 'A'以上で最上位ビット
    let gt = x + 0x2525_2525_2525; // 'Z'より大で最上位ビット
    v | ((ge & !gt & 0x8080_8080_8080) >> 2)
}
/// 文字列どうしが大文字小文字を無視して等しいか
#[inline]
pub fn eq_str(a: V, b: V) -> bool {
    if a == b { return true }
    if tag(a) == T_INL && tag(b) == T_INL { return lower_inl(a) == lower_inl(b) }
    if tag(a) == T_HEAP && tag(b) == T_HEAP {
        unsafe {
            let (p, q) = (ptr_of(a), ptr_of(b));
            if (*p).kind == LATIN && (*q).kind == LATIN && (*p).len != (*q).len { return false }
        }
    } else if is_str(a) && is_str(b) {
        let h = if tag(a) == T_HEAP { a } else { b };
        if unsafe { (*ptr_of(h)).kind == LATIN && (*ptr_of(h)).len > 6 } { return false }
    }
    eq_ci(view(a, &mut Tmp::new()), view(b, &mut Tmp::new()))
}
/// 値と有限の数の比較
#[inline]
pub fn eq_num(v: V, n: f64) -> bool {
    if tag(v) == T_INL {
        // 1文字の数字
        let x = (v & 0xFFFF_FFFF_FFFF).wrapping_sub(b'0' as u64);
        if x < 10 { return x as f64 == n }
    }
    cmp_num(v) == n
}
pub fn eq(a: V, b: V) -> bool {
    if a == b { return true }
    // どちらかが数値になり得ない文字列なら、文字列としての比較だけでよい
    if tag(a) == T_INL && tag(b) == T_INL && (never_num(a as u8) || never_num(b as u8)) { return lower_inl(a) == lower_inl(b) }
    let (x, y) = (cmp_num(a), cmp_num(b));
    if x == x && y == y { return x == y }
    // 片方だけ数値なら文字列としても等しくならない。ただし数値の Infinity と文字列 "infinity" は等しい
    if (tag(a) != T_BOOL && x.is_finite()) || (tag(b) != T_BOOL && y.is_finite()) { return false }
    eq_str(a, b)
}
/// リスト検索用に、探す値を前処理したもの
pub enum Needle { Num(f64), Inl(V), Str(V), Slow }
pub fn needle(v: V) -> Needle {
    let n = cmp_num(v);
    // 真偽値は 1・"1"・"true" のどれとも、無限大は "1e400" のような文字列とも等しい
    if tag(v) == T_BOOL || n.is_infinite() { return Needle::Slow }
    if n == n { return Needle::Num(n) }
    if tag(v) != T_INL { return Needle::Str(v) }
    let k = lower_inl(v);
    // 数値の NaN や真偽値、特殊な広い文字と一致し得るものは1件ずつ調べる
    if k == latin(b"nan") || k == latin(b"true") || k == latin(b"false") || unsafe { ODD_WIDE } { Needle::Slow } else { Needle::Inl(k) }
}
/// 小文字にすると Latin-1 になる広い文字 (K, Å, İ) を含む文字列が作られたか
pub static mut ODD_WIDE: bool = false;

/// 英字で始まる文字列か (すぐ分かるときだけ)
fn starts_alpha(v: V) -> bool {
    if tag(v) == T_INL { return (v as u8).is_ascii_alphabetic() }
    tag(v) == T_HEAP && unsafe { let o = ptr_of(v); (*o).kind == LATIN && (*o).len > 0 && (*data(o)).is_ascii_alphabetic() }
}
pub fn lt(a: V, b: V) -> bool {
    let (x, y) = (cmp_num(a), cmp_num(b));
    if x == x && y == y { return x < y }
    // 有限の数の文字列表現は '-' か数字で始まる。空文字列や英字で始まる文字列との大小はそれだけで決まる
    if is_num(a) && x.is_finite() && is_str(b) {
        if b == EMPTY { return false }
        if starts_alpha(b) { return true }
    }
    if is_num(b) && y.is_finite() && is_str(a) {
        if a == EMPTY { return true }
        if starts_alpha(a) { return false }
    }
    cmp_ci(view(a, &mut Tmp::new()), view(b, &mut Tmp::new())).is_lt()
}
