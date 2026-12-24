// ランタイム関数の呼び出し回数と引数の例: node tools/calls.mjs <id> <フレーム数> <関数名...>
import fs from 'node:fs';
import {unzip} from '../web/sb3.js';
import {Core} from '../web/core.js';
const [id, n, ...fns] = process.argv.slice(2);
const mod = await WebAssembly.compile(fs.readFileSync('dist/ttw.wasm'));
const files = await unzip(new Uint8Array(fs.readFileSync(`projects/${id}.sb3`)));
let now = 1.7e12, t = 0, on = false;
const count = new Map();
const show = v => { if (typeof v !== 'bigint') return String(v); const u = BigInt.asUintN(64, v), g = u >> 48n; if (g === 0xFFFBn) { let s = ''; for (let k = 0n; k < 6n; k++) { const c = Number(u >> (k * 8n) & 255n); if (c) s += String.fromCharCode(c); } return JSON.stringify(s); } if (g === 0xFFF9n) return 'heap'; if (g === 0xFFFAn) return u & 1n ? 'true' : 'false'; return 'num'; };
const c = await Core.load(mod, files.get('project.json'), {names: true, js_now: () => now, js_elapsed: s => (s ? (t = 0) : t++), wrap: r => { for (const f of fns) { const g = r[f]; r[f] = (...a) => { if (on) { const at = /wasm-function\[(\d+)\]/.exec(new Error().stack.split('\n').find(l => l.includes('wasm-function') && !l.includes('ttw.wasm')) || '')?.[1]; const k = `${f}(${a.map(show).join(', ')}) #${at}`; count.set(k, (count.get(k) || 0) + 1); } return g(...a); }; } }});
c.info.costumes.forEach((s, i) => c.rt.set_skin(i, 100, 100, 50, 50, 0, 1));
c.rt.ready(); c.rt.seed(1, 2, 3, 4); c.rt.green_flag();
for (let i = 1; i <= n; i++) { on = i > n - 3; now += 1000 / c.info.fps; c.rt.step(); }
let tot = 0; for (const v of count.values()) tot += v;
console.log('3フレームの合計', tot);
for (const [k, v] of [...count].sort((a, b) => b[1] - a[1]).slice(0, 25)) console.log(String(v).padStart(8), k, c.text(c.rt.func_name(+k.match(/#(\d+)/)?.[1] - c.imports)));
