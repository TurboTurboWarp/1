#![allow(static_mut_refs)]
mod codegen;
mod draw;
mod ir;
mod json;
mod list;
mod math;
mod rt;
mod value;

use ir::HatKind;
use list::List;
use rt::*;
use value::*;

static mut OUT: Vec<u8> = Vec::new();
fn out(v: Vec<u8>) -> u32 { unsafe { OUT = v; OUT.as_ptr() as u32 } }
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
    // 区別できない範囲で文字列を数値へ
    if !ir.dyn_key && !ir.num_names {
        let frac = !ir.dyn_say;
        for v in &mut ir.vars {
            if v.list { for x in &mut v.items { *x = ir::normalize(*x, frac) } } else { v.init = ir::normalize(v.init, frac) }
        }
    }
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
            costumes.push(Costume { name, skin: id });
        }
        let mut snd = Vec::new();
        for s in j.get("sounds").into_iter().flat_map(|l| l.iter()) {
            let g = |k: &str| s.get(k).map(|x| x.str().into_owned()).unwrap_or_default();
            if nsound > 0 { sounds.push(',') }
            esc(&mut sounds, &if g("md5ext").is_empty() { format!("{}.{}", g("assetId"), g("dataFormat")) } else { g("md5ext") });
            snd.push(Sound { name: g("name"), id: nsound });
            nsound += 1;
        }
        let vars = ir.vars.iter().filter(|v| v.target == ti as u32).map(|v| (v.off, v.list, v.ty as u32)).collect();
        r.sprites.push(Sprite { name: t.name.to_string(), costumes, sounds: snd, scripts: Vec::new(), by_msg: Vec::new(), clones: Vec::new(), vars, bytes: t.nslots, nedge: 0 });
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
            if v.list { let l = &mut *(p as *mut List); l.reserve(v.items.len()); l.len = v.items.len() as u32; l.items_mut().copy_from_slice(&v.items) }
            else { *(p as *mut V) = v.init }
        }
        r.vars.push(VarInfo { name: v.name.to_string(), target: v.target, off: v.off, list: v.list, shown: None, id: v.id.to_string() });
    }
    let off = codegen::AttrOff {
        x: std::mem::offset_of!(Target, x) as u32, y: std::mem::offset_of!(Target, y) as u32, dir: std::mem::offset_of!(Target, dir) as u32,
        size: std::mem::offset_of!(Target, size) as u32, volume: std::mem::offset_of!(Target, volume) as u32, costume: std::mem::offset_of!(Target, costume) as u32,
    };
    let env = codegen::Env {
        gc_flag: &raw const GC_FLAG as u32, shadow: &raw const SHADOW_PTR as u32, ret: &raw const RET as u32,
        targets: r.targets.iter().map(|&t| t as u32).collect(), off,
    };
    let g = codegen::generate(&ir, &an, &env, table);
    r.slots = g.slots;
    r.table = table;
    info.push_str(&format!("],\"sounds\":[{}],\"vars\":[", sounds));
    for (i, v) in r.vars.iter().enumerate() {
        if i > 0 { info.push(',') }
        info.push_str("["); esc(&mut info, &v.id); info.push(','); esc(&mut info, &v.name); info.push_str(&format!(",{},{}]", v.target, v.list));
    }
    info.push_str(&format!("],\"width\":{},\"height\":{},\"fps\":{},\"hq\":{},\"funcs\":{},\"monitors\":", r.cfg.hw * 2.0, r.cfg.hh * 2.0, r.cfg.fps, r.cfg.hq, ir.funcs.len() as u32 + npred));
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
        json::N::Obj(..) => { o.push('{'); for (i, (k, x)) in j.entries().enumerate() { if i > 0 { o.push(',') } esc(o, &k); o.push(':'); write_json(o, x) } o.push('}') }
        json::N::Str(..) => esc(o, &j.str()),
        json::N::Null => o.push_str("null"),
        _ => o.push_str(&j.str()),
    }
}

/// 全targetを初期表示状態にする (スキンの大きさが決まった後に呼ぶ)
#[no_mangle]
extern "C" fn ready() { for &t in &rt().targets { update_all(unsafe { &mut *t }) } }

fn put_val(o: &mut String, v: V) {
    if is_num(v) { o.push('n') } else if is_str(v) { o.push('s') } else { o.push('b') }
    o.push_str(&to_string(v));
    o.push('\u{1}');
}
/// 検証用: 全状態を文字列にする
#[no_mangle]
extern "C" fn dump() -> u32 {
    let r = rt();
    let mut o = String::new();
    for &t in &r.targets {
        let t = unsafe { &*t };
        let s = &r.sprites[t.sprite as usize];
        o.push_str(&format!("\u{2}{}|{}|", s.name, t.original));
        for v in [t.x, t.y, t.dir, t.size, t.costume as f64, t.visible as f64].iter().chain(&t.effects) { put_val(&mut o, num(*v + 0.0)) }
        for v in &r.vars {
            if v.target != t.sprite { continue }
            o.push('\u{3}'); o.push_str(&v.id); o.push('\u{4}');
            let p = t as *const Target as u32 + v.off;
            unsafe { if v.list { for &x in (*(p as *const List)).items() { put_val(&mut o, x) } } else { put_val(&mut o, *(p as *const V)) } }
        }
    }
    out(o.into_bytes())
}
#[no_mangle]
extern "C" fn trace(on: u32) { rt().trace = on != 0 }
#[no_mangle]
extern "C" fn trace_hash() -> u32 { rt().hash }

/// モニター表示用: 変数の値を文字列で返す。リストは \u{1} 区切り
#[no_mangle]
extern "C" fn var_text(i: u32) -> u32 {
    let r = rt();
    let v = &r.vars[i as usize];
    let p = r.targets.iter().find(|&&t| unsafe { (*t).sprite == v.target && (*t).original }).map(|&t| t as u32).unwrap() + v.off;
    unsafe {
        let s = if v.list { (*(p as *const List)).items().iter().map(|&x| to_string(x)).collect::<Vec<_>>().join("\u{1}") } else { to_string(*(p as *const V)) };
        out(s.into_bytes())
    }
}
/// 0/1: 表示状態を変更済み, 2: 変更なし
#[no_mangle]
extern "C" fn var_shown(i: u32) -> u32 { rt().vars[i as usize].shown.map_or(2, |b| b as u32) }
/// クラウド変数などの外部書き込み
#[no_mangle]
extern "C" fn set_var(i: u32, p: u32, n: u32) {
    let r = rt();
    let v = &r.vars[i as usize];
    let s = unsafe { std::slice::from_raw_parts(p as *const u8, n as usize) };
    let x = ir::normalize(string(&String::from_utf8_lossy(s)), true);
    unsafe { *((r.targets[v.target as usize] as u32 + v.off) as *mut V) = x }
}
