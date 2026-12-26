// web/pace.js の刻み方を、仮想の時計と画面で確かめる: node tools/test-pace.mjs
// 画面 60/75/120/144Hz × 作品 24〜250fps と 0 × ステップの重さ × 時計を読む作品か。1スレッドの仕事の順番と時間だけを真似る
const real = {timeout: setTimeout};
let now = 0, serial = 0, jobs = [], frames = [], hidden = false;
const timer = (f, ms, every) => { jobs.push({id: ++serial, at: now + Math.max(ms || 0, 0), f, every}); return serial; };
const drop = id => { jobs = jobs.filter(j => j.id !== id); };
class VDate extends Date { static now () { return Math.floor(1.7e12 + now); } }
Object.assign(globalThis, {
    Date: VDate, setTimeout: (f, ms) => timer(f, ms), setInterval: (f, ms) => timer(f, ms, Math.max(ms, 4)), clearTimeout: drop, clearInterval: drop,
    requestAnimationFrame: f => { frames.push({id: ++serial, f}); return serial; }, cancelAnimationFrame: id => { frames = frames.filter(x => x.id !== id); },
    document: {get hidden () { return hidden; }},
    MessageChannel: class { constructor () { this.port1 = {close () {}, onmessage: null}; this.port2 = {postMessage: data => jobs[jobs.push({id: ++serial, at: now, f: () => this.port1.onmessage({data}), note: true}) - 1]}; } }
});
Object.defineProperty(globalThis, 'performance', {value: {now: () => now}, configurable: true});
const {Pacer} = await import('../web/pace.js');

// 毎回同じ揺れ
let seed = 1;
const rand = () => ((seed = Math.imul(seed ^ seed >>> 15, 0x2c1b3c6d) + 0x9e3779b9 | 0) >>> 0) / 2 ** 32;

/** @returns 1秒あたりのステップ数, 見える絵の時刻のむら (ms), 画面の更新1回あたりの描画, 同じ絵が続いた割合 */
const run = ({hz, fps, cost, clock = true, smooth = false, draw = 1, secs = 6, jitter = .6, hide = null, noise = .1, behind = () => 0}) => {
    now = 0; jobs = []; frames = []; hidden = false; seed = 1;
    const gap = 1000 / hz, shown = [], steps = [], reads = [];
    let state = 0, picture = null, draws = 0, last = null;
    const p = new Pacer({
        step: () => { reads.push(p.now()); state = p.now() - 1.7e12; steps.push(now); now += cost * (1 + (rand() - .5) * noise); },
        draw: k => { draws++; now += draw; picture = k === null ? state : {k}; last = now; },
        behind: () => behind(now)
    });
    p.start(fps, {clock, smooth});
    // 次の画面の更新の番号 / 最後に rAF を呼んだ更新の番号
    let next = 1, done = -1;
    for (const end = secs * 1000; now < end;) {
        // 画面の更新: それまでに描き終えた絵が見える
        const pass = () => { while (next * gap <= now) { shown.push(picture); next++; } };
        pass();
        const off = hide && now > hide[0] && now < hide[1];
        hidden = !!off;
        const job = jobs.reduce((a, b) => (!a || b.at < a.at ? b : a), null), ready = frames.length && !off;
        // rAF は画面の更新の後、少し遅れて呼ばれる。渡る時刻は更新の時刻 (少し揺れる)
        const due = ready ? (next - 1 > done ? next - 1 : next) * gap + rand() * jitter : Infinity;
        if (due <= Math.max(now, job?.at ?? Infinity)) {
            now = Math.max(now, due); pass(); done = Math.floor(now / gap + 1e-9);
            const l = frames, ts = done * gap + (rand() - .5) * .2; frames = [];
            for (const {f} of l) f(ts);
        } else if (job) {
            now = Math.max(now, job.at); pass();
            if (job.every) job.at = now + (off ? Math.max(job.every, 1000) : job.every); else drop(job.id);
            job.f();
        } else now = next * gap;
    }
    if (process.argv.includes("--one")) console.log("gap", p.gap, "free", p.free, "due", p.due - now, p.rate());
    p.dispose();
    const from = Math.floor(shown.length / 3), seen = shown.slice(from).filter(x => typeof x === 'number'), d = seen.slice(1).map((x, i) => x - seen[i]);
    const mean = d.reduce((a, b) => a + b, 0) / d.length;
    // 更新のたびに変わるはずの作品は毎回の、そうでない作品は変わったときだけの、間隔のむら
    const moves = d.filter(x => x > 0), m = moves.reduce((a, b) => a + b, 0) / moves.length;
    const late = steps.filter(s => s > secs * 1000 / 3).length / (secs * 2 / 3);
    return {rate: late, judder: Math.sqrt(moves.reduce((a, x) => a + (x - m) ** 2, 0) / moves.length), mean, step: m, draws: draws / (secs * hz), back: reads.some((x, i) => x < reads[i - 1]), steps, left: jobs.filter(j => !j.note).length + frames.length, d, seen};
};

