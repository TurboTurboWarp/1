// 滑らかさの計測: 実際のサイトを Chrome で開き、画面の更新ごとに「いつの絵が見えたか」を記録する
//   node bench/smooth.mjs [--sites ttw,fastwarp,turbowarp] [--local 組み立てた scratch-gui のフォルダー] [--id 番号] [--fps 250] [--secs 6] [--window] [--slow n] [--out 名前]
//   ttw = 公開中の ttw.kobajin.com / local = --local のフォルダー / --window: 実際のウィンドウで測る / --slow n: CPU を n 倍遅くする
//
// 見方 (画面の更新1回ごと):
//   絵が変わらない場面は除く。
//   むら: 絵の中で進んだ時間と、実際に過ぎた時間の差 (二乗平均)。0 なら完全に滑らか。落とした画面の更新も、ここに現れる
//   歩数: 進んだステップ数の標準偏差。時計ではなく回数で動く作品のむら
//   遅れ: ステップを始めた時刻 (作品の時計) から、それを含む画面の更新が閉じるまで
//   同じ絵・飛び: 絵が進まなかった更新 / 来なかった更新
//   描画: 1回の更新あたりの、画面に描いた回数 (1 を超えた分は誰にも見えない)
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import {arg, launch} from './common.mjs';

const id = arg('id', '1453342536'), fps = arg('fps', 250), secs = arg('secs', 6), local = arg('local', ''), out = arg('out', 'last');
const sites = arg('sites', local ? 'local,fastwarp' : 'ttw,fastwarp').split(',');
const types = {'.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm', '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png'};
const server = http.createServer((q, s) => {
    const f = path.join(local, path.normalize(decodeURIComponent(q.url.split('?')[0])).replace(/\/$/, '/index.html'));
    if (!fs.existsSync(f)) { s.writeHead(404); return s.end(); }
    s.writeHead(200, {'content-type': types[path.extname(f)] || 'application/octet-stream'});
    fs.createReadStream(f).pipe(s);
});
if (local) await new Promise(r => server.listen(0, r));
const URLS = {
    ttw: `https://ttw.kobajin.com/?fps=${fps}#${id}`, fastwarp: `https://fastwarp.org/${id}?fps=${fps}`, turbowarp: `https://turbowarp.org/${id}?fps=${fps}`,
    local: local && `http://localhost:${server.address().port}/?fps=${fps}#${id}`
};

/** ページの中: 描画・ステップ・画面の更新を記録する */
const spy = () => {
    const S = window.__smooth = {on: false, draws: 0, shown: [], late: [], sync: 0, step: {n: 0, t: 0}, seen: null};
    const get = HTMLCanvasElement.prototype.getContext, known = new WeakSet();
    HTMLCanvasElement.prototype.getContext = function (type, opt) {
        const c = get.call(this, type, opt);
        if (!c || !/webgl/.test(type) || known.has(c)) return c;
        known.add(c);
        // 画面 (framebuffer なし) への描き始めだけを数える
        let screen = true;
        const bind = c.bindFramebuffer.bind(c);
        c.bindFramebuffer = (t, f) => { if (t !== c.READ_FRAMEBUFFER) screen = !f; bind(t, f); };
        for (const n of ['clear', 'clearBufferfv']) { const f = c[n].bind(c); c[n] = (...x) => { if (screen) { S.draws++; S.seen = {...S.step}; } f(...x); }; }
        return c;
    };
    S.start = () => {
        const {vm} = window, clock = vm.ttw?.pacer, zero = Date.now() - performance.now();
        vm.runtime.on('BEFORE_EXECUTE', () => { S.step.n++; S.step.t = clock?.running ? clock.now() - zero : performance.now(); });
        // 画面の更新の処理がすべて終わった後 (送り出す直前) を捕まえる
        const box = document.body.appendChild(document.createElement('div'));
        box.style.cssText = 'position:fixed;left:-9px;top:0;height:1px;width:1px';
        let at = 0, called = 0, w = 1;
        new ResizeObserver(() => { if (S.on && S.seen) S.shown.push([at, S.seen.t, S.seen.n, S.draws, called]); }).observe(box);
        const tick = t => { requestAnimationFrame(tick); at = t; called = performance.now(); box.style.width = `${w = 3 - w}px`; };
        requestAnimationFrame(tick);
    };
};
const wait = ms => new Promise(r => setTimeout(r, ms));
const rms = a => Math.sqrt(a.reduce((s, x) => s + x * x, 0) / a.length), mean = a => a.reduce((s, x) => s + x, 0) / a.length;
const at = (a, p) => a.slice().sort((x, y) => x - y)[Math.min(a.length - 1, Math.floor(a.length * p))];

