// 描画だけの計測。作品を動かして描画の呼び出しを記録し、新しいレンダラで同じ列を再生して時間を測る。
//   TurboWarp: scratch-render の公開メソッドの呼び出し列
//   ttw: wasm → web/render.js の呼び出し列 (頂点・描画リストは写し取る)。wasm の中の分は記録中に測って足す
import {load, openReference} from './page.js';
import {Core} from '../web/core.js';
import {Renderer} from '../web/render.js';

const now = () => performance.now();
// ページを合成する時間が混ざらないよう、表示はしない
const canvas = (w, h) => { const c = document.createElement('canvas'); c.width = w; c.height = h; c.style.display = 'none'; document.body.append(c); return c; };
/** GPU の処理が全部終わるまで待つ */
const px = new Uint8Array(4);
const sync = gl => { gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px); };
const lose = (gl, c) => { gl.getExtension('WEBGL_lose_context')?.loseContext(); c.remove(); };
const rest = () => new Promise(r => { const m = new MessageChannel(); m.port1.onmessage = r; m.port2.postMessage(0); });
const spin = ms => { for (const t = now(); now() - t < ms;); };
/** 決まった回数だけ計算する。短い時間を正確に使うため、時計でなく回数で決める */
let grain = 1;
const toil = n => { let x = grain; for (let i = 0; i < n; i++) x = Math.imul(x, 1103515245) + 12345 | 0; grain = x; };
/** 1ms あたりの回数。測る直前に調べると、その間に GPU が冷えてしまうので、先に調べておく */
const pace = (() => { let t = Infinity; for (let i = 0; i < 12; i++) { const a = now(); toil(4e6); t = Math.min(t, now() - a); } return 4e6 / t; })();
const median = a => a.length ? [...a].sort((p, q) => p - q)[a.length >> 1] : 0;

/**
 * play(f) がフレーム f を描き、実際に描いたかを返す。from〜to を測る。
 * sync: 1フレームごとに GPU の完了まで待つ (main: 呼び出しが戻るまで, wall: 描き終わるまで)
 */
const measure = async (from, to, gl, play) => {
    const main = [], wall = [];
    let drawn = 0;
    sync(gl); spin(20);
    for (let f = from; f < to; f++) {
        const t0 = now();
        const drew = play(f);
        const t1 = now();
        if (drew) { sync(gl); drawn++; }
        main.push(t1 - t0); wall.push(now() - t0);
        if (f % 20 === 19) await rest();
    }
    return {main, wall, drawn};
};
/**
 * 待たずに続けて描く。画面に出すときと同じく、描いたフレームごとに命令を送り出す。
 * 実際の再生では毎フレーム戻るイベントループにも、ときどき戻る。戻らないと、GPU への問い合わせの結果がいつまでも届かない
 * busy: 1フレームごとに、描く前にメインスレッドで別の仕事をする時間 (ms)。その間も GPU プロセスは前のフレームを処理している
 */
const stream = async (from, to, gl, play, busy = 0) => {
    const turns = busy && Math.round(busy * pace);
    sync(gl); spin(20);
    const t0 = now();
    for (let f = from; f < to; f++) {
        if (turns) toil(turns);
        if (play(f)) gl.flush();
        if (f % 60 === 59) await rest();
    }
    sync(gl);
    return now() - t0;
};

// ---- TurboWarp ----

const STATE = ['updateDrawableSkinId', 'updateDrawablePosition', 'updateDrawableDirection', 'updateDrawableScale', 'updateDrawableDirectionScale', 'updateDrawableVisible', 'updateDrawableEffect', 'updateDrawableProperties',
    'setDrawableOrder', 'createDrawable', 'destroyDrawable', 'createPenSkin', 'createTextSkin', 'updateTextSkin', 'destroySkin', 'markSkinAsPrivate', 'markDrawableAsNoninteractive'];
const LINE = 0, POINT = 1, STAMP = 2, CLEAR = 3, CALL = 4;
const MAX_OPS = 6e6;