if (process.argv.includes('--one')) { const [hz, fps, cost] = process.argv.slice(-3).map(Number), r = run({hz, fps, cost}); console.log(r.d.slice(0, 60).join(' ')); console.log(r.rate, r.judder, r.draws, r.steps.slice(200, 215).map(x => (x * hz / 1000).toFixed(2)).join(' ')); process.exit(); }

let bad = 0, count = 0;
const check = (name, ok, info) => { count++; if (!ok) { bad++; console.log(`NG ${name}: ${info}`); } };
const table = [];
for (const hz of [60, 75, 120, 144]) for (const fps of [0, 24, 30, 45, 60, 120, 250]) for (const cost of [.2, 2, 5, 9, 14, 20, 40]) for (const clock of [true, false]) {
    const r = run({hz, fps, cost, clock}), gap = 1000 / hz, want = fps || hz, name = `${hz}Hz ${fps}fps ${cost}ms ${clock ? '時計' : '時計なし'}`;
    // 1スレッドで出せる最大。描画と画面の更新のための時間を引く
    const able = Math.min(want, (1000 - hz * 2) / cost), info = `${r.rate.toFixed(0)}歩/秒 (目標 ${want}, 可能 ${able.toFixed(0)}) むら ${r.judder.toFixed(2)}ms 描画 ${r.draws.toFixed(2)}`;
    if (cost < 41 && clock) table.push([hz, fps, cost, r]);
    check(`${name} 時計が戻らない`, !r.back, info);
    check(`${name} 止めたら何も残らない`, r.left === 0, r.left);
    check(`${name} 描きすぎない`, r.draws <= 1.05, info);
    // 時計を読まない作品は、遅くなってはいけない (1割まで)。読む作品は、余っている分を捨ててよいが、画面の更新には間に合わせる
    check(`${name} 速さ`, clock ? r.rate >= Math.min(able, hz) * .8 : r.rate >= able * .85, info);
    check(`${name} 速すぎない`, r.rate <= want * 1.055, info);
    // 余裕で間に合うなら、むらは時計の刻み (1ms) の丸めだけ
    const n = want / hz, even = Math.abs(n >= 1 ? n - Math.round(n) : 1 / n - Math.round(1 / n)) < .05 * n;
    if (even && Math.max(1, n) * cost < gap * .8 && 1000 / want > cost) check(`${name} むら`, r.judder < .75, info);
}
// 重いのに 250fps: 時計を読む作品は、更新のたびに1枚ずつ滑らかに見せる
for (const cost of [5, 5.4, 6, 7.5, 10, 13]) { const r = run({hz: 60, fps: 250, cost}); check(`60Hz 250fps ${cost}ms なめらか`, r.judder < .75 && r.rate >= 59, `${r.rate.toFixed(0)}歩/秒 むら ${r.judder.toFixed(2)}`); }
// フレーム補間は毎回描く
{ const r = run({hz: 60, fps: 30, cost: 3, smooth: true}); check('補間', r.draws > .98 && Math.abs(r.rate - 30) < 1, `${r.draws} ${r.rate}`); }
// 隠れている間もタイマーで進み (1秒に1回ほど)、戻ったら元の速さになる。まとめて取り戻そうとはしない
for (const fps of [30, 250]) {
    const r = run({hz: 60, fps, cost: 2, secs: 12, hide: [2000, 8000]}), n = (a, b) => r.steps.filter(s => s >= a && s < b).length;
    check(`隠れたとき ${fps}fps`, n(3000, 8000) >= 3 && n(3000, 8000) <= 8 && Math.abs(n(9000, 11000) / 2 / (fps === 250 ? 240 : fps) - 1) < .05, `${n(3000, 8000)} 回, 戻った後 ${n(9000, 11000) / 2}/秒, 戻った直後 ${n(8000, 8200)}`);
}
// GPU が遅れているとき: 1 なら進めるが描かない。2 なら進めもしない
{ const r = run({hz: 60, fps: 60, cost: 2, behind: () => 1}); check('GPU 待ち 1', r.draws === 0 && r.rate > 58, r.rate); }
{ const r = run({hz: 60, fps: 60, cost: 2, behind: () => 2}); check('GPU 待ち 2', r.draws === 0 && r.rate < 2, r.rate); }

if (process.argv.includes('--table')) for (const [hz, fps, cost, r] of table) console.log(`${hz}Hz ${String(fps).padStart(3)}fps ${String(cost).padStart(3)}ms  ${r.rate.toFixed(0).padStart(4)}歩/秒  むら ${r.judder.toFixed(2).padStart(5)}ms  描画 ${r.draws.toFixed(2)}`);
console.log(`${count}件中 ${bad}件が要確認`);
process.exitCode = bad ? 1 : 0;
real.timeout(() => process.exit(), 0);
