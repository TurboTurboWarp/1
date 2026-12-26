// FastWarp の計測台 (engine/tools/conform/replay-page.js) に ttw をつなぐ。
// 時間の計り方・時計・乱数・入力の順番・状態のハッシュは、全てあちらのものをそのまま使う
import {Player} from '../web/player.js';
import {NativeCore} from '../web/native.js';
import {Renderer} from '../web/render.js';

// ペン画面へ描く命令 (WebGL) の時間。あちらの計測台は、FastWarp のペンの描画をスクリプトの時間に入れない
let drawn = 0, depth = 0;
for (const k of ['penLines', 'penStamps', 'penClear', 'penAgain']) {
    const f = Renderer.prototype[k];
    Renderer.prototype[k] = function (...a) {
        if (depth) return f.apply(this, a);
        const t = performance.now();
        depth++;
        try { return f.apply(this, a); } finally { depth--; drawn += performance.now() - t; }
    };
}

const KEYS = {
    ' ': 'space', ArrowLeft: 'left arrow', ArrowUp: 'up arrow', ArrowRight: 'right arrow', ArrowDown: 'down arrow', Enter: 'enter', Backspace: 'backspace', Delete: 'delete',
    Shift: 'shift', CapsLock: 'caps lock', ScrollLock: 'scroll lock', Control: 'control', Escape: 'escape', Insert: 'insert', Home: 'home', End: 'end', PageUp: 'page up', PageDown: 'page down'
};
const STYLES = ['all around', 'left-right', "don't rotate"], EFFECTS = ['color', 'fisheye', 'whirl', 'pixelate', 'mosaic', 'brightness', 'ghost'];
const LONG = 10000, SAMPLES = 1000;

/** Replay.seed と同じ初期値 (あちらは d を足してから使い、ttw は使ってから足す) */
const seeded = s => {
    let a = 0x9e3779b9, b = 0x243f6a88, c = 0xb7e15162, d = s >>> 0;
    for (let i = 0; i < 16; i++) { let t = (a + b) | 0; a = b ^ (b >>> 9); b = (c + (c << 3)) | 0; c = (c << 21) | (c >>> 11); d = (d + 1) | 0; t = (t + d) | 0; c = (c + t) | 0; a >>>= 0; b >>>= 0; c >>>= 0; d >>>= 0; }
    return [a, b, c, (d + 1) >>> 0];
};