const recordReference = () => {
    const op = [], num = [], obj = [], ends = [], count = {line: 0, stamp: 0, clear: 0, move: 0, state: 0, draw: 0, shown: 0};
    const per = [];
    let depth = 0, last, lastKey = '';
    const attrs = a => { const k = `${a.diameter} ${a.color4f}`; if (k !== lastKey) { lastKey = k; last = {color4f: [...a.color4f], diameter: a.diameter}; } return last; };
    const copy = a => (Array.isArray(a) ? a.slice() : a && typeof a === 'object' ? {...a} : a);
    return {
        start (r) {
            const wrap = (name, note) => {
                const f = r[name];
                r[name] = function (...a) {
                    if (!depth) note(...a);
                    depth++;
                    try { return f.apply(this, a); } finally { depth--; }
                };
            };
            wrap('penLine', (s, a, x0, y0, x1, y1) => { op.push(LINE); num.push(s, x0, y0, x1, y1); obj.push(attrs(a)); count.line++; });
            wrap('penPoint', (s, a, x, y) => { op.push(POINT); num.push(s, x, y); obj.push(attrs(a)); count.line++; });
            wrap('penStamp', (s, d) => { op.push(STAMP); num.push(s, d); count.stamp++; });
            wrap('penClear', s => { op.push(CLEAR); num.push(s); count.clear++; });
            for (const n of STATE) wrap(n, (...a) => { op.push(CALL); obj.push(n, a.map(copy)); count[n === 'updateDrawablePosition' ? 'move' : 'state']++; });
            this.r = r;
        },
        frame (draw) {
            const r = this.r;
            if (r.dirty) { count.draw++; count.shown += r._drawList.filter(d => r._allDrawables[d].getVisible()).length; }
            draw();
            ends.push(op.length, num.length, obj.length); per.push([count.line, count.stamp, count.move, count.state]);
        },
        full: () => op.length > MAX_OPS,
        done: () => ({op: Uint8Array.from(op), num: Float64Array.from(num), obj, ends, frames: ends.length / 3, count, per})
    };
};
/** draws=false: 位置や向きの受け渡しだけを再生する */
const playReference = (rec, r, draws) => {
    const {op, num, obj, ends} = rec;
    let i = 0, n = 0, o = 0;
    return f => {
        for (const end = ends[f * 3]; i < end; i++) {
            switch (op[i]) {
            case LINE: if (draws) r.penLine(num[n], obj[o], num[n + 1], num[n + 2], num[n + 3], num[n + 4]); n += 5; o++; break;
            case POINT: if (draws) r.penPoint(num[n], obj[o], num[n + 1], num[n + 2]); n += 3; o++; break;
            case STAMP: if (draws) r.penStamp(num[n], num[n + 1]); n += 2; break;
            case CLEAR: if (draws) r.penClear(num[n]); n++; break;
            default: r[obj[o]](...obj[o + 1]); o += 2;
            }
        }
        if (!draws) return false;
        const drew = r.dirty;
        r.draw();
        return drew;
    };
};

window.renderReference = async (id, {frames, budget, scale, hq}) => {
    const rec0 = recordReference();
    const res = await window.runReference(id, {frames, budget, recorder: rec0});
    const rec = window.rec = rec0.done(), files = await load(id);
    window.open1 = async () => {
        const c = canvas(1, 1), {rt, W, H} = await openReference(files, c);
        rt.renderer.resize(W * scale, H * scale);
        if (hq) rt.renderer.setUseHighQualityRender(true);
        return {c, gl: rt.renderer.gl, r: rt.renderer};
    };
    window.player = ({r}, draws = true) => playReference(rec, r, draws);
    return {frames: rec.frames, count: rec.count, per: rec.per, script: res.total};
};

// ---- ttw ----

