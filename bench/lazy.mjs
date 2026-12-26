// 画面に出さないステップのペンを省いても、見える絵が同じかを全作品で調べる: node bench/lazy.mjs [--steps n] [--jobs n] [id...]
// 1〜4ステップごとに1度だけ描きながら、省く場合と省かない場合の画面の画素を比べる
import {arg, ids, launch, serve, titles} from './common.mjs';

const steps = arg('steps', 160), {base, close} = await serve(), browser = await launch(), queue = ids(), bad = [];
let done = 0, saved = [0, 0];
await Promise.all(Array.from({length: arg('jobs', 4)}, async () => {
    while (queue.length) {
        const id = queue.shift(), page = await browser.newPage(), errors = [];
        page.on('pageerror', e => errors.push(String(e.message)));
        try {
            await page.goto(`${base}lazy.html`);
            await page.waitForFunction('window.lazyReady');
            const compare = () => Promise.race([page.evaluate((i, n) => window.compareLazy(i, n), id, steps), new Promise((_, ng) => setTimeout(() => ng(new Error('時間切れ')), 40000).unref())]);
            let r = await compare();
            // 半透明の縁は、ペン画面を通すか直に描くかで ±1〜2 階調ずれることがある。
            // SVG は、初めて描くときだけ Chrome のキャッシュの具合で写りが変わる (省かない同士でもずれる)。省いたせいなら何度やってもずれる
            for (let k = 0; k < 3 && r.worst > 2; k++) r = await compare();
            done++; saved[0] += r.commands[0]; saved[1] += r.commands[1];
            if (r.worst > 2 || errors.length || !r.looks) { bad.push(id); console.log(`${id} ${titles[id]}: 最大 ${r.worst} 階調, ${(r.most * 100).toFixed(3)}% の画素 (${r.looks}回) ${errors[0] || ''}`); }
        } catch (e) { bad.push(id); console.log(`${id} ${titles[id]}: ${String(e.message).split('\n')[0]}`); }
        page.close().catch(() => {});
    }
}));
console.log(`${done}件を比較、要確認 ${bad.length}件。GPU に渡した線 ${(saved[0] / 1e6).toFixed(1)} → ${(saved[1] / 1e6).toFixed(1)} 百万本`);
await browser.close(); close();