window.ref = {
    async load (id, {rehearse = 0, native} = {}) {
        const at = `/corpus/${id}/`, json = new Uint8Array(await (await fetch(at + 'project.json')).arrayBuffer());
        const files = new Map([['project.json', json]]), names = new Set();
        for (const t of JSON.parse(new TextDecoder().decode(json)).targets) for (const a of [...t.costumes, ...t.sounds]) names.add(a.md5ext || `${a.assetId}.${a.dataFormat}`);
        // 一度に千以上取りに行くと、Chrome が ERR_INSUFFICIENT_RESOURCES で断る
        const rest = [...names];
        await Promise.all(Array.from({length: 64}, async () => { for (let n; n = rest.pop();) { const r = await fetch(`${at}assets/${n}`); if (r.ok) files.set(n, new Uint8Array(await r.arrayBuffer())); } }));
        const module = await WebAssembly.compileStreaming(fetch('/ttw/dist/ttw.wasm'));
        const p = this.player = await Player.load(module, files, document.querySelector('canvas'), {audio: false, rehearse, Core: native && NativeCore, host: {
            native, js_now: () => Date.now()
        }});
        await p.rehearsal;
        return {};
    },
    /** 計測台が動かす相手を作る */
    prepare (recording, apart) {
        const {Replay} = window, p = this.player, {rt} = p, {vars, sprites} = p.core.info;
        Replay.install();
        Replay.timers.clear();
        document.querySelector('canvas').style.visibility = 'hidden';
        rt.seed_short(...seeded(1));
        rt.set_turbo(1);
        rt.drag_by_hand();
        if (window.memoCheck) rt.memo_check(1);
        let down = false;
        const mouse = {press: null, id: 0, start: null, sprite: null};
        const ctx = {kind: 'ttw', interval: 1000 / (recording.framerate || 30), drawInsideMs: 0, frame: 0, trace: [], steps: [], runtime: {step: () => p.step()}};
        const dump = () => JSON.parse(p.core.text(rt.dump_all(LONG, SAMPLES)));
        const startDrag = (x, y) => {
            const id = rt.drag_start(x, y);
            if (!id) return;
            const [px, py] = new Float64Array(p.core.memory.buffer, rt.drag_at(id) >>> 0, 2);
            Object.assign(mouse, {id, start: {x, y}, sprite: {x: px, y: py}});
        };
        ctx.apply = e => {
            if (e.type === 'mouse') e = {...e, ...through(p, e)};
            switch (e.type) {
            case 'greenFlag': return p.greenFlag();
            case 'stop': return p.stop();
            case 'key': { const k = KEYS[e.key] || ([...e.key].length === 1 ? e.key : null); return k && p.key(k, e.down); }
            case 'wheel': return rt.on_wheel(e.dy);
            case 'answer': return p.answer(String(e.text));
            case 'variable': { const i = vars.findIndex(v => v[0] === e.id && (e.target === null ? v[2] === 0 : sprites[v[2]] === e.target)); return i >= 0 && rt.set_var(i, ...p.core.send(String(e.value))); }
            case 'mouse':
                if (!('down' in e)) {
                    if (mouse.press && !mouse.id) {
                        if (Math.hypot(e.x - mouse.press.x, e.y - mouse.press.y) > Replay.DRAG_DISTANCE) { startDrag(e.x, e.y); mouse.press = null; }
                    } else if (mouse.id) rt.drag_to(mouse.id, e.x - mouse.start.x + mouse.sprite.x, e.y - mouse.start.y + mouse.sprite.y);
                    return p.mouse(e.x, e.y, down);
                }
                if (e.down) { if (!e.button) mouse.press = {x: e.x, y: e.y, frame: ctx.frame}; } else mouse.press = null;
                // 掴んで動かした後に離しても、クリックにはならない
                if (!e.down && mouse.id) { p.mouse(e.x, e.y, down); rt.on_mouse(...clamp(p, e.x, e.y), 0, 0); rt.drag_end(mouse.id); mouse.id = 0; } else p.mouse(e.x, e.y, e.down);
                down = !!e.down;
            }
        };
        ctx.mouseHold = () => {
            if (mouse.press && !mouse.id && ctx.frame - mouse.press.frame >= Math.ceil(Replay.DRAG_HOLD_MS / ctx.interval)) { startDrag(mouse.press.x, mouse.press.y); mouse.press = null; }
        };
        // 周回の数を録画に合わせる
        ctx.beginFrame = n => rt.set_passes(n);
        ctx.passesOf = () => rt.passes();
        ctx.drawTarget = ctx.finishGpu = () => {};
        // 確認点ごとの、ペンの描画の時間
        const marks = this.marks = {}, zero = drawn;
        Object.defineProperty(ctx, 'drawInsideMs', {get: () => (apart ? drawn - zero : 0), set () {}});
        ctx.stateText = () => (marks[ctx.frame + 1] = drawn - zero, Replay.stateText(dump().map(([s, original, x, y, direction, size, costume, visible, style, draggable, layer, ...rest]) => {
            const variables = [], lists = [];
            for (const [i, v] of rest[7]) {
                if (!Array.isArray(v)) { variables.push([vars[i][1], v]); continue; }
                const [n, items] = v;
                if (n > LONG) { const l = {length: n}, step = n / SAMPLES; items.forEach((x, j) => { l[Math.floor(j * step)] = x; }); lists.push([vars[i][1], l]); } else lists.push([vars[i][1], items]);
            }
            return {stage: s === 0, original, name: s === 0 ? 'Stage' : sprites[s], x: +x, y: +y, direction: +direction, size: +size, costume, visible, rotationStyle: STYLES[style], draggable, layer,
                effects: Object.fromEntries(EFFECTS.map((k, i) => [k, +rest[i]])), variables, lists};
        })));
        p.mouse(0, 0, false);
        window.__replayContext = ctx;
        return true;
    }
};
// TurboWarp には画面の座標で渡り、そこから計算し直される。丸めの境目が変わるので同じ式を通す
const through = (p, {x, y}) => { const W = p.width, H = p.height; return {x: W * ((x + W / 2) / W - .5), y: -H * ((H / 2 - y) / H - .5)}; };
const clamp = (p, x, y) => { const w = p.width / 2, h = p.height / 2; return [Math.max(-w, Math.min(w, x)), Math.max(-h, Math.min(h, y))]; };
window.ready = true;
