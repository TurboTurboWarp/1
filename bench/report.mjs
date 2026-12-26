// 計測結果の要約: node bench/report.mjs [件数] [bench/out/time.json]
import fs from 'node:fs';
const all = JSON.parse(fs.readFileSync(process.argv[3] || 'bench/out/time.json'));
const r = all.filter(x => x.ttw && x.tw && !x.error && !x.refError);
const g = f => Math.exp(r.reduce((a, x) => a + Math.log(f(x)), 0) / r.length);
const S = k => r.reduce((a, x) => a + x[k], 0);
console.log(`${r.length}/${all.length}件  幾何平均 ×${g(x => x.tw / x.ttw).toFixed(2)}  合計時間比 ×${(S('tw') / S('ttw')).toFixed(2)}  負け ${r.filter(x => x.tw < x.ttw).length}件`);
console.log(`コンパイル: TW 合計 ${S('twCompile').toFixed(0)}ms(+JSON解析 ${S('twParse').toFixed(0)}ms)  ttw 合計 ${S('ttwCompile').toFixed(0)}ms  幾何平均 ×${g(x => x.twCompile / x.ttwCompile).toFixed(2)} (解析込み ×${g(x => (x.twCompile + x.twParse) / x.ttwCompile).toFixed(2)})`);
for (const x of r.sort((a, b) => a.tw / a.ttw - b.tw / b.ttw).slice(0, +process.argv[2] || 40)) console.log(`${x.id} ${x.title.slice(0, 30).padEnd(30)} 全体×${(x.tw / x.ttw).toFixed(2)} (${x.tw.toFixed(0)}/${x.ttw.toFixed(0)}ms) 定常 ${x.twFrame}/${x.ttwFrame}ms`);
