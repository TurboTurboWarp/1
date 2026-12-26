// ステップと描画を、画面の更新に合わせて進める。
//
// setInterval で刻むと、画面が更新される瞬間とステップの時刻がずれ続ける。見える絵は「更新の直前に終わったステップ」のものなので、
// 1枚ごとに進む時間がばらつき、フレームを落としていなくてもカクついて見える。画面に出ないステップまで描くので、GPU も無駄に使う。
// ここでは
//   - 画面の更新 (requestAnimationFrame) の中で1ステップ進め、その場で描く。画面の更新より多いステップは、更新と更新の間に挟む
//   - 描くのは画面の更新1回につき1度だけ
//   - 作品の時計には、揺れを除いた画面の更新時刻を渡す。時計で動く作品は、1枚ごとにちょうど同じ時間だけ進む
//   - 間に合わないときは、画面の更新に間に合う数だけに減らす。それでは作品が遅くなりすぎるなら、休まず進めて出来た絵から見せる

/** ステップの間隔がこの割合までしかずれないなら、画面の更新にぴったり揃える (60Hz の画面で 250fps → 240fps) */
const SNAP = .05;
/** 画面の更新1回のうち、ステップ以外 (描画・ページの更新) のために空けておく時間 (ms) */
const SPARE = 1;
/** 間のステップが、次の画面の更新にこれより食い込むなら始めない (ms) */
const LATE = 1.5;
/** 揃えるために減らしてよいステップの割合。時計を読まない作品はその分だけ遅く動く */
const LOSS = .1;
/** 画面の更新がこの時間来なければ、隠れているとみなしてタイマーで進める (ms) */
const HIDDEN = 250;

const median = a => a.slice().sort((x, y) => x - y)[a.length >> 1];

export class Pacer {
    /**
     * @param {object} on
     * @param {() => void} on.step 1ステップ進める
     * @param {(progress: number | null) => void} on.draw 描く。progress: フレーム補間の進み具合 (0〜1)。補間しないなら null
     * @param {() => number} [on.behind] GPU の遅れ (Renderer.behind)。1: 描かずに待つ, 2: ステップも待つ
     */
    constructor (on) {
        this.on = on;
        this.running = false;
        // 画面の更新間隔 (推定) / 揺れを除いた、最後の画面の更新時刻 / 生の間隔 / 生の時刻
        this.gap = 1000 / 60; this.at = -1; this.gaps = []; this.raw = 0;
        /** 最後のステップか描画が終わった時刻 */
        this.ended = 0;
        /** 1ステップにかかる時間 (ms) */
        this.cost = 0; this.costs = [];
        // 作品の時計: Date.now() と performance.now() の差 / 渡した最後の値 / 進めているステップの時刻と、それを始めた時刻
        this.epoch = Date.now() - performance.now(); this.told = 0; this.base = null; this.begun = 0;
        this.beat = this.beat.bind(this); this.spin = this.spin.bind(this);
        this.turn = 0;
        // 待たずに続きを進めるためのもの。setTimeout は続けて呼ぶと 4ms 待たされる
        this.port = new MessageChannel();
        this.port.port1.onmessage = e => { if (e.data === this.turn) this.spin(); };
    }
    /**
     * 進め始める。動いている間に呼べば、設定を変える
     * @param {number} fps 0: 画面の更新ごとに1ステップ
     * @param {{smooth?: boolean, clock?: boolean}} [opt] smooth: フレーム補間 / clock: 時計を読んで動く作品 (core.info.clock)
     */
    start (fps, {smooth = false, clock = false} = {}) {
        this.stop();
        this.running = true;
        this.fps = fps; this.smooth = smooth; this.clock = clock;
        // 次のステップの時刻 / 間のステップの数の端数 / 描いていないステップがある / 休まず進めている / 揃えるために減らした数
        this.due = 0; this.credit = 0; this.fresh = true; this.free = false; this.most = Infinity;
        this.stepped = 0; this.plan = []; this.timer = 0; this.waiting = false;
        this.alive = performance.now();
        this.raf = requestAnimationFrame(this.beat);
        this.watch = setInterval(() => { if (!this.timer && performance.now() - this.alive > HIDDEN) this.hide(); }, HIDDEN / 2);
    }
    stop () {
        if (!this.running) return;
        this.running = false; this.turn++;
        cancelAnimationFrame(this.raf); clearInterval(this.watch); clearInterval(this.timer);
        for (const id of this.plan) clearTimeout(id);
    }
    /** 閉じる。もう使えない */
    dispose () { this.stop(); this.port.port1.close(); }

    /** 作品に渡す時刻。Date.now() と同じ単位で、決して戻らない */
    now () {
        const t = performance.now(), n = Math.floor(this.epoch + (this.base === null ? t : this.base + (t - this.begun)));
        return n > this.told ? (this.told = n) : this.told;
    }
    /** 時計のずれ (スリープや時刻合わせ) を直す */
    sync () {
        const e = Date.now() - performance.now();
        if (Math.abs(e - this.epoch) > 20) { this.epoch = e; this.told = 0; }
    }

    /** ステップの間隔 (ms) と、画面の更新1回あたりの数 */
    rate () {
        const {gap} = this;
        if (!this.fps) return [gap, 1];
        const want = 1000 / this.fps, r = gap / want, n = r >= 1 ? Math.round(r) : 1 / Math.round(1 / r);
        return Math.abs(n / r - 1) <= SNAP ? [gap / n, n] : [want, r];
    }

