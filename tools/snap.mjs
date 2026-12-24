// 生成物の指紋。最適化に関係しない変更で出力が変わらないことを確かめる: node tools/snap.mjs > a.txt
import fs from 'node:fs';
import {createHash} from 'node:crypto';
import {unzip} from '../web/sb3.js';
import {Core} from '../web/core.js';
const mod = await WebAssembly.compile(fs.readFileSync('dist/ttw.wasm'));
for (const f of fs.readdirSync('projects').sort()) {
    const j = (await unzip(new Uint8Array(fs.readFileSync(`projects/${f}`)))).get('project.json');
    const c = await Core.load(mod, j, {});
    c.rt.ready(); c.rt.seed(1, 2, 3, 4);
    const h = x => createHash('md5').update(x).digest('hex').slice(0, 10);
    console.log(f, c.code.length, h(c.code), h(c.text(c.rt.dump())));
}
