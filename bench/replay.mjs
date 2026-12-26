// FastWarp の基準での計測: pianola の録画 (人が操作した入力) を、同じ周回数・同じ乱数・仮想時計で再生し、
// 状態のハッシュが一致した所までのスクリプト時間を TurboWarp と比べる。用意は node bench/replay-setup.mjs
//   node bench/replay.mjs [--engines tw,ttw] [--reps 1] [--frames 300] [--jobs 1] [--rehearse ms] [--base 前の結果.json] [--out 名前] [番号...]
// engines: tw (TurboWarp の固定版), ttw, bw (FastWarp のエンジン。engine/dist に rt.wasm と bwc.wasm が要る), native (デスクトップ用の ttw。Electron で動かす)
// electron: 他のものも Electron で動かす (native と同じ V8 で比べるとき)。level: native の最適化の段 0〜3
// PROF=n: 関数ごとの時間を重い順に n 件 / MEMO=1: 再利用の状況 / MEMO_CHECK=1: 再利用や周の省略ができると判断しても実行し、結果が同じか調べる (MEMO=1 で表示)。どれも ttw
// ASKED=1: native が、壁を越えて JS に頼んだ回数
// base: 今回動かさない相手の結果を使い回す。--every n: n件おき。--states: 食い違いの中身を出す
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import {arg, launch as launchWeb, launchNative} from './common.mjs';

const root = 'bench/out/replay', engineDir = `${root}/fastwarp/engine`;
const {comparePair} = await import('./out/replay/fastwarp/engine/tools/conform/replay.mjs');
const engines = arg('engines', 'tw,ttw').split(','), reps = arg('reps', 1), frames = arg('frames', 300), jobs = arg('jobs', 1), rehearse = arg('rehearse', 0), base = arg('base', ''), out = arg('out', 'replay'), every = arg('every', 1), states = arg('states', false), electron = arg('electron', false), level = arg('level', 1);
const LATE = 3000; // 1フレームが終わらないときに打ち切るまで (あちらの replay.mjs と同じ)
const wanted = process.argv.slice(2).filter((a, i, l) => /^\d+$/.test(a) && !/^--(?!states|electron)/.test(l[i - 1] || ''));
const list = JSON.parse(fs.readFileSync(`${root}/manifest.json`)).filter(x => !wanted.length || wanted.includes(x.id)).filter((_, i) => i % every === 0);
const known = base ? JSON.parse(fs.readFileSync(base)) : {};

const types = {'.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.wasm': 'application/wasm', '.json': 'application/json', '.svg': 'image/svg+xml', '.png': 'image/png'};
const server = http.createServer((q, s) => {
    // /ttw/ はこのリポジトリ、それ以外は FastWarp の engine/
    const p = path.normalize(decodeURIComponent(q.url.split('?')[0])), f = p.startsWith('/ttw/') ? p.slice(5) : path.join(engineDir, p);
    if (p.includes('..') || !fs.existsSync(f) || !fs.statSync(f).isFile()) { s.writeHead(404); return s.end(); }
    s.writeHead(200, {'content-type': types[path.extname(f)] || 'application/octet-stream', 'cross-origin-opener-policy': 'same-origin', 'cross-origin-embedder-policy': 'require-corp'});
    fs.createReadStream(f).pipe(s);
});
await new Promise(r => server.listen(0, '127.0.0.1', r));
const origin = `http://127.0.0.1:${server.address().port}`, pages = {tw: 'tools/ref/index.html', bw: 'web/index.html?headless', ttw: 'ttw/bench/replay.html', native: 'ttw/bench/replay.html'}, ours = e => e === 'ttw' || e === 'native';

