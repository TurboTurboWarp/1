// 同じ仮想時計・同じ乱数・同じ入力で TurboWarp / ttw を動かし、時間と状態を返す。
import {unzip} from '../web/sb3.js';
import {Player} from '../web/player.js';
import {warmUp} from '../web/warmup.js';
import {NativeCore} from '../web/native.js';

const RealDate = Date, realNow = () => performance.now();
let FRAME = 1000 / 30;
const EPOCH = 1700000000000;
let now = EPOCH;
class VDate extends RealDate { constructor (...a) { if (a.length) super(...a); else super(now); } static now () { return now; } }

// src/rt.rs の sfc32 と同じ
const S = new Uint32Array(4);
const next = () => {
    const t = (S[0] + S[1] + S[3]) >>> 0;
    S[3]++; S[0] = S[1] ^ (S[1] >>> 9); S[1] = S[2] + (S[2] << 3); S[2] = ((S[2] << 21) | (S[2] >>> 11)) + t;
    return t;
};
const seed = () => { S.set([1, 2, 3, 4]); for (let i = 0; i < 12; i++) next(); };
const random = () => { const a = next() >>> 5, b = next() >>> 6; return (a * 67108864 + b) / 9007199254740992; };

// 「1回の経過時間取得 = 1ms」とみなし、1フレーム内の周回数を両者で揃える
let ticks = 0;
const elapsed = start => (start ? (ticks = 0) : ticks++);

/** 入力の台本 */
const script = (f, mouse, key) => {
    if (f === 20) mouse(0, 0, true); if (f === 22) mouse(0, 0, false);
    if (f === 30) key(' ', true); if (f === 33) key(' ', false);
    if (f === 40) key('ArrowUp', true); if (f === 70) key('ArrowUp', false);
    if (f === 50) mouse(60, 30, false);
    if (f === 60) key('ArrowRight', true); if (f === 80) key('ArrowRight', false);
    if (f === 75) mouse(-100, -50, true); if (f === 78) mouse(-100, -50, false);
};
const NAMES = {' ': 'space', ArrowUp: 'up arrow', ArrowRight: 'right arrow'};
const CHECK = [1, 3, 10, 25, 50, 75, 100, 150, 200, 300, 500];

// 文字列列のハッシュ (src/lib.rs の dump と同じ)
const short = (n, get) => {
    let h = 0, pre = '';
    for (let j = 0; j < n; j++) {
        const s = get(j);
        for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 0x9E3779B1) + (h >>> 15) | 0;
        h = Math.imul(h ^ 1, 0x9E3779B1) + (h >>> 15) | 0;
        if (j < 6) pre += (j ? ',' : '') + s.slice(0, 40);
    }
    return [`${h >>> 0} ${n}`, n === 1 ? pre : `#${n}: ${pre}`];
};
const b64 = u => { let s = ''; for (let i = 0; i < u.length; i += 32768) s += String.fromCharCode(...u.subarray(i, i + 32768)); return btoa(s); };
export const load = async id => unzip(new Uint8Array(await (await fetch(new URL(`../projects/${id}.sb3`, import.meta.url))).arrayBuffer()));

const loop = async (frames, budget, {step, draw, mouse, key, dump, trace, settle, stop}) => {
    const checks = {}, times = [], rounds = [];
    // 待ち時間の後は CPU のクロックが下がっている。両者とも同じ状態から測り始める
    for (const t = realNow(); realNow() - t < 50;);
    let total = 0, f = 0;
    for (f = 1; f <= frames && total < budget && !(stop && stop()); f++) {
        now = EPOCH + f * FRAME;
        if (settle) await settle();
        script(f, mouse, key);
        const t = realNow();
        step();
        const d = realNow() - t;
        total += d; times.push(+d.toFixed(3)); rounds.push(ticks);
        if (draw) draw();
        if (dump && (CHECK.includes(f) || f === frames)) checks[f] = {trace: trace(), state: dump()};
        if (f % 20 === 0) await new Promise(r => { const m = new MessageChannel(); m.port1.onmessage = r; m.port2.postMessage(0); });
    }
    if (dump && !checks[f - 1]) checks[f - 1] = {trace: trace(), state: dump()};
    return {frames: f - 1, total, times, checks, rounds};
};

/** TurboWarp で作品を開く */
export const openReference = async (files, canvas) => {
    const {VirtualMachine, RenderWebGL, ScratchStorage, BitmapAdapter, loadFonts} = window.Reference;
    await loadFonts(); // TurboWarp の画面と同じく、フォントを先に読み込む
    const vm = new VirtualMachine();
    const storage = new ScratchStorage();
    storage.addHelper({load: (type, assetId, format) => {
        const d = files.get(`${assetId}.${format}`);
        return Promise.resolve(d ? storage.createAsset(type, format, d, assetId) : null);
    }}, 200);
    vm.attachStorage(storage);
    vm.attachRenderer(new RenderWebGL(canvas));
    vm.attachV2BitmapAdapter(new BitmapAdapter());
    const rt = vm.runtime;
    // ttw のコンパイル時間は JSON の解析を含むので、同じ範囲で比べられるよう測っておく
    const p0 = realNow(), json = JSON.parse(new TextDecoder().decode(files.get('project.json')));
    const parse = realNow() - p0;
    await vm.loadProject(json);
    for (let i = 0; i < 500 && rt.renderer._allSkins.some(k => k && k._svgImage && !k._svgImageLoaded && k._size[0] && k._size[1]); i++) await new Promise(r => setTimeout(r, 20));
    return {vm, rt, parse, W: rt.stageWidth, H: rt.stageHeight};
};