const recordTtw = () => {
    const calls = [], ends = [], count = {line: 0, stamp: 0, clear: 0, calls: 0, list: 0, items: 0};
    let data = new Float32Array(1 << 20), used = 0;
    const lists = [];
    const keep = (f, at, n) => {
        while (used + n > data.length) { const d = new Float32Array(data.length * 2); d.set(data); data = d; }
        data.set(f.subarray(at, at + n), used); used += n; return used - n;
    };
    let p;
    return {
        start (q) {
            p = q;
            const r = p.renderer, wrap = (name, note) => { const f = r[name]; r[name] = function (...a) { note(...a); return f.apply(this, a); }; };
            for (const name of ['penLines', 'penStamps', 'penClear', 'penAgain', 'penSettle', 'bubble', 'draw', 'penFrame']) {
                if (!r[name]) continue;
                wrap(name, (...a) => {
                    count.calls++;
                    if (name === 'penLines') { count.line += a[2]; calls.push([name, keep(a[0], a[1] >>> 2, a[2] * 8) * 4, a[2]]); }
                    else if (name === 'penStamps') { count.stamp += a[2]; calls.push([name, keep(a[0], a[1], a[2] * 24), a[2]]); }
                    else if (name === 'draw') { count.items += a[2]; calls.push([name, keep(a[0], a[1] >>> 2, a[2] * 20) * 4, a[2]]); }
                    else { if (name === 'penClear') count.clear++; calls.push([name, ...a]); }
                });
            }
            calls.length = 0;
        },
        frame (draw) {
            draw();
            ends.push(calls.length);
            // wasm の中で描画リストを作る時間
            const t = now();
            for (let i = 0; i < 20; i++) p.rt.draw_list();
            lists.push((now() - t) / 20);
        },
        full: () => used > 6e7,
        done: () => {
            const mem = new WebAssembly.Memory({initial: Math.ceil(used * 4 / 65536) + 1}), f = new Float32Array(mem.buffer);
            f.set(data.subarray(0, used));
            return {f, calls, ends, frames: ends.length, count, lists, p};
        }
    };
};
window.renderTtw = async (id, {frames, budget, scale, hq}) => {
    const rec0 = recordTtw();
    const res = await window.runTtw(id, {frames, budget, recorder: rec0});
    const {f, calls, ends, count, lists, p} = rec0.done();
    window.open1 = async () => {
        const c = canvas(p.width * scale, p.height * scale), r = new Renderer(c, p.width, p.height);
        r.exact = p.renderer.exact;
        r.skins = p.renderer.skins.map(s => ({...s, tex: undefined, mips: {}}));
        if (hq || p.core.info.hq) r.setPen(scale);
        r.prepare();
        return {c, gl: r.gl, r};
    };
    window.player = ({r}) => {
        let i = 0;
        return n => {
            let drew = false;
            for (; i < ends[n]; i++) {
                const c = calls[i];
                switch (c[0]) {
                case 'penLines': r.penLines(f, c[1], c[2]); break;
                case 'penStamps': r.penStamps(f, c[1], c[2]); break;
                case 'draw': drew = r.draw(f, c[1], c[2]) !== false; break;
                case 'penClear': r.penClear(); break;
                default: r[c[0]](...c.slice(1));
                }
            }
            return drew;
        };
    };
    return {frames: ends.length, count, lists, script: res.total, error: res.error};
};

// ---- 計測 (node 側から順に呼ぶ) ----

/** 新しいレンダラを用意する。node 側は続けて play() を呼び、前後で GPU プロセスの CPU 時間を読む */
window.ready1 = async draws => { const x = window.ctx = await window.open1(); x.play = window.player(x, draws); sync(x.gl); };
window.play = (from, to, kind, busy) => (kind === 'stream' ? stream : measure)(from, to, window.ctx.gl, window.ctx.play, busy);
/** GPU プロセスを暖める (クロックが上がりきる前の揺れを測らない) */
window.heat1 = () => { const {gl} = window.ctx; gl.bindFramebuffer(gl.FRAMEBUFFER, null); for (const t = now(); now() - t < 40;) { for (let i = 0; i < 50; i++) { gl.clear(gl.COLOR_BUFFER_BIT); gl.flush(); } sync(gl); } };
window.shot1 = () => { const {gl, c} = window.ctx; return c.toDataURL(); };
window.done1 = () => { lose(window.ctx.gl, window.ctx.c); window.ctx = null; };
/** 何も描かずに GPU と往復する時間 */
window.floor1 = () => { const {gl} = window.ctx, t = []; for (let i = 0; i < 200; i++) { gl.clearColor(i / 200, 0, 0, 1); gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.clear(gl.COLOR_BUFFER_BIT); const t0 = now(); sync(gl); t.push(now() - t0); } return median(t); };

// ---- wasm の中でかかる時間の較正 ----

