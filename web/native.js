// デスクトップ専用の実行系のページ側。Core と同じ形で、project.json のコンパイルと step() だけを機械語で行う。
// 機械語は preload (native/preload.cjs) の向こうにあり、メモリは共有の WebAssembly.Memory をここで作って渡す。
// 同じメモリの上に V8 の ttw.wasm も置くので、残りの rt.* は今まで通りここで動き、どのステップの間でも
// native と wasm を入れ替えられる: 機械語が出来るまでは wasm で動かし、作れなければずっと wasm のまま動く。
import {Core, noopHost} from './core.js';

const leb = (b, p) => { let r = 0, s = 0, x; do { x = b[p.at++]; r += (x & 127) * 2 ** s; s += 7; } while (x & 128); return r; };
const put = n => { const o = []; do { const b = n % 128; n = Math.floor(n / 128); o.push(n ? b | 128 : b); } while (n); return o; };
const MOST = 65536;
/** 実行部 (native) が使うスタックのページ数。wasm の初めのメモリの直後に置く */
const STACK = 16;

/**
 * 自前の、または普通のメモリを使う wasm を、共有メモリを受け取るものに書き換える。命令はそのまま
 * @returns {{bytes: Uint8Array, pages: number}} pages: 初めのメモリの大きさ
 */
export const shareMemory = b => {
    const out = [b.subarray(0, 8)], p = {at: 8};
    let own = null, pages = 0;
    const secs = [];
    while (p.at < b.length) { const id = b[p.at++], n = leb(b, p); secs.push([id, p.at, p.at + n]); p.at += n; }
    const mem = secs.find(s => s[0] === 5);
    if (mem) { p.at = mem[1] + 2; own = pages = leb(b, p); }
    let done = false;
    const push = (id, parts) => { const n = parts.reduce((s, x) => s + x.length, 0); out.push(Uint8Array.from([id, ...put(n)]), ...parts); };
    const limits = n => Uint8Array.from([2, 3, ...put(n), ...put(MOST)]);
    const str = s => [s.length, ...[...s].map(c => c.charCodeAt(0))];
    const add = () => [Uint8Array.from([...str('env'), ...str('memory')]), limits(own + STACK)];
    for (const [id, from, to] of secs) {
        if (id === 5) continue;
        if (own !== null && !done && id > 2) { push(2, [Uint8Array.of(1), ...add()]); done = true; }
        if (id !== 2) { push(id, [b.subarray(from, to)]); continue; }
        p.at = from;
        const n = leb(b, p), parts = [Uint8Array.from(put(n + (own === null ? 0 : 1)))];
        if (own !== null) { parts.push(...add()); done = true; }
        for (let i = 0, start = p.at; i < n; i++, start = p.at) {
            for (let k = 0; k < 2; k++) { const len = leb(b, p); p.at += len; }
            const kind = b[p.at++], head = p.at - 1;
            if (kind === 0) leb(b, p);
            else if (kind === 1) { p.at++; const f = b[p.at++]; leb(b, p); if (f & 1) leb(b, p); }
            else if (kind === 2) { const f = b[p.at++]; pages = leb(b, p); if (f & 1) leb(b, p); parts.push(b.subarray(start, head), limits(pages)); continue; }
            else p.at += 2;
            parts.push(b.subarray(start, p.at));
        }
        push(2, parts);
    }
    const bytes = new Uint8Array(out.reduce((s, x) => s + x.length, 0));
    out.reduce((at, x) => (bytes.set(x, at), at + x.length), 0);
    return {bytes, pages};
};

let runtime = null;
/** 共有メモリ版の ttw.wasm。1度だけ用意する */
const prepare = bridge => (runtime ||= (async () => {
    const {bytes, pages} = shareMemory(bridge.runtime());
    return {module: await WebAssembly.compile(bytes), pages};
})().catch(e => { runtime = null; throw e; }));

