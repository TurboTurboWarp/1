// 試走: 緑の旗の前に、裏の Worker でプロジェクトを実際に動かしておく。
// V8 は wasm の関数を最初は速度の出ない機械語にし、よく動く関数だけを後から最適化する。最適化した機械語は
// 同じ WebAssembly.Module を使う全スレッドで共有されるので、Worker で動かせば本番は最初から最適化済みで始まる。
// Worker は自分専用のメモリを持つ。本番の変数・リスト・乱数には一切触れず、結果も持ち帰らない。
import {Core} from './core.js';

const KEYS = ['space', 'right arrow', 'up arrow', 'left arrow', 'down arrow', 'w', 'd', 'a', 's'];

/**
 * 裏で最大 ms ミリ秒動かす。終わると解決する Promise。Worker が使えなければ何もしない。
 * 作品が変わって要らなくなったら、Promise の stop() で止める。効果は 500ms でほぼ頭打ちになる
 */
export const rehearse = (core, json, skins, ms) => {
    // 機械語で動くもの (web/native.js) には、V8 の最適化は要らない
    if (core.bridge) return Object.assign(Promise.resolve(false), {stop () {}});
    let stop = () => {};
    const p = new Promise(done => {
        let w;
        try { w = new Worker(new URL('./rehearse.js', import.meta.url), {type: 'module'}); } catch { return done(false); }
        // 1フレームが終わらない作品もあるので、外から止める
        const end = ok => { clearTimeout(timer); w.terminate(); done(ok); };
        const timer = setTimeout(() => end(false), ms + 300);
        stop = () => end(false);
        w.onmessage = e => end(e.data);
        w.onerror = () => end(false);
        w.postMessage({rt: core.rtModule, program: core.module, code: core.code.length, json, guard: core.guard, skins: skins.map(s => [s.w, s.h, s.cx, s.cy, s.svg ? 1 : 0, s.max]), ms});
    });
    return Object.assign(p, {stop: () => stop()});
};

const run = async ({rt: module, program, code, json, guard, skins, ms}) => {
    const end = performance.now() + ms;
    let now = Date.now(), ticks = 0, begun = 0;
    const c = await Core.load(module, json, {guard, js_now: () => now, js_elapsed: s => (s ? (ticks = 0, begun = performance.now(), 0) : Math.max(ticks++, performance.now() - begun))}, program);
    if (c.code.length !== code) return false; // 番地が違う恐れがある
    // 終わらないループの見張りは、本番と同じコードにするために付けただけ。ここの時計は呼んだ回数でも進むので、
    // 効かせたままだと、ループの多い作品を止まったと間違えてすぐやめてしまう。本当に止まれば外から止められる
    if (guard) c.rt.guard_loops(Infinity);
    skins.forEach((s, i) => c.rt.set_skin(i, ...s));
    c.rt.ready();
    c.rt.seed(...crypto.getRandomValues(new Uint32Array(4)));
    const key = (k, on) => c.rt.on_key(...c.send(k), on), {width: W, height: H, fps} = c.info;
    // 最初の処理は1回しか動かないので、何度か始めからやり直す。回を追って長く動かす
    for (let round = 0, n = 6; performance.now() < end; round++, n = Math.min(n * 2, 240)) {
        try {
            c.rt.green_flag();
            for (let f = 0; f < n && performance.now() < end; f++) {
                now += 1000 / fps;
                if (round) {
                    if (f % 12 === 4) key(KEYS[(f / 12 | 0) % KEYS.length], 1);
                    if (f % 12 === 10) key(KEYS[(f / 12 | 0) % KEYS.length], 0);
                    if (f % 9 === 3) c.rt.on_mouse(Math.sin(f) * W / 3, Math.cos(f) * H / 3, f % 18 === 3 ? 1 : 0, 1);
                }
                c.rt.step();
            }
        } catch { /* 本番でもエラーの後は続く。次の回をやり直す */ }
    }
    return true;
};
if (typeof WorkerGlobalScope !== 'undefined' && self instanceof WorkerGlobalScope) onmessage = async e => postMessage(await run(e.data).catch(() => false));
