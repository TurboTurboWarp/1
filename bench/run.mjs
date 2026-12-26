// 使い方: node bench/run.mjs [--verify] [--frames N] [--budget ms] [--shot] [--jobs N] [--warm] [id...]
// --warm: 再生画面と同じく、先にコンパイラを暖める。
// --rehearse ms: 緑の旗の前に、裏の Worker で試走する時間 (再生画面は 1500)。
// --verify: 毎回状態を比較 (時間は参考値)。省略時: 時間だけ測る。
// --base ファイル: TurboWarp の時間は前の計測結果から取り、ttw だけを測る。--out 名前: 結果の保存先 (bench/out/名前.json)。--every n: n 件おきに選ぶ。
// --keep: 検証で TurboWarp 側の結果を bench/out/ref/ に残し、次からはそれと比べる。
// --native: デスクトップ用の native 版を、Electron の contextIsolation の画面で動かす (TurboWarp も同じ画面で動く)。--level 0〜3: 最適化の段。
// --electron: web 版を Electron で動かす (native と同じ V8・同じ字形で比べるとき)。--part i/n: n 等分した i 番目だけ (native は窓が1つなので、並べるにはこれで分ける)。
import fs from 'node:fs';
import {arg, ids as projectIds, launch as launchWeb, launchNative, serve, titles} from './common.mjs';

const verify = arg('verify', false), shot = arg('shot', false), frames = arg('frames', 120), budget = arg('budget', 15000), jobs = arg('jobs', 1), warm = arg('warm', false), rehearse = arg('rehearse', 0), base0 = arg('base', ''), every = arg('every', 1), keep = arg('keep', false), name = arg('out', verify ? 'verify' : 'time');
const [part, parts] = arg('part', '0/1').split('/').map(Number), ids = projectIds().filter((_, i) => i % every === 0).filter((_, i) => i % parts === part);
const known = base0 ? new Map(JSON.parse(fs.readFileSync(base0)).map(x => [x.id, x])) : null;
const {base, close} = await serve();

const native = arg('native', false) && {ticks: true, wait: true, level: arg('level', 1)}, electron = native || arg('electron', false), launch = electron ? launchNative : launchWeb;
// Electron の画面は1つなので、並べるときは窓ごと増やす
if (electron && jobs > 1) throw new Error('Electron では --jobs は使えない。--part i/n で分ける');
let browser = await launch();
// この作品は60フレーム台で TurboWarp の1フレームが数分になる
const LIMIT = {1236379243: 60};

const run = async (fn, id, opt) => {
    const page = await browser.newPage();
    const logs = [];
    page.on('pageerror', e => logs.push(String(e.message || e)));
    try {
        await page.goto(`${base}page.html`);
        await page.waitForFunction('window.ready');
        // MEMO_CHECK=1: 再利用できると判断しても本体を実行し、控えと同じか調べる (MEMO=1 で結果を表示)。MEMO_RANGE=a,b: 再利用する手続き・ループを番号で絞る (差異の原因を探すとき)
        if (process.env.MEMO_CHECK) await page.evaluate('window.memoCheck = true');
        if (process.env.MEMO_RANGE) await page.evaluate(`window.memoRange = [${process.env.MEMO_RANGE}]`);
        if (process.env.NODRAW) await page.evaluate('window.nodraw = true');
        if (fn === 'runReference') await page.addScriptTag({url: 'out/reference.js'});
        if (!process.env.PROF || fn !== 'runTtw') return await page.evaluate((f, i, o) => window[f](i, o), fn, id, opt);
        const cdp = await page.createCDPSession();
        await cdp.send('Profiler.enable'); await cdp.send('Profiler.setSamplingInterval', {interval: 200}); await cdp.send('Profiler.start');
        const res = await page.evaluate((f, i, o) => window[f](i, o), fn, id, opt);
        const {profile} = await cdp.send('Profiler.stop');
        const t = new Map(), at = new Map(profile.nodes.map(x => [x.id, x.callFrame.functionName || '(anon)']));
        profile.samples.forEach((s, i) => t.set(at.get(s), (t.get(at.get(s)) || 0) + profile.timeDeltas[i] / 1000));
        for (const [k, v] of [...t].sort((a, b) => b[1] - a[1]).slice(0, 14)) console.log(`  ${v.toFixed(1).padStart(8)}ms ${k}`);
        return res;
    } catch (e) {
        // 終わらないページは閉じられず、後の計測まで遅くする
        if (/timed out/.test(e.message) && jobs === 1) { browser.process().kill('SIGKILL'); browser = await launch(); }
        return {error: String(e.message).split('\n')[0], logs};
    } finally { page.close().catch(() => {}); }
};

const reference = async id => {
    const opt = {frames: Math.min(frames, LIMIT[id] || frames), budget, verify, shot}, dir = electron ? 'bench/out/ref-electron' : 'bench/out/ref', f = `${dir}/${id}-${opt.frames}-${budget}.json`;
    if (!keep || !verify || shot) return run('runReference', id, opt);
    if (fs.existsSync(f)) return JSON.parse(fs.readFileSync(f));
    const a = await run('runReference', id, opt);
    if (!a.error) { fs.mkdirSync(dir, {recursive: true}); fs.writeFileSync(f, JSON.stringify(a)); }
    return a;
};