/** n 回動かすだけの作品を作り、1回あたりの時間 (ns) を測る。still: 毎フレーム全消しから同じ線を引く (前のフレームと最後まで比べて、描かずに済む) */
const calibrate = async (module, kind, n) => {
    const K = 8, num = v => [1, [4, String(v)]], blocks = {}, still = kind === 'still', down = kind === 'line' || still;
    const b = (id, opcode, parent, next, inputs = {}, extra = {}) => { blocks[id] = {opcode, parent, next, inputs, fields: {}, shadow: false, topLevel: !parent, x: 0, y: 0, ...extra}; };
    const mut = {tagName: 'mutation', children: [], proccode: 'w', argumentids: '[]', argumentnames: '[]', argumentdefaults: '[]', warp: 'true'};
    b('hat', 'event_whenflagclicked', null, down ? 'down' : 'call');
    if (down) b('down', 'pen_penDown', 'hat', 'call');
    b('call', 'procedures_call', down ? 'down' : 'hat', 'again', {}, {mutation: mut});
    b('again', 'control_forever', 'call', null, {SUBSTACK: [2, 'call2']});
    b('call2', 'procedures_call', 'again', null, {}, {mutation: mut});
    b('def', 'procedures_definition', null, still ? 'erase' : kind === 'line' ? 'shift' : 'loop', {custom_block: [1, 'proto']});
    if (still) b('erase', 'pen_clear', 'def', 'loop');
    // 前のフレームと同じ列にならないよう、太さを毎回少し変える
    if (kind === 'line') b('shift', 'pen_changePenSizeBy', 'def', 'loop', {SIZE: num(.001)});
    b('proto', 'procedures_prototype', 'def', null, {}, {shadow: true, mutation: mut});
    b('loop', 'control_repeat', still ? 'erase' : kind === 'line' ? 'shift' : 'def', null, {TIMES: num(n / K), SUBSTACK: [2, 'x0']});
    // 毎回違う位置へ動かす。前の結果を使わない命令だけを並べ、待ち時間に隠れる分まで数える
    for (let i = 0; i < K; i++) {
        const next = i < K - 1 ? `x${i + 1}` : null;
        b(`x${i}`, 'motion_gotoxy', i ? `x${i - 1}` : 'loop', kind === 'stamp' ? `s${i}` : next, {X: num(i * 7 - 20), Y: num(20 - i * 5)});
        if (kind === 'stamp') b(`s${i}`, 'pen_stamp', `x${i}`, next);
    }
    const target = (isStage, name, bl) => ({isStage, name, variables: {}, lists: {}, broadcasts: {}, blocks: bl, comments: {}, currentCostume: 0, costumes: [{name: 'c', assetId: '0', dataFormat: 'svg', rotationCenterX: 8, rotationCenterY: 8}], sounds: [], volume: 100, layerOrder: isStage ? 0 : 1, visible: true, x: 0, y: 0, size: 100, direction: 90, draggable: false, rotationStyle: 'all around'});
    const json = new TextEncoder().encode(JSON.stringify({targets: [target(true, 'Stage', {}), target(false, 'S', blocks)], monitors: [], extensions: ['pen'], meta: {semver: '3.0.0'}}));
    let lines = 0, stamps = 0;
    const core = await Core.load(module, json, {js_pen_lines: (a, k) => { lines += k; }, js_pen_stamps: (a, k) => { stamps += k; }});
    for (let i = 0; i < 2; i++) core.rt.set_skin(i, 16, 16, 8, 8, 1, 1);
    core.rt.ready();
    core.rt.memo_range(1, 0); // 再利用を止める
    core.rt.green_flag();
    // 時計の刻みが粗いので、1回に測る量はそろえる
    const steps = 400000 / n;
    let best = Infinity;
    for (let i = 0; i < 300; i++) { lines = stamps = 0; const t = now(); for (let j = 0; j < steps; j++) core.rt.step(); const d = now() - t; if (i > 50) best = Math.min(best, d / steps); }
    if (kind === 'line' && lines < n || kind === "stamp" && stamps < n || still && lines) throw new Error(`較正に失敗: ${kind} ${lines} ${stamps}`);
    return best / n * 1e6;
};
/** ttw が1回の移動・線・スタンプに使う時間 (ns)。V8 の最適化の出来が毎回違うので、何度か作り直して最も速かったものどうしを比べる。
 * 1フレームの回数は、時間の大半を占める作品に合わせる (線は数万本、スタンプは多くて千個ほど) */
window.calibrate = async (url = '../dist/ttw.wasm') => {
    const module = await WebAssembly.compileStreaming(fetch(url)), best = {}, runs = {move: 40000, line: 40000, still: 40000, few: 1000, stamp: 1000};
    for (let i = 0; i < 8; i++) for (const k in runs) best[k] = Math.min(best[k] ?? Infinity, await calibrate(module, k, runs[k]));
    return {move: best.move, line: best.line - best.move, stamp: best.stamp - best.few, same: best.still - best.line};
};
window.ready = true;