/** 共有メモリを preload に渡す。contextBridge は共有メモリを通さないので、両方の世界に届く message で渡す */
const hand = (bridge, buffer) => new Promise((done, fail) => {
    const key = `ttw-native ${Math.random()}`;
    const heard = e => {
        if (e.source !== window || e.data?.ttwNative !== key) return;
        removeEventListener('message', heard);
        // こちらが先に呼ばれることもある
        setTimeout(() => (bridge.has(key) ? done(key) : fail(new Error('native: 共有メモリを渡せない'))));
    };
    addEventListener('message', heard);
    postMessage({ttwNative: key, buffer}, location.origin === 'null' ? '*' : location.origin);
});

// host に頼む関数。番号は native/src/host.cpp の H_* と同じ
const CALLS = ['js_now', 'js_elapsed', 'js_load_skin', 'js_pen_read', 'js_pen_lines', 'js_pen_clear', 'js_pen_stamps', 'js_pen_again', 'js_pen_settle', 'js_play', 'js_sound', 'js_note', 'js_bubble', 'js_ask', 'js_date', 'js_loudness', 'js_cloud', 'js_debug', 'js_trace', 'js_mark'];
const live = typeof FinalizationRegistry === 'undefined' ? null : new FinalizationRegistry(({bridge, id}) => bridge.destroy(id));

export class NativeCore extends Core {
    /**
     * ここで native が使えるか。使えなければ理由を返す
     * @returns {string|null}
     */
    static unavailable () {
        const bridge = globalThis.ttwNative;
        if (!bridge) return 'preload で native/preload.cjs の install() が呼ばれていない';
        if (bridge.error) return bridge.error;
        if (!globalThis.crossOriginIsolated) return '共有メモリが使えない (crossOriginIsolated でない)';
        return null;
    }
    static available () { return !NativeCore.unavailable(); }
    /** 初回の load() が速くなるよう、先に用意しておく */
    static async warmUp () { if (NativeCore.available()) await prepare(globalThis.ttwNative); }

