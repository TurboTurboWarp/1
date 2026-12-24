// 2回の計測の差: node bench/compare.mjs <前.json> <後.json> [件数]
import fs from 'node:fs';
const [a, b, n = 15] = process.argv.slice(2), read = f => Object.fromEntries(JSON.parse(fs.readFileSync(f)).filter(x => x.ttw).map(x => [x.id, x]));
const A = read(a), B = read(b), r = Object.keys(A).filter(i => B[i]).map(i => ({id: i, title: B[i].title, k: A[i].ttw / A[i].frames / (B[i].ttw / B[i].frames), hits: B[i].hits, tw: A[i].tw / A[i].frames / (B[i].tw / B[i].frames), x: B[i].tw / B[i].ttw}));
const gm = f => Math.exp(r.reduce((s, x) => s + Math.log(f(x)), 0) / r.length);
console.log(`${r.length}件  ttw ×${gm(x => x.k).toFixed(3)}  (TW の揺れ ×${gm(x => x.tw).toFixed(3)})  再利用あり ${r.filter(x => x.hits > 0).length}件`);
r.sort((x, y) => y.k - x.k);
for (const x of [...r.slice(0, n), null, ...r.slice(-n)]) console.log(x ? `${x.id} ${x.title.slice(0, 28).padEnd(28)} ×${x.k.toFixed(2)} hits ${x.hits} (対TW ×${x.x.toFixed(1)})` : '...');
