// 全プロジェクトをコンパイルし、生成wasmの妥当性と時間を表示
import fs from 'node:fs';
import {unzip} from '../web/sb3.js';
import {Core} from '../web/core.js';
const mod = await WebAssembly.compile(fs.readFileSync('target/wasm32-unknown-unknown/release/ttw.wasm'));
let ids = process.argv.slice(2);
if (!ids.length) ids = fs.readdirSync('projects').map(f => f.replace('.sb3', ''));
const rows = [];
let bad = 0;
for (const id of ids) {
    const files = await unzip(new Uint8Array(fs.readFileSync(`projects/${id}.sb3`)));
    const json = files.get('project.json');
    try {
        const c = await Core.load(mod, json, {});
        rows.push([id, json.length, c.code.length, c.times.codegen, c.times.engine]);
    } catch (e) { bad++; console.log(id, String(e.stack || e).split('\n').slice(0, 6).join('\n   ').slice(0, 700)); }
}
rows.sort((a, b) => b[3] - a[3]);
const med = i => rows.map(r => r[i]).sort((a, b) => a - b)[rows.length >> 1];
for (const r of rows.slice(0, 5)) console.log(`${r[0]} json ${(r[1] / 1e6).toFixed(2)}MB wasm ${(r[2] / 1e3).toFixed(0)}KB codegen ${r[3].toFixed(1)}ms engine ${r[4].toFixed(1)}ms`);
console.log(`ok ${rows.length} bad ${bad}  中央値: codegen ${med(3)?.toFixed(2)}ms engine ${med(4)?.toFixed(2)}ms`);