window.runReference = async (id, {frames, budget, verify, shot, recorder}) => {
    const canvas = document.getElementById('c');
    const {vm, rt, parse, W, H} = await openReference(await load(id), canvas);
    rt.renderer.resize(W, H);
    FRAME = 1000 / (rt.frameLoop.framerate || 60);
    rt.currentStepTime = FRAME;
    // 仮想時間
    window.Date = VDate; Math.random = random;
    now = EPOCH;
    const timers = [];
    let tid = 0;
    const realTimeout = window.setTimeout, realClear = window.clearTimeout;
    window.setTimeout = (fn, ms = 0) => { timers.push({at: now + ms, fn, id: ++tid}); return tid; };
    window.clearTimeout = i => { const k = timers.findIndex(t => t.id === i); if (k >= 0) timers.splice(k, 1); };
    rt.sequencer.timer = {start () { elapsed(1); }, timeElapsed: () => elapsed(0)};
    const h = new Float64Array(1), hu = new Uint32Array(h.buffer);
    let th = 0;
    const plog = [];
    const add = n => { if (shot && plog.length < 2e6) plog.push(n + 0); h[0] = n + 0; for (const w of hu) { th = Math.imul(th ^ w, 0x9E3779B1); th = (th << 13) | (th >>> 19); } };
    const r = rt.renderer;
    if (verify) {
        const line = (a, x0, y0, x1, y1) => { [x0, y0, x1, y1, a.diameter, ...a.color4f].forEach(add); };
        const pl = r.penLine, pp = r.penPoint, pc = r.penClear, ps = r.penStamp;
        r.penLine = function (s, a, x0, y0, x1, y1) { line(a, x0, y0, x1, y1); return pl.apply(this, arguments); };
        r.penPoint = function (s, a, x, y) { line(a, x, y, x, y); return pp.apply(this, arguments); };
        r.penClear = function () { add(-1); return pc.apply(this, arguments); };
        r.penStamp = function (s, d) {
            const t = rt.targets.find(q => q.drawableID === d);
            [-2, t.x, t.y, t.size, r._allDrawables[d]._direction, t.currentCostume].forEach(add);
            return ps.apply(this, arguments);
        };
    }
    recorder?.start(r);
    const tlog = window.tlog = [];
    if (shot) { const q = r.isTouchingColor; r.isTouchingColor = function (d, c, m) { const v = q.apply(this, arguments); const t = rt.targets.find(t => t.drawableID === d); tlog.push(t.currentCostume * 1e13 + (t.x + 300 | 0) * 1e10 + (t.y + 300 | 0) * 1e7 + c[0] * 65536 * 2 / 10 + c[1] * 256 + c[2] + (v ? .5 : 0)); return v; }; }
    const draw = r.draw; r.draw = () => {};
    seed();
    const t0 = realNow();
    vm.greenFlag();
    const compile = realNow() - t0;
    const res = await loop(frames, budget, {
        step: () => rt._step(),
        draw: () => { if (recorder) recorder.frame(() => draw.call(r)); else if (shot && !window.nodraw) draw.call(r); else { r.dirty = false; r._doExitDrawRegion(); } },
        stop: () => recorder?.full(),
        settle: async () => {
            for (const t of timers.filter(t => t.at <= now)) { timers.splice(timers.indexOf(t), 1); t.fn(); }
            await null; await null; await null; await null;
        },
        mouse: (x, y, isDown) => rt.ioDevices.mouse.postData({x: x + W / 2, y: H / 2 - y, canvasWidth: W, canvasHeight: H, isDown}),
        key: (key, isDown) => rt.ioDevices.keyboard.postData({key, isDown}),
        trace: () => th >>> 0,
        dump: verify && (() => rt.targets.map(t => {
            const o = {};
            const at = [t.x, t.y, t.direction, t.size, t.currentCostume, t.visible ? 1 : 0, ...['color', 'fisheye', 'whirl', 'pixelate', 'mosaic', 'brightness', 'ghost'].map(k => t.effects[k])].map(v => String(v + 0));
            o['@'] = short(at.length, i => at[i]);
            for (const v of Object.values(t.variables)) if (v.type !== 'broadcast_msg') o[v.id] = v.type === 'list' ? short(v.value.length, i => String(v.value[i])) : short(1, () => String(v.value));
            return [`${t.sprite.name}|${t.isOriginal}`, o];
        }))
    });
    window.setTimeout = realTimeout; window.clearTimeout = realClear;
    if (shot) { const k = r._allSkins.find(k => k && k.constructor.name && k._silhouettePixels !== undefined && k._framebuffer); if (k) { k._silhouetteDirty = true; k.updateSilhouette(); res.pen = b64(k._silhouettePixels); } }
    if (shot) { r.dirty = true; draw.call(r); res.shot = canvas.toDataURL(); }
    res.tlog = tlog.slice(0, 3000000);
    if (shot) res.plog = plog.join();
    const names = {};
    for (const t of rt.targets) for (const v of Object.values(t.variables)) names[v.id] = v.name;
    const skins = rt.targets.filter(t => t.isOriginal).flatMap(t => t.sprite.costumes.map(c => { const k = r._allSkins[c.skinId]; return [t.sprite.name + '/' + c.name + '.' + c.dataFormat, ...k.size, k.rotationCenter[0], k.rotationCenter[1]]; }));
    return {...res, compile, parse, names, skins};
};

