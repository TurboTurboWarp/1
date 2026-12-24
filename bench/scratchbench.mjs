// ScratchBench (https://scratchbench.mistium.com) の performance スイートを TurboWarp と ttw で実行して比べる。
// 使い方: node bench/scratchbench.mjs [--reps N] [--only tw|ttw] [--rehearse ms]
// 用意: git clone https://github.com/gradylink/scratch-bench && npx fractch to projects/scratchbench.sb3 from scratch-bench/performance/project
// 採点は本家 site/shared/scoring.ts と同じ (分野ごとの幾何平均を、分野の重みで幾何平均)。時計は本物、30fps。
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import os from 'node:os';
import puppeteer from 'puppeteer-core';

const CATEGORIES = [
    ['loops', 1, /^loops_/], ['variables', 1, /^vars_/], ['math', 1, /^math_/], ['strings', 1, /^str_/], ['lists', 1, /^list_/],
    ['algorithms', 1.25, /^algo_/], ['applications', 1.5, /^app_/], ['scheduler', 1.25, /^sched_/]
];
const arg = (n, d) => { const i = process.argv.indexOf(`--${n}`); return i < 0 ? d : process.argv[i + 1]; };
const reps = +arg('reps', 1), only = arg('only', ''), rehearse = +arg('rehearse', 0), FILE = 'projects/scratchbench.sb3';
if (!fs.existsSync(FILE)) { console.error(`${FILE} がありません (作り方はこのファイルの先頭)`); process.exit(1); }

const types = {'.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm'};
const server = http.createServer((q, s) => {
    const f = path.join('.', path.normalize(decodeURIComponent(q.url.split('?')[0])));
    if (!fs.existsSync(f)) { s.writeHead(404); return s.end(); }
    s.writeHead(200, {'content-type': types[path.extname(f)] || 'application/octet-stream', 'cross-origin-opener-policy': 'same-origin', 'cross-origin-embedder-policy': 'require-corp'});
    fs.createReadStream(f).pipe(s);
}).listen(0);
const find = () => {
    if (process.env.CHROME) return process.env.CHROME;
    const d = path.join(os.homedir(), '.cache/puppeteer/chrome'), v = fs.readdirSync(d).sort().pop();
    return path.join(d, v, fs.readdirSync(path.join(d, v))[0], 'Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing');
};

/** ページの中で動く。出力リストの行を返す */
const inPage = async (engine, rehearse) => {
    const {unzip} = await import('/web/sb3.js');
    const files = await unzip(new Uint8Array(await (await fetch('/projects/scratchbench.sb3')).arrayBuffer()));
    const canvas = document.getElementById('c');
    let step, lines;
    if (engine === 'tw') {
        const {VirtualMachine, RenderWebGL, ScratchStorage, BitmapAdapter} = window.Reference;
        const vm = new VirtualMachine(), storage = new ScratchStorage();
        storage.addHelper({load: (type, id, format) => { const d = files.get(`${id}.${format}`); return Promise.resolve(d ? storage.createAsset(type, format, d, id) : null); }}, 200);
        vm.attachStorage(storage); vm.attachRenderer(new RenderWebGL(canvas)); vm.attachV2BitmapAdapter(new BitmapAdapter());
        await vm.loadProject(JSON.parse(new TextDecoder().decode(files.get('project.json'))));
        vm.runtime.currentStepTime = 1000 / 30;
        const out = Object.values(vm.runtime.getTargetForStage().variables).find(v => v.type === 'list' && v.name === 'output');
        vm.greenFlag();
        step = () => vm.runtime._step();
        lines = () => out.value.map(String);
    } else {
        const {Player} = await import('/web/player.js');
        const p = await Player.load(await WebAssembly.compileStreaming(fetch('/dist/ttw.wasm')), files, canvas, {audio: false, rehearse});
        await p.rehearsal;
        const i = p.core.info.vars.findIndex(v => v[1] === 'output' && v[3]);
        p.greenFlag();
        step = () => { p.step(); if (p.error) throw p.error; };
        lines = () => { const n = p.rt.list_count(i); return n ? p.core.text(p.rt.list_rows(i, 0, n)).split('\u0001') : []; };
    }
    for (let due = performance.now(); ;) {
        step();
        const l = lines();
        if (l.at(-1) === 'DONE') return l;
        due = Math.max(due + 1000 / 30, performance.now());
        await new Promise(r => setTimeout(r, due - performance.now()));
    }
};
const runs = {tw: [], ttw: []};
for (let r = 0; r < reps; r++) {
    for (const e of r % 2 ? ['ttw', 'tw'] : ['tw', 'ttw']) {
        if (only && only !== e) continue;
        // 前の実行の JIT やメモリの影響を受けないよう、毎回ブラウザごと新しくする
        const browser = await puppeteer.launch({executablePath: find(), headless: true, protocolTimeout: 600000, args: ['--enable-gpu', '--use-angle=metal', '--ignore-gpu-blocklist']});
        const page = await browser.newPage();
        page.on('pageerror', x => console.error(String(x)));
        await page.goto(`http://localhost:${server.address().port}/bench/blank.html`);
        if (e === 'tw') await page.addScriptTag({url: '/bench/out/reference.js'});
        const rows = await page.evaluate(inPage, e, rehearse);
        runs[e].push(Object.fromEntries(rows.map(l => l.split(' | ')).filter(c => c.length === 6 && c[0] !== 'id').map(c => [c[0], {rate: +c[3], sum: c[5]}])));
        await browser.close();
    }
}
server.close();
const median = a => { const s = a.filter(x => x > 0).sort((p, q) => p - q); return s.length ? (s[(s.length - 1) >> 1] + s[s.length >> 1]) / 2 : 0; };
const of = e => { const o = {}; for (const id of Object.keys(runs[e][0] || {})) o[id] = median(runs[e].map(r => r[id]?.rate)); return o; };
const gm = l => { let s = 0, w = 0; for (const [v, k] of l) if (v > 0) { s += k * Math.log(v); w += k; } return w ? Math.exp(s / w) : 0; };
const score = o => { const c = Object.fromEntries(CATEGORIES.map(([n, , re]) => [n, gm(Object.keys(o).filter(k => re.test(k)).map(k => [o[k], 1]))])); return {...c, total: gm(CATEGORIES.map(([n, w]) => [c[n], w]))}; };
const a = of('tw'), b = of('ttw'), sa = score(a), sb = score(b), num = x => x.toFixed(x < 100 ? 2 : 0).padStart(10);
for (const id of Object.keys({...a, ...b})) {
    const s = runs.tw[0]?.[id]?.sum, t = runs.ttw[0]?.[id]?.sum;
    // スケジューラの検査値は「間に合った回数」なので毎回違う
    console.log(`${id.padEnd(18)} TW${num(a[id] || 0)}  ttw${num(b[id] || 0)}  ×${((b[id] || 0) / (a[id] || 1)).toFixed(2)}${s !== undefined && t !== undefined && s !== t && !id.startsWith('sched_') ? `  結果が違う ${s} / ${t}` : ''}`);
}
console.log('');
for (const k of [...CATEGORIES.map(c => c[0]), 'total']) console.log(`${k.padEnd(18)} TW${num(sa[k])}  ttw${num(sb[k])}  ×${(sb[k] / sa[k]).toFixed(2)}`);
fs.writeFileSync('bench/out/scratchbench.json', JSON.stringify({tw: a, ttw: b, score: {tw: sa, ttw: sb}}, null, 1));
