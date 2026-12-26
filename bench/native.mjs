// native 版と web 版の比較。同じ Electron の画面で、同じ仮想時計・乱数・入力・実際の絵で交互に動かす
//   node bench/native.mjs [--frames 200] [--budget 4000] [--reps 2] [--rehearse 500] [--level 1] [--every n] [--part i/n] [--out native] [--check] [番号...]
// どれも、コンパイルと native の組み立てが済んでから測り始める。--rehearse 0: 試走ありの web 版を省く
// --check: 時間は測らず、全ての確認点で状態とペン列が web 版と同じかを見る (こちらは --part で並べてよい)
// --check --swap n: n フレームごとに V8 と機械語を入れ替えながら確かめる
import fs from 'node:fs';
import {arg, ids as projectIds, launchNative, serve, titles} from './common.mjs';

const frames = arg('frames', 200), budget = arg('budget', 4000), reps = arg('reps', 2), rehearse = arg('rehearse', 500), level = arg('level', 1), every = arg('every', 1), out = arg('out', 'native'), check = arg('check', false), swap = arg('swap', 0);
const [part, parts] = arg('part', '0/1').split('/').map(Number), ids = projectIds().filter((_, i) => i % every === 0).filter((_, i) => i % parts === part);
// この作品は60フレーム台で1フレームに数分かかる (run.mjs と同じ)
const LIMIT = {1236379243: 60};
const {base, close} = await serve();
let browser = await launchNative();
const run = async (id, opt) => {
    const page = await browser.newPage();
    try {
        await page.goto(`${base}page.html`);
        await page.waitForFunction('window.ready');
        return await page.evaluate((i, o) => window.runTtw(i, o), id, opt);
    } catch (e) {
        browser.process().kill('SIGKILL'); browser = await launchNative();
        return {error: String(e.message).split('\n')[0]};
    }
};
const kinds = {web: {}, ...(rehearse && !check && {試走: {rehearse}}), native: {native: {ticks: true, wait: true, level, swap}}};
const sum = a => a.reduce((x, y) => x + y, 0), gm = l => Math.exp(sum(l.map(Math.log)) / l.length), sorted = l => [...l].sort((a, b) => a - b), med = l => sorted(l)[l.length >> 1];
const results = [];
for (const id of ids) {
    const r = {id, title: titles[id]}, runs = {}, names = Object.keys(kinds);
    // web 版が時間切れになった所までを、他も動かす
    let n = Math.min(frames, LIMIT[id] || frames);
    for (let k = 0; k < (check ? 1 : reps); k++) for (const e of k % 2 ? [...names].reverse() : names) {
        const x = await run(id, {frames: n, budget: k || e !== 'web' ? 60000 : budget, verify: check, ...kinds[e]});
        if (x.error && !x.times) { r.error = `${e}: ${x.error}`; break; }
        if (e === 'web' && !k) n = x.frames;
        if (e === 'native' && x.native !== true) r.error = `native で動いていない: ${x.native}`;
        if (e === 'native' && !x.direct) r.why = x.why;
        (runs[e] ||= []).push(x);
    }
    if (!r.error && check) {
        const [a, b] = [runs.web[0], runs.native[0]];
        for (const f of Object.keys(a.checks)) if (JSON.stringify(a.checks[f]) !== JSON.stringify(b.checks[f])) { r.diff = `f${f} ${a.checks[f].trace === b.checks[f]?.trace ? '状態' : 'ペン列'}`; break; }
        if (a.error !== b.error && !(a.error && b.error)) r.diff = `例外 ${a.error} / ${b.error}`;
        r.frames = n;
    } else if (!r.error) {
        r.frames = n;
        for (const e of names) {
            const l = runs[e];
            r[e] = {ms: Math.min(...l.map(x => x.total)), late: Math.min(...l.map(x => sum(x.times.slice(x.times.length >> 1)))), compile: med(l.map(x => x.times2.codegen + x.times2.engine)), codegen: med(l.map(x => x.times2.codegen)), llvm: e === 'native' ? med(l.map(x => x.times2.native)) : undefined};
        }
    }
    results.push(r);
    console.log(`${id.padEnd(11)}${String(r.title).slice(0, 24).padEnd(24)} ${r.error || (check ? r.diff ? `差異 ${r.diff}` : `一致 ${n}f` : `${n}f ${names.map(e => `${e} ${r[e].ms.toFixed(1)}ms`).join(' ')} | web比 ×${(r.web.ms / r.native.ms).toFixed(2)}${r.試走 ? ` 試走比 ×${(r.試走.ms / r.native.ms).toFixed(2)}` : ''} | 生成 ${r.web.codegen.toFixed(1)}→${r.native.codegen.toFixed(1)}ms LLVM ${r.native.llvm.toFixed(0)}ms`)}`);
}
fs.mkdirSync('bench/out', {recursive: true});
fs.writeFileSync(`bench/out/${out}.json`, JSON.stringify(results, null, 1));
const good = results.filter(r => !r.error), via = results.filter(r => r.why !== undefined);
if (via.length) console.log(`作品から直接作れなかったもの ${via.length}件:${via.map(r => ` ${r.id} (${r.why})`).join(',')}`);
if (check) console.log(`一致 ${good.filter(r => !r.diff).length} / 差異 ${good.filter(r => r.diff).length} / エラー ${results.length - good.length}`);
else {
    const say = (name, f) => { const l = good.map(r => [f(r), r]).filter(x => x[0] > 0 && isFinite(x[0])).sort((a, b) => a[0] - b[0]); if (l.length) console.log(`${name}: ${l.length}件 幾何平均 ×${gm(l.map(x => x[0])).toFixed(2)} 中央値 ×${l[l.length >> 1][0].toFixed(2)} 最小 ×${l[0][0].toFixed(2)} 負け ${l.filter(x => x[0] < 1).length}件${l.filter(x => x[0] < 1).slice(0, 12).map(([x, r]) => ` ${r.id}×${x.toFixed(2)}`).join('')}`); };
    say('web 版 (試走なし) に対して', r => r.web.ms / r.native.ms);
    say('  後半のフレームだけ', r => r.web.late / r.native.late);
    if (rehearse) { say('web 版 (試走あり) に対して', r => r.試走.ms / r.native.ms); say('  後半のフレームだけ', r => r.試走.late / r.native.late); }
    say('コンパイル (project.json → 動かせるまで)', r => r.web.compile / r.native.compile);
    console.log(`機械語にする時間: 中央値 ${med(good.map(r => r.native.llvm)).toFixed(0)}ms 最大 ${Math.max(...good.map(r => r.native.llvm)).toFixed(0)}ms`);
}
await browser.close(); close(); process.exit();
