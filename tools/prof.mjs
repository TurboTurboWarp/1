// Nodeで実行して関数別の時間を表示: node tools/prof.mjs <id> <フレーム数>
import fs from 'node:fs';
import inspector from 'node:inspector';
import {unzip} from '../web/sb3.js';
import {Core} from '../web/core.js';
const [id, n] = process.argv.slice(2);
const mod = await WebAssembly.compile(fs.readFileSync('dist/ttw.wasm'));
const files = await unzip(new Uint8Array(fs.readFileSync(`projects/${id}.sb3`)));
let now = 1.7e12, t = 0;
const c = await Core.load(mod, files.get('project.json'), {debug: false, names: true, js_now: () => now, js_elapsed: s => (s ? (t = 0) : t++)});
c.info.costumes.forEach((s, i) => c.rt.set_skin(i, 100, 100, 50, 50, 0, 1));
c.rt.ready(); c.rt.seed(1, 2, 3, 4); c.rt.green_flag();
const s = new inspector.Session(); s.connect();
const post = (m, p) => new Promise((ok, ng) => s.post(m, p, (e, r) => (e ? ng(e) : ok(r))));
await post('Profiler.enable'); await post('Profiler.setSamplingInterval', {interval: 200}); await post('Profiler.start');
const a = performance.now();
for (let i = 1; i <= n; i++) { now += 1000 / c.info.fps; c.rt.step(); }
const total = performance.now() - a;
const {profile} = await post('Profiler.stop');
const self = new Map(), dt = profile.timeDeltas, byId = new Map(profile.nodes.map(x => [x.id, x]));
profile.samples.forEach((x, i) => { const f = byId.get(x).callFrame; let k = f.functionName || '(anon)'; const m = /wasm-function\[(\d+)\]/.exec(k); if (m && !f.url.includes('ttw.wasm')) k = `#${m[1]} ${c.text(c.rt.func_name(m[1] - c.imports))}`; self.set(k, (self.get(k) || 0) + dt[i]); });
console.log(`${total.toFixed(0)}ms`, c.times);
for (const [k, v] of [...self].sort((a, b) => b[1] - a[1]).slice(0, 25)) console.log(`${(v / 1000).toFixed(1).padStart(8)}ms  ${k}`);
fs.writeFileSync('bench/out/last.wasm', c.code);
// ランタイム関数がどこから呼ばれているか
const parent = new Map();
for (const x of profile.nodes) for (const c2 of x.children || []) parent.set(c2, x);
const nm = f => { const m = /wasm-function\[(\d+)\]/.exec(f.functionName); return m && !f.url.includes('ttw.wasm') ? `#${m[1]}` : f.functionName.replace(/^_R.*?3ttw/, ''); };
const chain = new Map();
profile.samples.forEach((x, i) => { let q = byId.get(x), p = [nm(q.callFrame)]; if (p[0][0] === '#') return; while ((q = parent.get(q.id)) && p.length < 5) { p.push(nm(q.callFrame)); if (p.at(-1)[0] === '#') break; } const k = p.join(' < '); chain.set(k, (chain.get(k) || 0) + dt[i]); });
console.log('--');
for (const [k, v] of [...chain].sort((a, b) => b[1] - a[1]).slice(0, 14)) console.log(`${(v / 1000).toFixed(1).padStart(8)}ms  ${k.slice(0, 200)}`);
