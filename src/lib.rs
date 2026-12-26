#![allow(static_mut_refs)]
/// ランタイム関数の番号 (コンパイル時に決まる)
macro_rules! rid { ($n:literal) => {{ const I: u32 = crate::codegen::id($n); I }} }
/// その番号のどれかか
macro_rules! is { ($r:expr, $($n:literal)|+) => {{ let r = $r as u32; $(r == rid!($n))||+ }} }

mod codegen;
mod draw;
mod host;
mod ir;
mod json;
mod list;
mod math;
mod memo;
#[cfg(feature = "native")]
mod native;
mod pen;
mod rt;
mod value;

use ir::HatKind;
use list::List;
use rt::*;
use value::*;

/// デバッグ用: 500ms以上回り続けるループで trap する
pub static mut DEBUG_LOOPS: bool = false;
#[no_mangle]
extern "C" fn debug_loops() { unsafe { DEBUG_LOOPS = true } }
#[no_mangle]
extern "C" fn func_name(i: u32) -> u32 { unsafe { out(NAMES.get(i as usize).cloned().unwrap_or_default().into_bytes()) } }
static mut KEEP_NAMES: bool = false;
#[no_mangle]
extern "C" fn keep_names() { unsafe { KEEP_NAMES = true } }
static mut NAMES: Vec<String> = Vec::new();

static mut OUT: Vec<u8> = Vec::new();
pub fn out(v: Vec<u8>) -> u32 { unsafe { OUT = v; OUT.as_ptr() as u32 } }
#[no_mangle]
extern "C" fn out_len() -> u32 { unsafe { OUT.len() as u32 } }