/** 1つの録画を1度再生する。毎回新しいブラウザで動かす */
const play = async (engine, {id, recording, budget}) => {
    const browser = await (electron || engine === 'native' ? launchNative : launchWeb)(), errors = [];
    try {
        const page = await browser.newPage();
        await page.setViewport({width: 480, height: 360});
        page.on('pageerror', e => errors.push(String(e?.message || e).slice(0, 300)));
        await page.goto(`${origin}/${pages[engine]}`);
        await page.addScriptTag({url: `${origin}/tools/conform/replay-page.js`});
        if (ours(engine)) await page.waitForFunction('window.ready');
        if (process.env.MEMO_CHECK) await page.evaluate('window.memoCheck = true');
        await page.evaluate(async (id, rehearse, native) => { window.Replay.install(); await window.ref.load(id, {virtual: false, seed: 1, rehearse, native}); }, `replay/${id}`, rehearse, engine === 'native' && {wait: true, level});
        if (ours(engine)) await page.evaluate(r => window.ref.prepare(r, true), recording);
        else await page.evaluate((k, r) => window.Replay.prepare(k, r, {withDrawing: false}), engine, recording);
        let at = {frame: 0, scriptMs: 0}, cut;
        const stuck = new Promise(r => { cut = r; }), checkpoints = {}, hashes = {};
        let timer;
        page.on('console', m => {
            const t = m.text().split(' ');
            if (t[0] !== '[REPLAY]') return;
            if (t[1] === 'frame') at = {frame: +t[2], scriptMs: +t[3]};
            if (t[1] === 'checkpoint') { checkpoints[+t[2]] = +t[4]; hashes[+t[2]] = t[7]; }
            if (t[1] === 'frames' && t[2] === 'start') timer = setTimeout(() => cut({cut: true, frames: at.frame, recorded: recording.frames, scriptMs: at.scriptMs + LATE, checkpoints, states: hashes}), budget + LATE);
        });
        const cdp = process.env.PROF && await page.createCDPSession();
        if (cdp) { await cdp.send('Profiler.enable'); await cdp.send('Profiler.setSamplingInterval', {interval: 200}); await cdp.send('Profiler.start'); }
        const r = await Promise.race([stuck, page.evaluate((rec, id, budgetMs) => window.Replay.run(rec, {id, budgetMs}), recording, id, budget)]);
        clearTimeout(timer);
        if (cdp) {
            // step の中で過ごした時間だけを、関数ごとに足す。ペンの描画命令は1つにまとめる
            const {profile} = await cdp.send('Profiler.stop'), t = new Map(), at = new Map();
            const walk = (x, inside, pen) => {
                const {functionName: f, url} = x.callFrame;
                inside ||= f === 'step' && url.endsWith('/player.js');
                pen ||= /^pen(Lines|Stamps|Clear|Again)$/.test(f);
                at.set(x.id, inside ? (pen ? '(ペンの描画)' : f || '(anon)') : null);
                for (const c of x.children || []) walk(nodes.get(c), inside, pen);
            };
            const nodes = new Map(profile.nodes.map(x => [x.id, x]));
            walk(profile.nodes[0], false, false);
            profile.samples.forEach((n, i) => { const k = at.get(n); if (k) t.set(k, (t.get(k) || 0) + profile.timeDeltas[i] / 1000); });
            const l = [...t].sort((a, b) => b[1] - a[1]);
            if (process.env.PROF_OUT) fs.writeFileSync(`${process.env.PROF_OUT}/${id}.json`, JSON.stringify(l));
            for (const [k, v] of l.slice(0, +process.env.PROF)) console.log(`  ${v.toFixed(1).padStart(8)}ms ${k.replace(/^_RN.*?3ttw/, '').slice(0, 90)}`);
        }
        const pen = ours(engine) && !r.cut ? await page.evaluate(() => window.ref.marks) : undefined;
        const memo = ours(engine) && process.env.MEMO && !r.cut ? await page.evaluate(() => window.ref.player.core.text(window.ref.player.rt.memo_report())) : undefined;
        if (process.env.ASKED && engine === 'native' && !r.cut) console.log(await page.evaluate(() => window.ref.player.core.asked()));
        const died = ours(engine) && !r.cut ? await page.evaluate(() => window.ref.player.error && String(window.ref.player.error.stack || window.ref.player.error).slice(0, 400)) : null;
        return {...r, engine, errors, pen, memo, died: died || undefined, trace: undefined, steps: undefined, line: undefined, busy: undefined, results: undefined};
    } catch (e) {
        return {engine, error: String(e.message || e).split('\n')[0].slice(0, 300), errors};
    } finally { await Promise.race([browser.close().catch(() => {}), new Promise(r => setTimeout(r, 3000))]); browser.process()?.kill('SIGKILL'); }
};