    /**
     * Core.load と同じ。使えない環境や、コンパイルできない作品では例外を出す。
     * module と program (V8 用の生成物) は使わない。
     * host.native: {wait: 機械語が出来るまで待つか, level: 最適化の段 0〜3, jobs: スレッドの数, wasm: false なら V8 用を作らない, ticks: 検証用の時計}
     */
    static async load (module, json, host = {}) {
        const why = NativeCore.unavailable();
        if (why) throw new Error(why);
        const bridge = globalThis.ttwNative, opt = host.native || {};
        const t0 = performance.now(), marks = [];
        const {module: shared, pages} = await prepare(bridge);
        const c = new NativeCore();
        c.bridge = bridge; c.guard = host.guard || 0; c.rtModule = module;
        c.memory = new WebAssembly.Memory({initial: pages + STACK, maximum: MOST, shared: true});
        const env = c.env = {...noopHost, js_mark: i => { marks[i] = performance.now(); }, ...host, memory: c.memory};
        const rt = (await WebAssembly.instantiate(shared, {env, math: Math})).exports;
        c.fallback = rt;
        // メモリを伸ばすのはいつも V8 側
        c.calls = [...CALLS.map(k => env[k]), n => { try { return c.memory.grow(n); } catch { return -1; } }];
        // native はこの関数を握り続けるので、この実体は弱く指しておく。呼び出し先の例外は壁を越えると中身が失われるので、ここで控える
        const weak = new WeakRef(c);
        const ask = (k, a, b, d, e, f, g) => { const c = weak.deref(); try { return +c.calls[k](a, b, d, e, f, g) || 0; } catch (x) { c.thrown = {x}; throw x; } };
        c.id = bridge.create(await hand(bridge, c.memory.buffer), ask, (pages + STACK) * 65536);
        if (typeof c.id === 'string') throw new Error(c.id);
        live?.register(c, {bridge, id: c.id}, c);
        try {
            if (opt.ticks) bridge.ticks(c.id, true);
            if (host.debug) rt.debug_loops();
            if (host.names) rt.keep_names();
            if (host.guard) rt.guard_loops(host.guard);
            const p = rt.alloc(json.length) >>> 0;
            c.rt = rt; // u8 / take が使う
            c.u8.set(json, p);
            const table = rt.__indirect_function_table, t1 = performance.now();
            const at = c.enter(bridge.compile(c.id, p, json.length, table.length));
            if (!at) throw new Error('project.json を解析できません');
            c.code = c.take(at);
            rt.free(p, json.length);
            c.info = JSON.parse(new TextDecoder().decode(c.take(rt.info())));
            c.imports = c.info.imports;
            const t2 = performance.now();
            const bad = bridge.build(c.id, c.code, opt.level ?? 1, opt.jobs || 0);
            if (bad) throw new Error(bad);
            table.grow(c.info.funcs);
            // 機械語が出来るまでと、作れなかったとき用
            if (opt.wasm !== false) {
                c.module = await WebAssembly.compile(shareMemory(c.code).bytes);
                c.program = await WebAssembly.instantiate(c.module, {r: {...rt, memory: c.memory, table, asin: Math.asin, acos: Math.acos, atan: Math.atan, log: Math.log, exp: Math.exp, pow: Math.pow}});
            }
            c.times = {init: t1 - t0, codegen: t2 - t1, engine: performance.now() - t2, stages: marks.map((m, i) => m - (i ? marks[i - 1] : t1))};
            c.rt = {...rt, step: () => c.step()};
            if (opt.wait || !c.program) { await c.settled(); if (!c.native && !c.program) throw new Error(c.nativeError); }
            return c;
        } catch (e) { c.dispose(); throw e; }
    }
    /** 今 step() が機械語で動くか */
    native = false;
    /** 機械語を作れなかった理由 */
    nativeError = null;
    /** 機械語が出来ていれば {ms, bytes, direct: 作品から直接作ったか, why: 直接作れず、V8 用の生成物から作ったときの理由} */
    nativeStats = null;
    /** 機械語が出来たか、作れないと分かったかを見る */
    check () {
        if (this.native || this.nativeError) return true;
        const s = this.bridge.state(this.id);
        if (s === 1) { this.native = true; this.nativeStats = this.bridge.stats(this.id); this.times.native = this.nativeStats.ms; return true; }
        if (s !== 0) { this.nativeError = String(s); return true; }
        return false;
    }
    /** 機械語が出来るか、作れないと分かるまで待つ */
    async settled () { while (this.id !== null && !this.check()) await new Promise(f => setTimeout(f, 4)); return this.native; }
    /** 調査用: 機械語から JS に頼んだ回数 */
    asked () { return this.bridge.stats(this.id).asked.map((n, i) => (n ? `${CALLS[i] || 'grow'} ${n}` : '')).filter(Boolean).join(', '); }
    /** 向こうの結果を受け取る。数でなければ例外 */
    enter (r) {
        if (typeof r === 'number') return r;
        const t = this.thrown;
        this.thrown = null;
        if (t) throw t.x;
        throw String(r).startsWith('Maximum call stack') ? new RangeError(r) : new WebAssembly.RuntimeError(r);
    }
    step () {
        if (!this.native && !this.check() || !this.native) return this.fallback.step();
        // ステップの始まりは native が自分の時計で覚えるが、組み込む側も覚えていることがある
        this.env.js_elapsed(1);
        this.enter(this.bridge.step(this.id));
    }
    /** 共有メモリは TextDecoder に直接渡せない */
    text (p, n = this.rt.out_len()) { return new TextDecoder().decode(this.u8.slice(p >>> 0, (p >>> 0) + n)); }
    /** 機械語とその作業を片付ける。呼ばなくても、この実体が捨てられれば片付く */
    dispose () { if (this.id !== null) { live?.unregister(this); this.bridge.destroy(this.id); this.id = null; this.native = false; this.nativeError ||= '片付けた'; } }
}
