// 同じ仮想時計・同じ乱数・同じ入力で TurboWarp / ttw を動かし、時間と状態を返す。
import {unzip} from '../web/sb3.js';
import {Player} from '../web/player.js';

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

const hash = s => { let h = 0; for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 0x9E3779B1) + (h >>> 15) | 0; return h; };
const short = list => [hash(list.join('\u0001')), list.length > 1 ? `#${list.length}: ${list.slice(0, 6).join(',')}`.slice(0, 80) : String(list[0]).slice(0, 80)];

const load = async id => unzip(new Uint8Array(await (await fetch(`../projects/${id}.sb3`)).arrayBuffer()));

const loop = async (frames, budget, {step, draw, mouse, key, dump, trace, settle}) => {
    const checks = {}, times = [];
    let total = 0, f = 0;
    for (f = 1; f <= frames && total < budget; f++) {
        now = EPOCH + f * FRAME;
        if (settle) await settle();
        script(f, mouse, key);
        const t = realNow();
        step();
        const d = realNow() - t;
        total += d; times.push(+d.toFixed(3));
        if (draw) draw();
        if (dump && (CHECK.includes(f) || f === frames)) checks[f] = {trace: trace(), state: dump()};
        if (f % 20 === 0) await new Promise(r => { const m = new MessageChannel(); m.port1.onmessage = r; m.port2.postMessage(0); });
    }
    if (dump && !checks[f - 1]) checks[f - 1] = {trace: trace(), state: dump()};
    return {frames: f - 1, total, times, checks};
};

window.runReference = async (id, {frames, budget, verify, shot}) => {
    const {VirtualMachine, RenderWebGL, ScratchStorage, BitmapAdapter} = window.Reference;
    const files = await load(id);
    const canvas = document.getElementById('c');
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
    await vm.loadProject(JSON.parse(new TextDecoder().decode(files.get('project.json'))));
    for (let i = 0; i < 500 && rt.renderer._allSkins.some(k => k && k._svgImage && !k._svgImageLoaded && k._size[0] && k._size[1]); i++) await new Promise(r => setTimeout(r, 20));
    const [W, H] = [rt.stageWidth, rt.stageHeight];
    rt.renderer.resize(W, H);
    FRAME = 1000 / (rt.frameLoop.framerate || 60);
    rt.currentStepTime = FRAME;
    // 仮想時間
    window.Date = VDate; Math.random = random;
    now = EPOCH;
    const timers = [];
    let tid = 0;
    const realTimeout = window.setTimeout;
    window.setTimeout = (fn, ms = 0) => { timers.push({at: now + ms, fn, id: ++tid}); return tid; };
    window.clearTimeout = i => { const k = timers.findIndex(t => t.id === i); if (k >= 0) timers.splice(k, 1); };
    rt.sequencer.timer = {start () { elapsed(1); }, timeElapsed: () => elapsed(0)};
    const h = new Float64Array(1), hu = new Uint32Array(h.buffer);
    let th = 0;
    const add = n => { h[0] = n + 0; for (const w of hu) { th = Math.imul(th ^ w, 0x9E3779B1); th = (th << 13) | (th >>> 19); } };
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
    const draw = r.draw; r.draw = () => {};
    seed();
    const t0 = realNow();
    vm.greenFlag();
    const compile = realNow() - t0;
    const res = await loop(frames, budget, {
        step: () => rt._step(),
        draw: () => { if (shot) draw.call(r); else { r.dirty = false; r._doExitDrawRegion(); } },
        settle: async () => {
            for (const t of timers.filter(t => t.at <= now)) { timers.splice(timers.indexOf(t), 1); t.fn(); }
            await null; await null; await null; await null;
        },
        mouse: (x, y, isDown) => rt.ioDevices.mouse.postData({x: x + W / 2, y: H / 2 - y, canvasWidth: W, canvasHeight: H, isDown}),
        key: (key, isDown) => rt.ioDevices.keyboard.postData({key, isDown}),
        trace: () => th >>> 0,
        dump: verify && (() => rt.targets.map(t => {
            const o = {};
            o['@'] = short([t.x, t.y, t.direction, t.size, t.currentCostume, t.visible ? 1 : 0, ...['color', 'fisheye', 'whirl', 'pixelate', 'mosaic', 'brightness', 'ghost'].map(k => t.effects[k])].map(v => String(v + 0)));
            for (const v of Object.values(t.variables)) if (v.type !== 'broadcast_msg') o[v.id] = short((v.type === 'list' ? v.value : [v.value]).map(String));
            return [`${t.sprite.name}|${t.isOriginal}`, o];
        }))
    });
    window.setTimeout = realTimeout;
    if (shot) { draw.call(r); res.shot = canvas.toDataURL(); }
    const names = {};
    for (const t of rt.targets) for (const v of Object.values(t.variables)) names[v.id] = v.name;
    const skins = rt.targets.filter(t => t.isOriginal).flatMap(t => t.sprite.costumes.map(c => { const k = r._allSkins[c.skinId]; return [t.sprite.name + '/' + c.name + '.' + c.dataFormat, ...k.size, k.rotationCenter[0], k.rotationCenter[1]]; }));
    return {...res, compile, names, skins};
};

window.runTtw = async (id, {frames, budget, verify, shot}) => {
    const files = await load(id);
    const canvas = document.getElementById('c');
    const module = await WebAssembly.compileStreaming(fetch('../dist/ttw.wasm'));
    now = EPOCH;
    const p = await Player.load(module, files, canvas, {audio: false, host: {
        js_now: () => now, js_elapsed: elapsed,
        js_date: k => { const d = new VDate(); return [d.getFullYear(), d.getMonth() + 1, d.getDate(), d.getDay() + 1, d.getHours(), d.getMinutes(), d.getSeconds()][k]; }
    }});
    const {rt} = p;
    FRAME = 1000 / p.core.info.fps;
    canvas.width = p.width; canvas.height = p.height;
    rt.seed(1, 2, 3, 4);
    rt.trace(verify ? 1 : 0);
    p.greenFlag();
    const res = await loop(frames, budget, {
        step: () => p.step(),
        draw: () => { if (shot) p.draw(); },
        mouse: (x, y, d) => p.mouse(x, y, d),
        key: (k, d) => p.key(NAMES[k] || k, d),
        trace: () => rt.trace_hash() >>> 0,
        dump: verify && (() => p.core.text(rt.dump()).split('\u0002').slice(1).map(t => {
            const [head, ...vars] = t.split('\u0003');
            const [, name, props] = /^([^]*\|(?:true|false))\|([^]*)$/.exec(head);
            const vals = s => s.split('\u0001').slice(0, -1).map(x => x.slice(1));
            const o = {'@': short(vals(props))};
            for (const v of vars) { const k = v.indexOf('\u0004'); o[v.slice(0, k)] = short(vals(v.slice(k + 1))); }
            return [name, o];
        }))
    });
    if (shot) { p.draw(); res.shot = canvas.toDataURL(); }
    return {...res, skins: p.renderer.skins.map(s => [s.w, s.h, Math.fround(s.cx), Math.fround(s.cy)]), compile: p.core.times.codegen + p.core.times.engine, times2: p.core.times, error: p.error && String(p.error.stack || p.error).slice(0, 500)};
};
window.ready = true;