window.runTtw = async (id, {frames, budget, verify, shot, warm, rehearse, recorder, native}) => {
    const files = await load(id);
    const canvas = document.getElementById('c');
    const module = await WebAssembly.compileStreaming(fetch(new URL('../dist/ttw.wasm', import.meta.url)));
    if (warm) await warmUp(module);
    now = EPOCH;
    const tlog = [], plog = [];
    const p = await Player.load(module, files, canvas, {audio: false, rehearse, Core: native && NativeCore, host: {
        native, js_now: () => now, js_elapsed: elapsed, js_debug: (at, n) => { if (at) { if (!shot) return; const [x, y, , k, r, g, b, v] = p.core.text(at, n).split(',').slice(-8).map(Number); tlog.push(k * 1e13 + (x + 300 | 0) * 1e10 + (y + 300 | 0) * 1e7 + r * 65536 * 2 / 10 + g * 256 + b + (v ? .5 : 0)); } else if (plog.length < 2e6) plog.push(n); }, js_trace: n => { if (plog.length < 2e6) plog.push(n); },
        js_date: k => { const d = new VDate(); return [d.getFullYear(), d.getMonth() + 1, d.getDate(), d.getDay() + 1, d.getHours(), d.getMinutes(), d.getSeconds()][k]; }
    }});
    if (native?.swap) {
        // 検証用: swap フレームごとに V8 と機械語を入れ替える。どちらからどちらへも、ステップの境目ならいつでも移れる
        const c = p.core;
        let k = 0;
        c.step = () => (Math.floor(k++ / native.swap) % 2 ? NativeCore.prototype.step.call(c) : c.fallback.step());
    }
    recorder?.start(p);
    const r0 = realNow();
    await p.rehearsal;
    const rehearsed = realNow() - r0;
    const {rt} = p;
    FRAME = 1000 / p.core.info.fps;
    canvas.width = p.width; canvas.height = p.height;
    p.fitPen();
    if (window.memoRange) rt.memo_range(...window.memoRange);
    if (window.memoCheck) rt.memo_check(1);
    rt.seed(1, 2, 3, 4);
    rt.trace(verify ? 1 : 0);
    p.greenFlag();
    const res = await loop(frames, budget, {
        step: () => p.step(),
        draw: () => { if (recorder) recorder.frame(() => p.draw()); else if (shot && !window.nodraw) p.draw(); },
        mouse: (x, y, d) => p.mouse(x, y, d),
        key: (k, d) => p.key(NAMES[k] || k, d),
        // 録画では間を置かずに回すので、実際の表示なら次のフレームまでに届いている GPU の答えを待つ
        settle: (recorder || shot) && (async () => { const {gl, calm} = p.renderer; for (let i = 0; calm && i < 50 && (calm.busy ? !gl.getQueryParameter(calm.query, gl.QUERY_RESULT_AVAILABLE) : calm.shader.init && i < 5); i++) await new Promise(r => setTimeout(r, 1)); }),
        trace: () => rt.trace_hash() >>> 0,
        dump: verify && (() => JSON.parse(p.core.text(rt.dump())))
    });
    if (shot) { const n = p.width * p.height * 4, at = rt.alloc(n); p.rt.step && p.renderer.penRead(p.core.u8, at); res.pen = b64(p.core.u8.slice(at, at + n)); }
    if (shot) { p.renderer.invalidate(); p.draw(); res.shot = canvas.toDataURL(); }
    res.tlog = tlog.slice(0, 3000000);
    if (shot) res.plog = plog.join();
    return {...res, hits: rt.memo_hits(), memo: p.core.text(rt.memo_report()), rehearsed, skins: p.renderer.skins.map(s => [s.w, s.h, Math.fround(s.cx), Math.fround(s.cy)]), compile: p.core.times.codegen + p.core.times.engine, times2: p.core.times, native: native && (p.core.native || p.core.nativeError), direct: p.core.nativeStats?.direct, why: p.core.nativeStats?.why, error: p.error && String(p.error.stack || p.error).slice(0, 500)};
};
window.ready = true;