    /** 画面の更新時刻から揺れを除く */
    track (ts) {
        // 自分の仕事が次の更新に食い込んでいたなら、更新を取り逃しただけかもしれない。間隔が広がった証拠にはしない
        const d = ts - this.raw, busy = this.ended > this.raw + this.gap * .95;
        this.raw = ts;
        if (d > 0 && d < 100 && (!busy || d < this.gap * .9)) { this.gaps.push(d); if (this.gaps.length > 15) this.gaps.shift(); }
        const mid = this.gaps.length > 2 ? median(this.gaps) : this.gap, n = Math.max(1, Math.round((ts - this.at) / this.gap)), next = this.at + n * this.gap, off = ts - next;
        // 始めたばかり・長く止まっていた・画面の更新間隔が変わった
        if (this.at < 0 || n > 8 || Math.abs(off) > this.gap / 3 || Math.abs(mid / this.gap - 1) > .1) { this.gap = mid; this.sync(); return (this.at = ts); }
        this.gap += off * .01 / n;
        return (this.at = next + off * .1);
    }

    /** 1ステップ。at: 作品に渡す時刻。無ければ今 */
    step (at = null) {
        const a = this.begun = performance.now(), {turn} = this;
        this.base = at; this.stepped = at ?? a;
        try { this.on.step(); } finally { this.base = null; }
        const b = this.alive = this.ended = performance.now();
        // 始めたばかりの遅さや、たまの引っかかりに引きずられないようにする
        this.costs.push(b - a); if (this.costs.length > 9) this.costs.shift();
        this.cost = median(this.costs);
        if (turn === this.turn) this.fresh = true;
    }

    /** 画面の更新 */
    beat (ts) {
        const {turn} = this, t = this.track(ts);
        this.raf = requestAnimationFrame(this.beat);
        this.alive = performance.now();
        if (this.timer) { clearInterval(this.timer); this.timer = 0; }
        for (const id of this.plan) clearTimeout(id);
        this.plan.length = 0;
        const [each, r] = this.rate(), late = this.on.behind?.() || 0;
        this.choose(each, r);
        if (late > 1) return;
        if (!this.free) {
            if (r >= 1) this.step(t);
            else if (t >= this.due - this.gap / 2) {
                // 1回遅れても、次で追いつく。それより遅れたら諦める
                this.due = t > this.due + each ? t + each : this.due + each;
                this.step(t);
            }
            if (turn !== this.turn) return;
        }
        if (!late) {
            if (this.smooth && each > this.gap * 1.5) this.on.draw(Math.max(0, Math.min(1, (t - this.stepped) / each)));
            else if (this.fresh) { this.fresh = false; this.on.draw(null); }
            this.ended = performance.now();
        }
        if (turn !== this.turn) return;
        if (this.free) this.again();
        else if (r > 1) this.fill(t, r);
    }
    /** 揃えて進めるか、休まず進めるか */
    choose (each, r) {
        const c = this.cost, room = this.gap - SPARE;
        // 切り替えを繰り返さないよう、戻るときは少し余裕を求める
        const slack = this.free ? .95 : 1;
        this.most = Infinity;
        let free = false;
        if (r >= 1 ? r * c > room * slack : c > (each - SPARE) * slack) {
            const n = Math.floor(room * slack / c);
            if (n >= 1 && (this.clock || n * c >= room * (1 - LOSS))) this.most = n; else free = true;
        }
        // 1回の更新に1ステップ以上なら、次のステップの時刻は使っていなかった
        if (free && !this.free && r >= 1) this.due = performance.now();
        this.free = free;
    }
    /** 次の画面の更新までに挟むステップを予約する。最後の1つは次の更新の中で動かす */
    fill (t, r) {
        this.credit += r;
        const n = Math.floor(this.credit + 1e-6), k = Math.min(n, this.most), now = performance.now(), end = t + this.gap;
        this.credit = Math.max(0, this.credit - n);
        // 次のステップに近づきすぎるときも始めない。作品から見て時間が進まず、経過時間で割る作品が困る
        const run = () => { if (this.running && performance.now() + Math.max(this.cost - LATE, this.gap / k / 3) <= end) this.step(); };
        // 均等に並べる。間に合わないなら前に詰める
        for (let j = 1; j < k; j++) this.plan.push(setTimeout(run, Math.max(0, Math.min(t + j * this.gap / k, end - SPARE / 2 - (k - j) * this.cost) - now)));
    }

    // --- 間に合わないとき: 休まず進め、出来た絵を次の画面の更新で見せる ---

    again () { if (!this.waiting) { this.waiting = true; this.port.port2.postMessage(this.turn); } }
    spin () {
        this.waiting = false;
        if (!this.running || !this.free) return;
        const now = performance.now(), next = this.at + this.gap, [each] = this.rate();
        // 出来た絵があり、もうすぐ画面の更新が来るなら、先に見せる (続きは beat が始める)
        if (this.fresh && next > now && next - now < this.cost * LOSS) return;
        if (this.due - now > 1) { this.plan.push(setTimeout(this.spin, this.due - now)); return; }
        this.due = Math.max(this.due + each, now);
        const {turn} = this;
        this.step();
        if (turn === this.turn) this.again();
    }

    // --- 画面の更新が来ないとき (隠れたタブなど)。画面の更新が来たら beat が元に戻す ---

    hide () {
        this.timer = setInterval(() => {
            const {turn} = this;
            this.step();
            if (turn === this.turn && !document.hidden) { this.fresh = false; this.on.draw(null); }
        }, this.rate()[0]);
    }
}
