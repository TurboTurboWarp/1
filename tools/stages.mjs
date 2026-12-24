// コンパイル時間の内訳 (bench/out/time.json の要約)
import fs from 'node:fs';
const r = JSON.parse(fs.readFileSync(process.argv[2] || 'bench/out/time.json')).filter(x => x.times2?.stages);
const names = ['解析', 'IR', '解析パス', '実体', '生成'];
const row = f => names.map((n, i) => `${n} ${f(x => x.times2.stages[i])}`).join('  ') + `  codegen計 ${f(x => x.times2.codegen)}  engine ${f(x => x.times2.engine)}  init ${f(x => x.times2.init)}`;
const med = g => { const s = r.map(g).sort((a, b) => a - b); return s[s.length >> 1].toFixed(2); };
console.log(`平均   ${row(g => (r.reduce((a, x) => a + g(x), 0) / r.length).toFixed(2))}`);
console.log(`中央値 ${row(med)}`);
for (const x of r.sort((a, b) => b.times2.codegen - a.times2.codegen).slice(0, 6)) console.log(`${x.id} ${x.times2.codegen.toFixed(1)}ms: ${x.times2.stages.map(v => v.toFixed(1)).join(' / ')}`);
