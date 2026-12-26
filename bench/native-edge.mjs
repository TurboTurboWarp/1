// native 版の端の場合の検証: 落ちずに、web 版と同じ結果か例外になること
//   node bench/native-edge.mjs [名前...]
import {launchNative, serve} from './common.mjs';

const {base, close} = await serve();
const wanted = process.argv.slice(2);
const browser = await launchNative();
let died = false;
browser.process().stderr.on('data', d => { if (String(d).includes('画面のプロセスが落ちた')) died = true; });
const page = await browser.newPage();
const open = async () => { await page.goto(`${base}native-edge.html`); await page.waitForFunction('window.cases'); };
await open();
let bad = 0;
for (const name of await page.evaluate(() => Object.keys(cases))) {
    if (wanted.length && !wanted.includes(name)) continue;
    const t = performance.now();
    const r = await Promise.race([page.evaluate(n => cases[n]().then(x => x || '', e => `例外: ${e.stack || e}`), name).catch(e => `例外: ${e.message}`), new Promise(f => setTimeout(() => f('例外: 60秒で終わらない'), 60000))]);
    const ok = !died && !r.startsWith('例外') && !r.startsWith('違い');
    if (!ok) bad++;
    console.log(`${ok ? '○' : '×'} ${name} ${(performance.now() - t).toFixed(0)}ms ${died ? '画面のプロセスが落ちた ' : ''}${r}`.slice(0, 600));
    if (died) { died = false; await open(); }
}
if (!wanted.length || wanted.includes('fallback')) {
    // LLVM が途中で諦めたとき: プロセスは落ちず、直接 → V8 用の生成物から → V8 のまま、の順に落ちる
    const only = process.env.TTW_VIA;
    delete process.env.TTW_VIA;
    for (const [way, name] of [['ir', '直接は作れない'], ['1', '機械語を作れない']]) {
        process.env.TTW_FAIL = way;
        const b = await launchNative(), p = await b.newPage();
        await p.goto(`${base}native-edge.html`); await p.waitForFunction('window.cases');
        const r = await p.evaluate(w => fallback(w === 'ir'), way).catch(e => `違い: ${e.message}`);
        if (r.startsWith('違い')) bad++;
        console.log(`${r.startsWith('違い') ? '×' : '○'} ${name} ${r}`);
        await b.close();
    }
    delete process.env.TTW_FAIL; if (only) process.env.TTW_VIA = only;
}
console.log(bad ? `失敗 ${bad}件` : '全て通った');
await browser.close(); close(); process.exit(bad ? 1 : 0);
