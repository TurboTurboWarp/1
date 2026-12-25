// 描画だけの計測: node bench/render.mjs [--frames N] [--budget ms] [--scale 画面の倍率] [--hq 1 (高品質ペンにする)] [--passes N] [--out 名前] [--only tw|ttw] [id...]
// 結果は bench/out/render-名前.json。要約は node bench/render-report.mjs 名前 [比べる名前]
import fs from 'node:fs';
import {arg, ids, launch, serve, titles} from './common.mjs';

const frames = arg('frames', 120), budget = arg('budget', 4000), scale = arg('scale', 2), passes = arg('passes', 3), out = arg('out', 'last'), only = arg('only', ''), hq = !!arg('hq', 0);
const {base, close} = await serve();
let browser = await launch();
// 位置 (updateDrawablePosition)・その他の状態 (向き・大きさ・コスチューム・効果) を描画用に控える時間 (ns)。
// その処理を抜いたビルドとの差は、位置が 0.1 未満 (測れない)、向きと大きさが 0.6、コスチュームと効果が 0.2 だった
const MOVE = .1, STATE = .7;
const LIMIT = {1236379243: 60, 1201938491: 60};

const gpuCpu = async cdp => { const {processInfo} = await cdp.send('SystemInfo.getProcessInfo'); return processInfo.find(p => p.type === 'GPU').cpuTime * 1000; };
const sum = a => a.reduce((x, y) => x + y, 0);
const best = runs => runs[0].map((_, i) => Math.min(...runs.map(r => r[i])));

// wasm の中の分: TurboWarp が受け取ったのと同じ回数の線・スタンプ・状態の受け渡しと、描画リスト作り。
// 描かずに済んだフレームでは、線の列を前のフレームと比べる分も足す
const inWasm = ({line, stamp, same}, [lines, stamps, moves, states], drawn, list) => (lines * (line + same * (1 - drawn)) + stamps * stamp + moves * MOVE + states * STATE) / 1e6 + list;

/** counts: ttw のとき、TurboWarp が1フレームに受け取った線・スタンプ・状態の回数 */
const run = async (fn, id, n, counts) => {
    const page = await browser.newPage();
    const errors = [];
    page.on('pageerror', e => errors.push(String(e.message || e)));
    const cdp = await browser.target().createCDPSession();
    try {
        await page.goto(`${base}render.html`);
        await page.waitForFunction('window.ready');
        const r = await page.evaluate((f, i, o) => window[f](i, o), fn, id, {frames: n, budget, scale, hq});
        // 最初の画像の転送やシェーダーの用意は測らない
        const F = r.frames, W = Math.min(20, F >> 2), N = F - W, main = [], wall = [], state = [], gpu = [], streams = [], flows = [], idle = [];
        let drawn = 0;
        // empty: 1枚も描かずに同じ手順を踏む (計測そのものが GPU プロセスに使わせる時間)
        const pass = async (kind, draws = true, empty = false, busy = 0) => {
            await page.evaluate(d => window.ready1(d), draws);
            await page.evaluate((a, k) => window.play(0, a, k), W, kind);
            await page.evaluate('heat1()');
            const g0 = await gpuCpu(cdp), res = await page.evaluate((a, b, k, w) => window.play(a, b, k, w), empty ? F : W, F, kind, busy), g = await gpuCpu(cdp) - g0;
            await page.evaluate('done1()');
            return [res, g];
        };
        const list = r.lists ? sum(r.lists.slice(W)) / N : 0;
        let wasm = 0;
        for (let k = 0; k < passes; k++) {
            const [a] = await pass('sync'); main.push(a.main); wall.push(a.wall); drawn = a.drawn;
            const [b, g] = await pass('stream'); streams.push(b); gpu.push(g);
            // wasm の中の時間は、GPU プロセスが描いている間にも進む。同じだけメインスレッドを使わせながら測る
            if (counts) { wasm = inWasm(all.wasm, counts, drawn / N, list); flows.push((await pass('stream', true, false, wasm))[0]); }
            idle.push((await pass('stream', true, true))[1]);
            if (fn === 'renderReference' && k < 2) { const [s] = await pass('sync', false); state.push(s.main); }
        }
        const per = r.per ? r.per[F - 1].map((v, i) => (v - (W ? r.per[W - 1][i] : 0)) / N) : null;
        delete r.per; delete r.lists;
        // 1フレームあたりの ms。フレームごとに最も速かった回を採る (同じ仕事なので、遅い回は揺れ)
        return {...r, N, drawn, per, list, ...counts && {wasm, flow: Math.min(...flows) / N}, main: sum(best(main)) / N, wall: sum(best(wall)) / N, state: state.length ? sum(best(state)) / N : 0, gpu: Math.min(...gpu) / N, idle: Math.min(...idle) / N, stream: Math.min(...streams) / N, errors};
    } catch (e) {
        if (/timed out/.test(e.message)) { browser.process().kill('SIGKILL'); browser = await launch(); }
        return {error: String(e.message).split('\n')[0], errors};
    } finally { page.close().catch(() => {}); }
};

const file = n => `bench/out/render-${n}.json`;
fs.mkdirSync('bench/out', {recursive: true});
const all = fs.existsSync(file(out)) ? JSON.parse(fs.readFileSync(file(out))) : {};
const results = all.projects ||= {};
{
    const page = await browser.newPage();
    await page.goto(`${base}render.html`); await page.waitForFunction('window.ready');
    if (only !== 'tw' || !all.wasm) all.wasm = await page.evaluate('calibrate()');
    console.log('wasm の中 (ns): 移動', all.wasm.move.toFixed(1), '線', all.wasm.line.toFixed(1), 'スタンプ', all.wasm.stamp.toFixed(1), '比較', all.wasm.same.toFixed(1));
    await page.close();
}
for (const id of ids()) {
    const r = results[id] ||= {title: titles[id]};
    if (only !== 'ttw') r.tw = await run('renderReference', id, Math.min(frames, LIMIT[id] || frames));
    // TurboWarp 側の結果を使い回すときも、同じフレーム数で比べる
    if (only !== 'tw') r.ttw = await run('renderTtw', id, r.tw?.frames || frames, r.tw?.per);
    const {tw: a, ttw: b} = r;
    console.log(`${id} ${String(r.title).slice(0, 24).padEnd(24)} ${a?.frames}/${b?.frames}f`, a?.error || '', b?.error || '', ['main', 'gpu', 'idle', 'stream', 'flow', 'wall'].map(k => `${k} ${a?.[k]?.toFixed(3)}/${b?.[k]?.toFixed(3)}`).join('  '), 'state', a?.state?.toFixed(3), 'wasm', b?.wasm?.toFixed(3), a?.errors?.[0] || '', b?.errors?.[0] || '');
    fs.writeFileSync(file(out), JSON.stringify(all));
}
await browser.close();
close();
