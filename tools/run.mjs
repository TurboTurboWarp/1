// Node で画面なし実行 (デバッグ用): node tools/run.mjs <id> <フレーム数>
import fs from 'node:fs';
import {unzip} from '../web/sb3.js';
import {Core} from '../web/core.js';
const [id, n] = process.argv.slice(2);
const mod = await WebAssembly.compile(fs.readFileSync('dist/ttw.wasm'));
const files = await unzip(new Uint8Array(fs.readFileSync(`projects/${id}.sb3`)));
let now = 1.7e12, t = 0, start = 0;
const c = await Core.load(mod, files.get('project.json'), {debug: true, js_now: () => now, js_elapsed: s => { if (s) { t = 0; return 0; } if (Date.now() - start > 5000) return 1e9; return t++ % 20; }});
console.log(c.times, 'wasm', c.code.length, 'funcs', c.info.funcs);
fs.writeFileSync('bench/out/last.wasm', c.code);
c.info.costumes.forEach((s, i) => c.rt.set_skin(i, 100, 100, 50, 50, 0, 1));
c.rt.ready(); c.rt.seed(1, 2, 3, 4); c.rt.green_flag();
for (let i = 1; i <= n; i++) { now += 1000 / c.info.fps; start = Date.now(); const a = performance.now(); try { c.rt.step(); } catch (e) { console.log(String(e.stack).slice(0, 900)); for (const m of String(e.stack).matchAll(/wasm-function\[(\d+)\]/g)) { const f = m[1] - c.imports; if (f >= 0) console.log(m[1], c.text(c.rt.func_name(f))); } break; } if (i < 5 || i % 20 === 0) console.log(i, (performance.now() - a).toFixed(1) + 'ms', 'threads', c.rt.thread_count(), 'mem', c.memory.buffer.byteLength >> 20); }