/** 最初に食い違った場所 */
const compare = (a, b, names) => {
    const sk = a.skins.map((s, i) => [s, b.skins[i]]).filter(([s, t]) => s.slice(1).some((v, i) => v !== t[i]));
    const pre = sk.length ? `skin${sk.length}: ${sk.slice(0, 2).map(x => JSON.stringify(x)).join(' ')} ` : '';
    for (const f of Object.keys(a.checks)) {
        const x = a.checks[f], y = b.checks[f];
        if (!y) return `f${f}: なし`;
        const d = [];
        if (x.state.length !== y.state.length) d.push(`target数 ${x.state.length}/${y.state.length}`);
        else x.state.forEach(([n, vars], i) => {
            const [m, w] = y.state[i];
            if (n !== m) return d.push(`target ${n}/${m}`);
            for (const k in vars) if (!/^uid\d+$/.test(k)) if (!w[k] || vars[k][0] !== w[k][0]) d.push(`${n}:${names[k] || k} TW=${vars[k][1]} ttw=${w[k]?.[1]}`);
        });
        if (x.trace !== y.trace) d.push('ペン列');
        // native は時計を自分で数えるので、周回数はここからは見えない
        const q = native ? -1 : a.rounds.findIndex((r, i) => r !== b.rounds[i]);
        if (d.length) return `${q >= 0 ? `周回f${q + 1}:${a.rounds[q]}/${b.rounds[q]} ` : ''}${pre}f${f}: ${d.length}件 ${d.slice(0, 4).join(' / ')}`;
    }
    return pre || null;
};
const results = [];
const queue = [...ids];
fs.mkdirSync('bench/out', {recursive: true});
await Promise.all(Array.from({length: jobs}, async () => {
    while (queue.length) {
        const id = queue.shift();
        const k = known?.get(id);
        const a = k ? {frames: k.frames, total: k.tw, compile: k.twCompile, parse: k.twParse, error: k.refError} : await reference(id);
        const b = await run('runTtw', id, {frames: a.frames || frames, budget: 60000, verify, shot, warm, rehearse, native});
        const r = {id, title: titles[id], ttwTimes: b.times, frames: a.frames, tw: a.total, ttw: b.total, twCompile: a.compile, twParse: a.parse, ttwCompile: b.compile, times2: b.times2, native: b.native, rehearsed: b.rehearsed, hits: b.hits, error: b.error, refError: a.error, logs: b.logs};
        if (native && !b.error && b.native !== true) r.error = `native で動いていない: ${b.native}`;
        if (!a.error && !b.error && verify) r.diff = compare(a, b, a.names);
        if (shot) for (const [n, x] of [['tw', a], ['ttw', b]]) if (x.shot) fs.writeFileSync(`bench/out/${id}-${n}.png`, Buffer.from(x.shot.split(',')[1], 'base64'));
        if (a.pen && b.pen) {
            // ペン画面の画素差
            const x = Buffer.from(a.pen, 'base64'), y = Buffer.from(b.pen, 'base64');
            let n = 0, max = 0, first;
            for (let i = 0; i < x.length; i += 4) { const d = Math.max(...[0, 1, 2, 3].map(k => Math.abs(x[i + k] - y[i + k]))); if (d) { n++; max = Math.max(max, d); first ??= [i / 4 % 480, Math.floor(i / 1920), [...x.subarray(i, i + 4)], [...y.subarray(i, i + 4)]]; } }
            r.pen = {n, max, first: JSON.stringify(first)};
        }
        if (a.times && b.times) { const tail = t => { const s = t.slice(t.length >> 1).sort((p, q) => p - q); return s[s.length >> 1]; }; r.twFrame = tail(a.times); r.ttwFrame = tail(b.times); }
        if (k) { r.twFrame = k.twFrame; if (b.times) { const s = b.times.slice(b.times.length >> 1).sort((p, q) => p - q); r.ttwFrame = s[s.length >> 1]; } }
        if (process.env.MEMO) console.log(b.memo);
        results.push(r);
        const st = r.refError ? `REF-ERR ${r.refError}` : r.error ? `ERR ${r.error.slice(0, 200)}` : verify ? (r.diff ? `差異 ${r.diff}` : '一致') : '';
        if (shot && a.plog !== b.plog && a.plog && b.plog) { const x = a.plog.split(','), y = b.plog.split(','), i = x.findIndex((v, i) => v !== y[i]); console.log('  ペン列', i, x.length, y.length, '\n   TW ', x.slice(Math.max(0, i - 12), i + 12).join(' '), '\n   ttw', y.slice(Math.max(0, i - 12), i + 12).join(' ')); }
        if (shot && a.tlog && b.tlog) { const i = a.tlog.findIndex((t, i) => t !== b.tlog[i]); fs.writeFileSync(`bench/out/${id}-tw.log`, a.tlog.join('\n')); fs.writeFileSync(`bench/out/${id}-ttw.log`, b.tlog.join('\n'));
            if (i >= 0) console.log('  色判定', i, a.tlog.length, b.tlog.length, '\n   TW ', a.tlog.slice(i - 6, i + 3).join(' | '), '\n   ttw', b.tlog.slice(i - 6, i + 3).join(' | ')); }
        if (r.pen) console.log(`  ペン画素差 ${r.pen.n} 最大 ${r.pen.max} ${r.pen.first}`);
        console.log(`${id} ${String(r.title).slice(0, 28).padEnd(28)} ${String(r.frames).padStart(4)}f TW ${r.tw?.toFixed(0)}ms ttw ${r.ttw?.toFixed(0)}ms ×${(r.tw / r.ttw).toFixed(1)} ${st}`.slice(0, 460));
    }
}));
fs.writeFileSync(`bench/out/${name}.json`, JSON.stringify(results, null, 1));
if (verify) console.log(`一致 ${results.filter(r => !r.error && !r.refError && !r.diff).length} / 差異 ${results.filter(r => r.diff).length} / エラー ${results.filter(r => r.error).length} / 比較不能 ${results.filter(r => r.refError).length}`);
await browser.close();
close();
if (electron) process.exit();