const results = {}, queue = [...list], median = v => v.sort((a, b) => a - b)[v.length >> 1];
await Promise.all(Array.from({length: jobs}, async () => {
    for (let x; (x = queue.shift());) {
        const recording = JSON.parse(fs.readFileSync(`${root}/pianola/recordings/${x.id}.json`));
        recording.frames = Math.min(recording.frames, x.frames, frames);
        const budget = Math.round(recording.frames * 1000 / (recording.framerate || 30));
        const runs = {};
        for (let k = 0; k < reps; k++) for (const e of k % 2 ? [...engines].reverse() : engines) (runs[e] ||= []).push(await play(e, {id: x.id, recording, budget}));
        const r = results[x.id] = {id: x.id, title: x.title, runs: {...known[x.id]?.runs, ...runs}, pairs: {}};
        const say = [];
        for (const e of ['ttw', 'bw', 'native']) {
            const [a, b] = [r.runs.tw, r.runs[e]];
            if (!a || !b) continue;
            const ps = b.map((y, i) => comparePair(a[Math.min(i, a.length - 1)], {...y, engine: 'bw'}));
            const p = ps[0], stop = b.find(y => y.cut || y.error);
            // 数えない理由の付け方は、あちらの replay-wide.mjs --summary と同じ
            const why = stop ? (stop.error ? `エラー ${stop.error}` : `フレーム ${stop.frames + 1} で打ち切り`) : !ps.some(y => y.compared) ? '比較なし' : p.firstDiffFrame !== null ? `フレーム ${p.firstDiffFrame} で不一致 ${p.detail ? `${p.detail.target} ${p.detail.field} ${p.detail.tw} / ${p.detail.bw}` : ''}` : '';
            const pen = b[0].pen?.[p.scoreFrame] || 0;
            r.pairs[e] = {ratio: why ? null : median(ps.map(y => y.ratio)), raw: p.ratio, at: p.furthest, tw: p.twMs, ms: p.bwMs, pen, whole: why ? null : p.twMs / (p.bwMs + pen), why};
            say.push(`${e} ×${p.ratio?.toFixed(2)} (${p.twMs?.toFixed(1)}/${p.bwMs?.toFixed(1)}ms${pen ? ` +ペン${pen.toFixed(1)}` : ''}, ${p.furthest}f)${why ? ` 除外: ${why}` : ''}`.slice(0, 300));
        }
        for (const e of Object.keys(r.runs)) for (const y of r.runs[e]) { if (y.errors?.length || y.died) say.push(`${e}: ${y.died || y.errors[0]}`.slice(0, 200)); if (!states) delete y.stateTexts; if (y.memo) { console.log(y.memo); delete y.memo; } }
        if (!Object.keys(r.pairs).length) say.push(Object.entries(r.runs).map(([e, l]) => `${e} ${l.map(y => y.error || `${y.cut ? '打ち切り ' : ''}${y.scriptMs.toFixed(1)}ms ${y.frames}f`).join(' ')}`).join(' / '));
        console.log(`${x.id} ${x.title.slice(0, 26).padEnd(26)} ${say.join(' | ')}`);
    }
}));
fs.writeFileSync(`${root}/${out}.json`, JSON.stringify(results, (k, v) => k === 'stateTexts' ? undefined : v));
const gm = v => Math.exp(v.reduce((a, x) => a + Math.log(x), 0) / v.length);
for (const [e, k, note] of [['ttw', 'ratio', ''], ['ttw', 'whole', ' (ペンの描画命令も含めると)'], ['bw', 'ratio', ''], ['native', 'ratio', ''], ['native', 'whole', ' (ペンの描画命令も含めると)']]) {
    const all = Object.values(results).map(r => r.pairs[e]).filter(Boolean), good = all.filter(p => p[k] > 0).map(p => p[k]).sort((a, b) => a - b);
    if (good.length) console.log(`${e}${note}: ${all.length}件中 ${good.length}件を比較  幾何平均 ×${gm(good).toFixed(2)}  中央値 ×${good[good.length >> 1].toFixed(2)}  最小 ×${good[0].toFixed(2)}  負け ${good.filter(x => x < 1).length}件`);
}
{
    // 両方で比べられた作品だけの、FastWarp と ttw の比
    const both = Object.values(results).map(r => r.pairs).filter(p => p.ttw?.ratio > 0 && p.bw?.ratio > 0 && p.ttw.at === p.bw.at);
    if (both.length) console.log(`FastWarp に対する ttw の速さ: ${both.length}件  幾何平均 ×${gm(both.map(p => p.ttw.ratio / p.bw.ratio)).toFixed(2)}  ttw が速い ${both.filter(p => p.ttw.ratio > p.bw.ratio).length}件`);
}
for (const k of ['ratio', 'whole']) {
    // 両方で比べられた作品だけの、web 版と native 版の比
    const both = Object.values(results).filter(r => r.pairs.ttw?.[k] > 0 && r.pairs.native?.[k] > 0 && r.pairs.ttw.at === r.pairs.native.at).map(r => [r.pairs.native[k] / r.pairs.ttw[k], r.id, r.title]).sort((a, b) => a[0] - b[0]);
    if (both.length) console.log(`web 版に対する native の速さ${k === 'whole' ? ' (ペンの描画命令も含めると)' : ''}: ${both.length}件  幾何平均 ×${gm(both.map(x => x[0])).toFixed(2)}  中央値 ×${both[both.length >> 1][0].toFixed(2)}  負け ${both.filter(x => x[0] < 1).length}件${both.filter(x => x[0] < 1).map(([x, i, t]) => ` ${i} ${t.slice(0, 16)} ×${x.toFixed(2)}`).join(',')}`);
}
{
    const wrong = Object.entries(results).filter(([, r]) => r.pairs.native?.why?.includes('不一致') && r.pairs.ttw && !r.pairs.ttw.why?.includes('不一致'));
    if (Object.values(results).some(r => r.pairs.ttw && r.pairs.native)) console.log(`native だけが食い違う作品: ${wrong.length}件${wrong.map(([i, r]) => ` ${i} (${r.pairs.native.why})`).join(',')}`);
}
{
    // ttw の誤りの疑いが濃いもの: FastWarp は TurboWarp と同じ所まで合っているのに、ttw だけが食い違う
    const wrong = Object.entries(results).filter(([, r]) => r.pairs.ttw?.why?.includes('不一致') && r.pairs.bw && !r.pairs.bw.why?.includes('不一致'));
    if (Object.values(results).some(r => r.pairs.ttw && r.pairs.bw)) console.log(`ttw だけが食い違う作品: ${wrong.length}件${wrong.map(([i, r]) => ` ${i} ${r.title.slice(0, 20)} (${r.pairs.ttw.why})`).join(',')}`);
}
server.close();
process.exit(0);