const measure = async site => {
    const browser = await launch({window: arg('window', false)});
    try {
        const page = (await browser.pages())[0];
        if (!arg('window', false)) await page.setViewport({width: 1280, height: 900, deviceScaleFactor: 2});
        await page.evaluateOnNewDocument(spy);
        await page.goto(URLS[site]);
        await page.waitForFunction(() => window.vm?.runtime?.targets.length > 1, {timeout: 40000});
        await wait(3000); // コンパイルと試走
        // 最初の緑の旗は、押すとループも始まる。FastWarp のボタンは canvas の中にあるので、直に始める
        await page.evaluate(() => { window.__smooth.start(); const b = document.querySelector('img[class*=green-flag]'); if (b) b.click(); else { window.vm.start(); window.vm.greenFlag(); } });
        if (arg('slow', 1) > 1) await page.emulateCPUThrottling(arg('slow', 1));
        await wait(6000);
        await page.evaluate(() => { window.__smooth.on = true; });
        await wait(secs * 1000);
        const l = await page.evaluate(() => window.__smooth.shown);
        const engine = await page.evaluate(() => window.vm.blood?.status || (window.vm.ttw ? (window.vm.ttw.active ? 'ttw' : 'scratch-vm') : 'scratch-vm'));
        await page.screenshot({path: `bench/out/smooth-${out}-${site}.png`});
        // 絵が変わらない場面 (5回以上続けて描かれない) は、描くのを省いているだけなので除く
        const all = l.slice(1).map((x, i) => x.map((v, k) => v - l[i][k]));
        let still = 5;
        const d = all.filter((x, i) => {
            if (x[2]) { const after = still >= 5; still = 0; return !after; }
            still++;
            return !(still >= 5 || all.slice(i, i + 6 - still).every(y => !y[2]));
        });
        if (d.length < 10) { console.log(`${site.padEnd(9)} ${engine.padEnd(10)} 動く場面が無い (操作を待っている作品など)`); return {site, engine, still: true}; }
        const gap = (l.at(-1)[0] - l[0][0]) / Math.round((l.at(-1)[0] - l[0][0]) / at(d.map(x => x[0]), .5));
        const steps = d.map(x => x[2]), many = mean(steps), late = l.map(x => x[0] + gap - x[1]).filter(x => x < 200);
        const r = {
            site, engine, gap, frames: l.length, rough: rms(d.map(x => x[1] - Math.round(x[0] / gap) * gap)), roughMax: Math.max(...d.map(x => Math.abs(x[1] - Math.round(x[0] / gap) * gap))),
            stride: rms(steps.map(x => x - many)), late: mean(late), lateMax: at(late, .99), same: steps.filter(x => !x).length, lost: d.reduce((s, x) => s + Math.round(x[0] / gap) - 1, 0),
            draws: mean(d.map(x => x[3])), sps: many * 1000 / gap, called: at(l.map(x => x[4] - x[0]), .95), log: l
        };
        console.log(`${site.padEnd(9)} ${engine.padEnd(10)} ${(1000 / gap).toFixed(0)}Hz ${l.length}枚  むら ${r.rough.toFixed(2)}ms (最大 ${r.roughMax.toFixed(1)})  歩数 ${many.toFixed(2)}±${r.stride.toFixed(2)}  遅れ ${r.late.toFixed(1)}ms (99% ${r.lateMax.toFixed(1)})  同じ絵 ${r.same} 飛び ${r.lost}  描画 ${r.draws.toFixed(2)}回  ${r.sps.toFixed(0)}ステップ/秒  rAF の遅れ 95% ${r.called.toFixed(1)}ms`);
        return r;
    } catch (e) { console.log(site, '失敗', String(e.message).split('\n')[0]); return {site, error: String(e.message)}; } finally { await browser.close(); }
};
fs.mkdirSync('bench/out', {recursive: true});
const all = [];
// 同時に動かすと互いに遅くするので、1つずつ
for (const s of sites) all.push(await measure(s));
fs.writeFileSync(`bench/out/smooth-${out}.json`, JSON.stringify(all));
server.close();
