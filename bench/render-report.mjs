// node bench/render-report.mjs <名前> [比べる名前] [--list]
import fs from 'node:fs';
const args = process.argv.slice(2).filter(a => !a.startsWith('--')), list = process.argv.includes('--list');
const read = n => JSON.parse(fs.readFileSync(`bench/out/render-${n}.json`)).projects;
const A = read(args[0]), B = args[1] && read(args[1]);
const EPS = 0.001; // 描くものがほぼ無いフレームの揺れを均す (1µs)
const KINDS = {
    'メインスレッド': [x => x.main, x => x.main + x.wasm],
    'GPUプロセスのCPU': [x => x.gpu, x => x.gpu],
    'CPU合計': [x => x.main + x.gpu, x => x.main + x.wasm + x.gpu],
    '続けて描いた実時間': [x => x.stream, x => x.flow ?? x.stream + x.wasm],
    '  (wasm の分を後から足した場合)': [x => x.stream, x => x.stream + x.wasm],
    '1枚ごとの実時間': [x => x.wall, x => x.wall + x.wasm]
};
// GPU プロセスの時間からは、1枚も描かずに同じ手順を踏んだときの分を引く
for (const p of [A, B || {}]) for (const x of Object.values(p)) for (const y of [x.tw, x.ttw]) if (y?.idle) y.gpu = Math.max(0, y.gpu - y.idle);
const every = Object.entries(A).filter(([, x]) => x.tw?.main !== undefined && x.ttw?.wasm !== undefined).map(([id, x]) => ({id, ...x, old: B?.[id]?.ttw}));
// TurboWarp も1枚も描かなかった作品は、比べるものが無い
const rows = every.filter(x => x.tw.drawn !== 0);
const gm = (l, f) => Math.exp(l.reduce((s, x) => s + Math.log(f(x)), 0) / l.length);
const med = (l, f) => l.map(f).sort((a, b) => a - b)[l.length >> 1];
console.log(`${rows.length}/${Object.keys(A).length}件 (1フレームあたり、幾何平均)。計測区間で TW が1枚も描かなかった ${every.length - rows.length}件は除く`);
const share = k => rows.reduce((s, x) => s + x[k].drawn / x[k].N, 0) / rows.length * 100;
if (rows[0].tw.drawn !== undefined) console.log(`描き直したフレームの割合: TW ${share('tw').toFixed(0)}% → ttw ${share('ttw').toFixed(0)}%`);
for (const [name, [tw, ttw]] of Object.entries(KINDS)) {
    const k = x => (tw(x.tw) + EPS) / (ttw(x.ttw) + EPS), q = rows.filter(x => x.old?.wasm !== undefined), o = x => (ttw(x.old) + EPS) / (ttw(x.ttw) + EPS);
    console.log(`${name}: TW ${(gm(rows, x => tw(x.tw) + EPS) * 1000).toFixed(0)}µs → ttw ${(gm(rows, x => ttw(x.ttw) + EPS) * 1000).toFixed(1)}µs  ×${gm(rows, k).toFixed(2)} (中央値 ×${med(rows, k).toFixed(2)}, 負け ${rows.filter(x => k(x) < 1).length}件)${q.length ? `  以前の ttw 比 ×${gm(q, o).toFixed(2)}` : ''}`);
}
if (list) {
    const [tw, ttw] = KINDS['CPU合計'], k = x => (tw(x.tw) + EPS) / (ttw(x.ttw) + EPS), u = v => (v * 1000).toFixed(0).padStart(5);
    for (const x of rows.sort((a, b) => k(a) - k(b))) console.log(`${x.id} ${x.title.slice(0, 22).padEnd(22)} ×${k(x).toFixed(2).padStart(6)}  main ${u(x.tw.main)}/${u(x.ttw.main)} wasm ${u(x.ttw.wasm)} gpu ${u(x.tw.gpu)}/${u(x.ttw.gpu)} stream ${u(x.tw.stream)}/${u(x.ttw.stream)} wall ${u(x.tw.wall)}/${u(x.ttw.wall)}  線 ${x.tw.per[0].toFixed(0)} スタンプ ${x.tw.per[1].toFixed(0)} 絵 ${(x.ttw.count.items / x.ttw.frames).toFixed(0)}`);
}