fn esc(o: &mut String, s: &str) {
    o.push('"');
    for c in s.chars() {
        match c { '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"), c if (c as u32) < 32 => o.push_str(&format!("\\u{:04x}", c as u32)), c => o.push(c) }
    }
    o.push('"');
}

/// project.json をコンパイルし wasm を返す (0=失敗)。table: 関数テーブルの空き位置
#[no_mangle]
extern "C" fn compile(p: u32, n: u32, table: u32) -> u32 {
    rt::init();
    let src = unsafe { std::slice::from_raw_parts(p as *const u8, n as usize) };
    let Some(js) = json::parse(src) else { return 0 };
    unsafe { js_mark(0) }
    if let Some(c) = js.root().get("targets").and_then(|t| t.iter().find(|t| t.get("isStage").map_or(false, |s| s.bool()))).and_then(|t| t.get("comments")) {
        for (_, x) in c.entries() {
            let t = x.get("text").map(|t| t.str()).unwrap_or_default();
            if !t.contains(" // _twconfig_") { continue }
            if let Some(l) = t.lines().find_map(|l| l.strip_suffix(" // _twconfig_")) {
                let l = l.replace("-Infinity", "-1e999").replace("Infinity", "1e999").replace("NaN", "null");
                if let Some(j) = json::parse(l.as_bytes()) { configure(j.root()) }
            }
            break;
        }
    }
    let Some(mut ir) = ir::build(&js, VARS) else { return 0 };
    unsafe { js_mark(1) }
    ir::normalize_all(&mut ir);
    // 複製され得るスプライト
    let mut dynamic = false;
    let mut names = Vec::new();
    for t in 0..ir.targets.len() {
        for b in ir.targets[t].blocks.values() {
            if b.get("opcode").map_or(false, |o| o.str() == "control_create_clone_of") {
                let i = b.get("inputs").and_then(|i| i.get("CLONE_OPTION")).and_then(|x| x.at(1)).filter(|x| x.is_str()).and_then(|x| ir.targets[t].blocks.get(&x.str()));
                match i.and_then(|m| m.get("fields")).and_then(|f| f.get("CLONE_OPTION")).and_then(|f| f.at(0)).map(|x| x.str()) {
                    Some(n) if n == "_myself_" => names.push(ir.targets[t].name.to_string()),
                    Some(n) => names.push(n.to_string()),
                    None => dynamic = true,
                }
            }
        }
    }
    for t in &mut ir.targets { t.cloneable = !t.stage && (dynamic || names.iter().any(|n| *n == t.name)) }
    let an = codegen::analyze(&mut ir);
    unsafe { js_mark(2) }

    let r = rt();
    let mut info = String::from("{\"costumes\":[");
    let mut sounds = String::new();
    let mut nsound = 0;
    let mut order = Vec::new();
    for (ti, t) in ir.targets.iter().enumerate() {
        let j = t.j;
        let mut costumes = Vec::new();
        for c in j.get("costumes").into_iter().flat_map(|l| l.iter()) {
            let id = r.skins.len() as u32;
            r.skins.push(draw::Skin::empty());
            let g = |k: &str| c.get(k).map(|x| x.str().into_owned()).unwrap_or_default();
            let name = g("name");
            if id > 0 { info.push(',') }
            let file = if g("md5ext").is_empty() { format!("{}.{}", g("assetId"), g("dataFormat")) } else { g("md5ext") };
            info.push_str("{\"file\":"); esc(&mut info, &file);
            let f = |k: &str| c.get(k).and_then(|x| x.f64()).filter(|x| x.is_finite()).map_or("null".into(), |x| x.to_string());
            info.push_str(&format!(",\"x\":{},\"y\":{},\"res\":{}}}", f("rotationCenterX"), f("rotationCenterY"), f("bitmapResolution")));
            costumes.push(Costume { key: immortal(string(&name)), name, skin: id });
        }
        let mut snd = Vec::new();
        for s in j.get("sounds").into_iter().flat_map(|l| l.iter()) {
            let g = |k: &str| s.get(k).map(|x| x.str().into_owned()).unwrap_or_default();
            if nsound > 0 { sounds.push(',') }
            esc(&mut sounds, &if g("md5ext").is_empty() { format!("{}.{}", g("assetId"), g("dataFormat")) } else { g("md5ext") });
            snd.push(Sound { key: immortal(string(&g("name"))), id: nsound });
            nsound += 1;
        }
        let vars = ir.vars.iter().filter(|v| v.target == ti as u32).map(|v| (v.off, v.list, v.ty as u32)).collect();
        r.sprites.push(Sprite { name: t.name.to_string(), costumes, sounds: snd, scripts: Vec::new(), by_msg: Vec::new(), clones: Vec::new(), vars, bytes: t.nslots, nedge: 0, by_name: Default::default(), names: Vec::new() });
        order.push(j.get("layerOrder").and_then(|x| x.f64()).unwrap_or(ti as f64));
    }
    let mut npred = 0;
    for h in &ir.hats {
        let s = &mut r.sprites[h.target as usize];
        let msg = if let HatKind::Broadcast(b) = &h.kind { r.msgs.iter().position(|m| m == b).unwrap_or_else(|| { r.msgs.push(b.clone()); r.msgs.len() - 1 }) as u32 } else { u32::MAX };
        let mut pred = 0;
        if h.pred.is_some() { pred = table + ir.funcs.len() as u32 + npred; npred += 1; s.nedge += 1 }
        let kind = match &h.kind {
            HatKind::Flag => HatKind::Flag, HatKind::Key(k) => HatKind::Key(k.clone()), HatKind::Click => HatKind::Click, HatKind::StageClick => HatKind::StageClick,
            HatKind::Backdrop(k) => HatKind::Backdrop(k.clone()), HatKind::Broadcast(k) => HatKind::Broadcast(k.clone()), HatKind::Clone => HatKind::Clone,
            HatKind::EdgeGreater => HatKind::EdgeGreater, HatKind::EdgeTouch => HatKind::EdgeTouch,
        };
        if msg != u32::MAX { while s.by_msg.len() <= msg as usize { s.by_msg.push(Vec::new()) } s.by_msg[msg as usize].push(s.scripts.len() as u32) }
        s.scripts.push(Script { func: h.func, kind, msg, pred, edge: s.nedge.max(1) - 1 });
    }
    for (ti, t) in ir.targets.iter().enumerate() {
        let p = new_target(ti as u32);
        let s = unsafe { &mut *p };
        let g = |k: &str, d: f64| t.j.get(k).and_then(|x| x.f64()).unwrap_or(d);
        if ti > 0 {
            s.x = g("x", 0.0); s.y = g("y", 0.0); s.dir = g("direction", 90.0); s.size = g("size", 100.0);
            s.visible = t.j.get("visible").map_or(1, |x| x.bool() as u32);
            s.draggable = t.j.get("draggable").map_or(false, |x| x.bool());
            s.style = match t.j.get("rotationStyle").map(|x| x.str()).as_deref() { Some("left-right") => 1, Some("don't rotate") => 2, _ => 0 };
        } else { rt::set_tempo_raw(g("tempo", 60.0)) }
        s.volume = g("volume", 100.0);
        let nc = r.sprites[ti].costumes.len() as f64;
        s.costume = g("currentCostume", 0.0).max(0.0).min(nc - 1.0) as i32;
        r.sprites[ti].clones.push(p);
        r.targets.push(p);
        if ti == 0 { r.stage = p }
    }
    let mut idx: Vec<usize> = (0..r.targets.len()).collect();
    idx.sort_by(|&a, &b| order[a].partial_cmp(&order[b]).unwrap());
    for i in idx { r.exec.push(r.targets[i]); if i > 0 { r.draw_order.push(r.targets[i] as usize) } }
    for v in &mut ir.vars {
        let p = r.targets[v.target as usize] as u32 + v.off;
        unsafe {
            if v.list { *(p as *mut List) = List::from_vec(std::mem::take(&mut v.items)) }
            else { *(p as *mut V) = v.init }
        }
        r.vars.push(VarInfo { name: v.name.to_string(), target: v.target, off: v.off, list: v.list, shown: None, id: v.id.to_string() });
    }
    let off = codegen::AttrOff {
        x: std::mem::offset_of!(Target, x) as u32, y: std::mem::offset_of!(Target, y) as u32, dir: std::mem::offset_of!(Target, dir) as u32,
        size: std::mem::offset_of!(Target, size) as u32, volume: std::mem::offset_of!(Target, volume) as u32, costume: std::mem::offset_of!(Target, costume) as u32,
    };
    let env = codegen::Env {
        gc_flag: &raw const GC_FLAG as u32, shadow: &raw const SHADOW_PTR as u32, ret: &raw const RET as u32, args: &raw const memo::ARGS as u32,
        targets: r.targets.iter().map(|&t| t as u32).collect(), off,
    };
    unsafe { js_mark(3) }
    let g = codegen::generate(&ir, &an, &env, table);
    unsafe { js_mark(4) }
    unsafe { if DEBUG_LOOPS || KEEP_NAMES { NAMES = ir.funcs.iter().map(|f| format!("{} / {} warp={}", ir.targets[f.target as usize].name, f.name, f.warp)).collect() } }
    r.slots = g.slots;
    r.table = table;
    info.push_str(&format!("],\"sounds\":[{}],\"vars\":[", sounds));
    for (i, v) in r.vars.iter().enumerate() {
        if i > 0 { info.push(',') }
        info.push_str("["); esc(&mut info, &v.id); info.push(','); esc(&mut info, &v.name); info.push_str(&format!(",{},{}]", v.target, v.list));
    }
    info.push_str("],\"sprites\":[");
    for (i, s) in r.sprites.iter().enumerate() { if i > 0 { info.push(',') } esc(&mut info, &s.name) }
    r.pen.exact = ir.ex.iter().any(|e| matches!(*e, ir::E::Rt(r, _) if is!(r, "touching_color" | "color_touching")));
    r.looks = ir.ex.iter().any(|e| matches!(*e, ir::E::Rt(r, _) if is!(r, "touching" | "touching_color" | "color_touching"))) || ir.st.iter().any(|s| matches!(*s, ir::S::Rt(r, _) if is!(r, "bounce")));
    r.clicks = ir.hats.iter().any(|h| matches!(h.kind, HatKind::Click | HatKind::StageClick));
    // 時計を読んで動く作品か
    let clock = ir.ex.iter().any(|e| matches!(*e, ir::E::Rt(r, _) if is!(r, "timer" | "days2000")));
    info.push_str(&format!("],\"width\":{},\"height\":{},\"fps\":{},\"hq\":{},\"clock\":{clock},\"colors\":{},\"imports\":{},\"funcs\":{},\"monitors\":", r.cfg.hw * 2.0, r.cfg.hh * 2.0, r.cfg.fps, r.cfg.hq, r.pen.exact, codegen::RT.len() + 2, ir.funcs.len() as u32 + npred));
    match js.root().get("monitors") { Some(m) => write_json(&mut info, m), None => info.push_str("[]") }
    info.push('}');
    unsafe { INFO = info }
    out(g.wasm)
}
static mut INFO: String = String::new();
#[no_mangle]
extern "C" fn info() -> u32 { unsafe { out(std::mem::take(&mut INFO).into_bytes()) } }
fn write_json(o: &mut String, j: json::J) {
    match j.n() {
        json::N::Arr(..) => { o.push('['); for (i, x) in j.iter().enumerate() { if i > 0 { o.push(',') } write_json(o, x) } o.push(']') }
        json::N::Obj(..) => { o.push('{'); for (i, (k, x)) in j.entries().filter(|(k, _)| k != "value").enumerate() { if i > 0 { o.push(',') } esc(o, &k); o.push(':'); write_json(o, x) } o.push('}') }
        json::N::Str(..) => esc(o, &j.str()),
        json::N::Null => o.push_str("null"),
        _ => o.push_str(&j.str()),
    }
}

/// 全targetを初期表示状態にする (スキンの大きさが決まった後に呼ぶ)
#[no_mangle]
extern "C" fn ready() { for &t in &rt().targets { update_all(unsafe { &mut *t }) } }

/// 値の列を [ハッシュ, 要約] にする (bench/page.js の short と同じ)
fn digest(o: &mut String, vals: &[V]) {
    let mut h = 0i32;
    let mut pre = String::new();
    let k = 0x9E37_79B1u32 as i32;
    let mut mix = |c: u16| h = (h ^ c as i32).wrapping_mul(k).wrapping_add((h as u32 >> 15) as i32);
    for (j, &v) in vals.iter().enumerate() {
        let mut t = Tmp::new();
        match view(v, &mut t) { Chars::L(s) => for &c in s { mix(c as u16) }, Chars::W(s) => for &c in s { mix(c) } }
        mix(1);
        if j < 6 { if j > 0 { pre.push(',') } pre.extend(to_string(v).chars().take(40)) }
    }
    o.push_str(&format!("[\"{} {}\",", h as u32, vals.len()));
    esc(o, &if vals.len() == 1 { pre } else { format!("#{}: {}", vals.len(), pre) });
    o.push(']');
}
/// 検証用: 全状態の要約をJSONで返す
#[no_mangle]
extern "C" fn dump() -> u32 {
    let r = rt();
    let mut o = String::from("[");
    for (i, &t) in r.targets.iter().enumerate() {
        let t = unsafe { &*t };
        let s = &r.sprites[t.sprite as usize];
        if i > 0 { o.push(',') }
        o.push('['); esc(&mut o, &format!("{}|{}", s.name, t.original)); o.push_str(",{\"@\":");
        let at: Vec<V> = [t.x, t.y, t.dir, t.size, t.costume as f64, t.visible as f64].iter().chain(&t.effects).map(|v| num(*v + 0.0)).collect();
        digest(&mut o, &at);
        for v in &r.vars {
            if v.target != t.sprite { continue }
            o.push(','); esc(&mut o, &v.id); o.push(':');
            let p = t as *const Target as u32 + v.off;
            unsafe { if v.list { digest(&mut o, (*(p as *const List)).items()) } else { digest(&mut o, &[*(p as *const V)]) } }
        }
        o.push_str("}]");
    }
    o.push(']');
    out(o.into_bytes())
}
/// 検証用: 全状態の値そのもの。長いリスト (limit 件を超えるもの) は等間隔に samples 件だけ
/// [[スプライト番号, 本体か, x, y, 向き, 大きさ, コスチューム, 表示, 回転方法, ドラッグ可, 重なり順, 効果 x7, [[変数, 値または [長さ, [値...]]]...]]...]
#[no_mangle]
extern "C" fn dump_all(limit: u32, samples: u32) -> u32 {
    let r = rt();
    let mut o = String::from("[");
    let text = |o: &mut String, v: V| esc(o, &to_string(v));
    for (i, &p) in r.targets.iter().enumerate() {
        let t = unsafe { &*p };
        if i > 0 { o.push(',') }
        o.push_str(&format!("[{},{}", t.sprite, t.original));
        for v in [t.x, t.y, t.dir, t.size] { o.push(','); text(&mut o, num(v)) }
        let layer = r.draw_order.iter().position(|&d| d == p as usize).map_or(-1, |n| n as i32);
        o.push_str(&format!(",{},{},{},{},{}", t.costume, t.visible != 0, t.style, t.draggable, layer));
        for v in t.effects { o.push(','); text(&mut o, num(v)) }
        o.push_str(",[");
        let mut first = true;
        for (k, v) in r.vars.iter().enumerate() {
            if v.target != t.sprite { continue }
            if !first { o.push(',') }
            first = false;
            o.push_str(&format!("[{},", k));
            let at = p as u32 + v.off;
            if v.list {
                let l = unsafe { (*(at as *const List)).items() };
                o.push_str(&format!("[{},[", l.len()));
                let n = if l.len() > limit as usize { samples as usize } else { l.len() };
                let step = l.len() as f64 / n.max(1) as f64;
                for j in 0..n { if j > 0 { o.push(',') } text(&mut o, l[if n == l.len() { j } else { (j as f64 * step) as usize }]) }
                o.push_str("]]");
            } else { text(&mut o, unsafe { *(at as *const V) }) }
            o.push(']');
        }
        o.push_str("]]");
    }
    o.push(']');
    out(o.into_bytes())
}
#[no_mangle]
extern "C" fn trace(on: u32) { rt().trace = on != 0; rt().pen.rest() }
#[no_mangle]
extern "C" fn trace_hash() -> u32 { rt().hash }

fn var_at(i: u32) -> u32 {
    let r = rt();
    let v = &r.vars[i as usize];
    r.targets.iter().find(|&&t| unsafe { (*t).sprite == v.target && (*t).original }).map(|&t| t as u32).unwrap() + v.off
}
/// モニター表示用: 変数の値を文字列で返す
#[no_mangle]
extern "C" fn var_text(i: u32) -> u32 { out(to_string(unsafe { *(var_at(i) as *const V) }).into_bytes()) }
#[no_mangle]
extern "C" fn list_count(i: u32) -> u32 { unsafe { (*(var_at(i) as *const List)).len } }
/// モニター表示用: リストの from 番目 (0始まり) から n 件。\u{1} 区切り
#[no_mangle]
extern "C" fn list_rows(i: u32, from: u32, n: u32) -> u32 {
    let s = unsafe { (*(var_at(i) as *const List)).items() };
    let s = &s[(from as usize).min(s.len())..(from as usize + n as usize).min(s.len())];
    out(s.iter().map(|&x| to_string(x)).collect::<Vec<_>>().join("\u{1}").into_bytes())
}
/// モニター表示用: 変数以外の値。sprite: 番号 (0=ステージ)
#[no_mangle]
extern "C" fn attr_text(sprite: u32, kind: u32) -> u32 {
    let r = rt();
    let t = r.sprites[sprite as usize].clones[0] as u32;
    let s = unsafe { &*(t as *const Target) };
    let r = |n: f64| num(math::round(n * 100.0) / 100.0);
    out(to_string(match kind {
        0 => r(s.x), 1 => r(s.y), 2 => r(s.dir), 3 => r(s.size), 4 => r(s.volume), 5 => num(s.costume as f64 + 1.0),
        6 => costume_name(t), 7 => answer(), 8 => r(timer()), 9 => r(tempo()), 10 => username(), _ => r(loudness()),
    }).into_bytes())
}
/// 0/1: 表示状態を変更済み, 2: 変更なし
#[no_mangle]
extern "C" fn var_shown(i: u32) -> u32 { rt().vars[i as usize].shown.map_or(2, |b| b as u32) }
/// スライダーからの書き込み (数値に限る。型の解析が前提にしている)
#[no_mangle]
extern "C" fn set_var(i: u32, p: u32, n: u32) {
    let r = rt();
    let v = &r.vars[i as usize];
    let x = ir::normalize(text_in(p, n), false, true);
    unsafe { *((r.targets[v.target as usize] as u32 + v.off) as *mut V) = x }
}
