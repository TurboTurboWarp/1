// FastWarp の基準で測る用意: 計測台 (FastWarp)・録画 (pianola)・TurboWarp の固定版・作品を bench/out/replay に揃える
//   node bench/replay-setup.mjs [番号...]
import {execFileSync} from 'node:child_process';
import fs from 'node:fs';

const PINS = {
    fastwarp: ['https://github.com/rbstxt/fastwarp', '9a265c70caba7ec7aefef1e29a4df0c8efd01b50'],
    pianola: ['https://github.com/TurboWarp/pianola', '895c94ac6ede4764cbe06391abdf5c398137c9c0']
};
const root = 'bench/out/replay', engine = `${root}/fastwarp/engine`;
const run = (cmd, args, cwd = '.') => execFileSync(cmd, args, {cwd, stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 1 << 28}).toString();
fs.mkdirSync(root, {recursive: true});
for (const [name, [url, commit]] of Object.entries(PINS)) {
    const dir = `${root}/${name}`;
    if (fs.existsSync(`${dir}/.git`)) continue;
    run('git', ['init', '-q', dir]);
    run('git', ['fetch', '-q', '--depth', '1', url, commit], dir);
    run('git', ['checkout', '-q', 'FETCH_HEAD'], dir);
}
if (!fs.existsSync(`${engine}/tools/ref/dist/ref.js`)) { run('sh', ['tools/ref/setup.sh'], engine); run('node', ['tools/ref/build.mjs'], engine); }
const only = process.argv.slice(2).filter(a => /^\d+$/.test(a));
run('node', ['tools/conform/replay-wide.mjs', '../../pianola', '../../manifest.json', '--part', '0/1'], engine);
const all = JSON.parse(fs.readFileSync(`${root}/manifest.json`)).map(x => x.id).filter(id => (!only.length || only.includes(id)) && !fs.existsSync(`${engine}/corpus/replay/${id}/assets`));
// 取得は8件ずつ並べる
const parts = Array.from({length: 8}, (_, k) => all.filter((_, i) => i % 8 === k)).filter(p => p.length);
const {spawn} = await import('node:child_process');
await Promise.all(parts.map(p => new Promise((ok, ng) => spawn('node', ['tools/conform/fetch-replay.mjs', '--manifest', '../../manifest.json', '--ids', p.join()], {cwd: engine, stdio: ['ignore', 'ignore', 'inherit']}).on('exit', c => (c ? ng(new Error(`取得に失敗: ${p.join()}`)) : ok())))));
console.log(`${JSON.parse(fs.readFileSync(`${root}/manifest.json`)).length}件`);
