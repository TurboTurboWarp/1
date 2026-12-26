//! 外側のエディター (scratch-gui 等) とつなぐための読み書き。実行中の状態の写し取りと、外からの変更の反映。
//! どれも step の合間に呼ぶこと。
use crate::list::List;
use crate::rt::*;
use crate::value::*;
use crate::{esc, out};

/// state() の1件の長さ。並びは web/host.js の STATE と揃える
const ROW: usize = 32;
static mut ROWS: Vec<f64> = Vec::new();

fn target(t: u32) -> &'static mut Target { unsafe { &mut *(t as *mut Target) } }

/// スプライトの状態を f64 の列で返す。all: クローンも含める。件数は state_count
#[no_mangle]
extern "C" fn state(all: u32) -> u32 {
    let r = rt();
    let mut o = unsafe { std::mem::take(&mut ROWS) };
    o.clear();
    // 描画順は全件が要るときだけ調べる
    let layer: std::collections::HashMap<usize, usize> = if all != 0 { r.draw_order.iter().enumerate().map(|(i, &p)| (p, i)).collect() } else { Default::default() };
    for &p in &r.targets {
        let t = unsafe { &*p };
        if all == 0 && !t.original { continue }
        let n = o.len();
        o.extend([p as u32 as f64, t.sprite as f64, t.original as u32 as f64, t.x, t.y, t.dir, t.size, t.volume, t.costume as f64, t.visible as f64, t.style as f64, t.draggable as u32 as f64]);
        o.push(layer.get(&(p as usize)).map_or(-1.0, |&i| i as f64));
        o.extend(t.effects);
        let k = &t.pen.settled();
        o.extend([k.down as u32 as f64, k.hue, k.sat, k.bri, k.tra, k.shade, k.size]);
        o.extend(k.rgba());
        o.push(t.bubble.think as u32 as f64);
        debug_assert!(o.len() - n == ROW);
    }
    unsafe { ROWS = o; ROWS.as_ptr() as u32 }
}
#[no_mangle]
extern "C" fn state_count() -> u32 { unsafe { (ROWS.len() / ROW) as u32 } }
/// 吹き出しの文字列 (無ければ空)
#[no_mangle]
extern "C" fn bubble_text(t: u32) -> u32 { out(to_string(target(t).bubble.text).into_bytes()) }

/// エディターからの変更。kind: 0 x, 1 y, 2 向き, 3 大きさ, 4 表示, 5 回転方法, 6 ドラッグ可, 7 コスチューム, 8 音量
#[no_mangle]
extern "C" fn set_state(t: u32, kind: u32, v: f64) {
    let s = target(t);
    match kind {
        0 => goto_raw(t, v, s.y),
        1 => goto_raw(t, s.x, v),
        2 => set_dir(t, v),
        3 => set_size(t, v),
        4 => set_visible(t, (v != 0.0) as i32),
        5 => rotation_style(t, v),
        6 => drag_mode(t, (v != 0.0) as i32),
        7 => { set_costume(t, num(v + 1.0)) }
        _ => s.volume = v.max(0.0).min(100.0),
    }
}

fn json(o: &mut String, v: V) {
    if is_num(v) {
        let n = f(v);
        // JSON に無い数は文字列で渡す (Scratch の演算では同じ意味になる)
        if n == 0.0 && n.is_sign_negative() { o.push_str("-0") }
        else if n.is_finite() { o.push_str(&to_string(v)) }
        else { esc(o, &to_string(v)) }
    } else if v == TRUE { o.push_str("true") }
    else if v == FALSE { o.push_str("false") }
    else { esc(o, &to_string(v)) }
}
/// 変数・リストの中身を型を保った JSON で返す。t: 対象 (0 なら元のスプライト)
#[no_mangle]
extern "C" fn var_json(i: u32, t: u32) -> u32 {
    let at = if t == 0 { crate::var_at(i) } else { t + rt().vars[i as usize].off };
    let mut o = String::new();
    if rt().vars[i as usize].list {
        o.push('[');
        for (k, &v) in unsafe { (*(at as *const List)).items() }.iter().enumerate() { if k > 0 { o.push(',') } json(&mut o, v) }
        o.push(']');
    } else { json(&mut o, unsafe { *(at as *const V) }) }
    out(o.into_bytes())
}
/// リストが前回から変わったかを見分けるための値。文字列は番地で比べるので、GC で番地が使い回されたら変わったとみなす
#[no_mangle]
extern "C" fn list_stamp(i: u32) -> f64 {
    let l = unsafe { (*(crate::var_at(i) as *const List)).items() };
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ l.len() as u64;
    let mut heap = false;
    for &v in l { heap |= tag(v) == T_HEAP; h = (h ^ v).wrapping_mul(0x9E37_79B9_7F4A_7C15); h ^= h >> 32 }
    if heap { h = (h ^ gc_count() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) }
    (h >> 11) as f64
}
/// 「表示する/隠す」が前回の呼び出しの後に行われたか。0/1: 隠す/表示, 2: 無し
#[no_mangle]
extern "C" fn take_shown(i: u32) -> u32 { rt().vars[i as usize].shown.take().map_or(2, |b| b as u32) }
/// その位置に見えているスプライト (無ければステージ)
#[no_mangle]
extern "C" fn pick_at(x: f64, y: f64) -> u32 { pick_target(x, y) as u32 }
/// ペン画面の画素を外から書き換えたときに呼ぶ
#[no_mangle]
extern "C" fn pen_touched() { rt().pen.touched(); add_flags(true, true) }
/// 1: 画面に出さない step のペンは、できるだけ描かない。ペン画面を外から読む前には pen_show を呼ぶこと
#[no_mangle]
extern "C" fn pen_lazy(on: u32) { let p = &mut rt().pen; p.show(); p.lazy = on != 0 }
#[no_mangle]
extern "C" fn pen_show() { rt().pen.show() }
/// 高品質ペン: ペン画面の画素数が変わったときに呼ぶ
#[no_mangle]
extern "C" fn pen_resize(w: u32, h: u32) {
    let p = &mut rt().pen_skin;
    if p.iw == w as i32 && p.ih == h as i32 { return }
    if p.px != 0 { free(p.px, (p.iw * p.ih * 4) as u32); p.px = 0 }
    p.iw = w as i32; p.ih = h as i32;
    rt().pen.touched();
    if rt().flags.pen_used { add_flags(false, true) }
}
#[no_mangle]
extern "C" fn clone_count() -> u32 { let r = rt(); r.targets.iter().filter(|&&t| unsafe { !(*t).original }).count() as u32 }

pub static mut LOOP_LIMIT: f64 = 0.0;
pub static mut LOOP_TICKS: u32 = 0;
/// compile の前に呼ぶ。1ステップが ms を超えても終わらないループがあれば trap する (0: 見張らない)
#[no_mangle]
extern "C" fn guard_loops(ms: f64) { unsafe { LOOP_LIMIT = ms } }
