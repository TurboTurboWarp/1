// 使い方: node bench/run.mjs [--verify] [--frames N] [--budget ms] [--shot] [--jobs N] [--warm] [id...]
// --warm: 再生画面と同じく、先にコンパイラを暖める。
// --rehearse ms: 緑の旗の前に、裏の Worker で試走する時間 (再生画面は 1500)。
// --verify: 毎回状態を比較 (時間は参考値)。省略時: 時間だけ測る。
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import os from 'node:os';
import puppeteer from 'puppeteer-core';

const arg = (n, d) => { const i = process.argv.indexOf(`--${n}`); return i < 0 ? d : typeof d === 'boolean' ? true : Number(process.argv[i + 1]); };
const verify = arg('verify', false), shot = arg('shot', false), frames = arg('frames', 120), budget = arg('budget', 15000), jobs = arg('jobs', 1), warm = arg('warm', false), rehearse = arg('rehearse', 0);
const args = process.argv.slice(2);
let ids = args.filter((a, i) => /^\d+$/.test(a) && !/^--(frames|budget|jobs|rehearse)$/.test(args[i - 1] || ''));
const titles = Object.fromEntries(JSON.parse(fs.readFileSync('bench/projects.json')).map(p => [p.id, p.title]));
if (!ids.length) ids = Object.keys(titles).filter(id => fs.existsSync(`projects/${id}.sb3`));

const types = {'.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm'};
const server = http.createServer((q, s) => {
    const f = path.join('.', path.normalize(decodeURIComponent(q.url.split('?')[0])));
    if (!fs.existsSync(f)) { s.writeHead(404); return s.end(); }
    // 分離されたページでは時計の刻みが 100µs → 5µs になる
    s.writeHead(200, {'content-type': types[path.extname(f)] || 'application/octet-stream', 'cross-origin-opener-policy': 'same-origin', 'cross-origin-embedder-policy': 'require-corp'});
    fs.createReadStream(f).pipe(s);
}).listen(0);
const base = `http://localhost:${server.address().port}/bench/page.html`;
const find = () => {
    if (process.env.CHROME) return process.env.CHROME;
    const d = path.join(os.homedir(), '.cache/puppeteer/chrome');
    const v = fs.readdirSync(d).sort().pop();
    const s = path.join(d, v, fs.readdirSync(path.join(d, v))[0]);
    return path.join(s, 'Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing');
};
const launch = () => puppeteer.launch({executablePath: find(), headless: true, protocolTimeout: 180000, args: ['--enable-gpu', '--use-angle=metal', '--ignore-gpu-blocklist', ...(process.env.CHROME_ARGS || '').split(' ').filter(Boolean)]});

let browser = await launch();
// この作品は60フレーム台で TurboWarp の1フレームが数分になる
const LIMIT = {1236379243: 60};

const run = async (fn, id, opt) => {
    const page = await browser.newPage();
    const logs = [];
    page.on('pageerror', e => logs.push(String(e.message || e)));
    try {
        await page.goto(base);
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
        const q = a.rounds.findIndex((r, i) => r !== b.rounds[i]);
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
        const a = await run('runReference', id, {frames: Math.min(frames, LIMIT[id] || frames), budget, verify, shot});
        const b = await run('runTtw', id, {frames: a.frames || frames, budget: 60000, verify, shot, warm, rehearse});
        const r = {id, title: titles[id], frames: a.frames, tw: a.total, ttw: b.total, twCompile: a.compile, twParse: a.parse, ttwCompile: b.compile, times2: b.times2, rehearsed: b.rehearsed, hits: b.hits, error: b.error, refError: a.error, logs: b.logs};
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
fs.writeFileSync(`bench/out/${verify ? 'verify' : 'time'}.json`, JSON.stringify(results, null, 1));
if (verify) console.log(`一致 ${results.filter(r => !r.error && !r.refError && !r.diff).length} / 差異 ${results.filter(r => r.diff).length} / エラー ${results.filter(r => r.error).length} / 比較不能 ${results.filter(r => r.refError).length}`);
await browser.close();
server.close();
