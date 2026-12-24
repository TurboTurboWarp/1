// プロジェクトID → sb3。 使い方: node tools/fetch.mjs [id...] (省略時は bench/projects.json 全部)
// 出力: projects/<id>.sb3。取得済みはスキップ。
import fs from 'node:fs';
import path from 'node:path';
import {fileURLToPath} from 'node:url';
import {fetchSb3} from '../web/sb3.js';

const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '..');
const dir = path.join(root, 'projects');
fs.mkdirSync(dir, {recursive: true});
let ids = process.argv.slice(2);
if (!ids.length) ids = JSON.parse(fs.readFileSync(path.join(root, 'bench/projects.json'), 'utf8')).map(p => p.id);
const failed = [];
const queue = ids.filter(id => !fs.existsSync(path.join(dir, `${id}.sb3`)));
await Promise.all(Array.from({length: 4}, async () => {
    while (queue.length) {
        const id = queue.shift();
        try {
            const data = await fetchSb3(id);
            fs.writeFileSync(path.join(dir, `${id}.sb3`), data);
            console.log(`${id} ${(data.length / 1e6).toFixed(2)}MB`);
        } catch (e) {
            failed.push(id);
            console.error(`${id} FAILED ${e.message}`);
        }
    }
}));
if (failed.length) { console.error('failed:', failed.join(' ')); process.exitCode = 1; }
