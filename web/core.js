// ttw.wasm の読み込みと、project.json → 実行可能インスタンス。ブラウザ/Node共用。
const enc = new TextEncoder(), dec = new TextDecoder();

/** host: env.* の実装 (下の noopHost を上書きする) */
export const noopHost = {
    js_now: () => Date.now(), js_elapsed: () => 0, js_load_skin: () => 0, js_pen_read () {}, js_pen_lines () {}, js_pen_clear () {},
    js_pen_stamps () {}, js_pen_again: () => 0, js_pen_settle () {}, js_play: () => 0, js_sound () {}, js_note () {}, js_bubble () {}, js_ask () {}, js_loudness: () => -1, js_cloud () {}, js_debug () {}, js_trace () {}, js_perf: () => performance.now(), js_mark () {},
    js_date: k => { const d = new Date(); return [d.getFullYear(), d.getMonth() + 1, d.getDate(), d.getDay() + 1, d.getHours(), d.getMinutes(), d.getSeconds()][k]; }
};

export class Core {
    /**
     * @param {WebAssembly.Module} module ttw.wasm
     * @param {WebAssembly.Module} [program] 同じ project.json から作った生成物があれば使い回す
     */
    static async load (module, json, host, program) {
        const c = new Core();
        c.rtModule = module;
        c.guard = host.guard || 0;
        const t0 = performance.now(), marks = [];
        c.rt = (await WebAssembly.instantiate(module, {env: {...noopHost, js_mark: i => { marks[i] = performance.now(); }, ...host}, math: Math})).exports;
        c.memory = c.rt.memory;
        const table = c.rt.__indirect_function_table;
        if (host.debug) c.rt.debug_loops();
        if (host.names) c.rt.keep_names();
        if (host.guard) c.rt.guard_loops(host.guard); // 終わらないループを ms で打ち切る
        const p = c.rt.alloc(json.length) >>> 0;
        c.u8.set(json, p);
        const t1 = performance.now();
        const at = c.rt.compile(p, json.length, table.length);
        if (!at) throw new Error('project.json を解析できません');
        c.code = c.take(at);
        c.rt.free(p, json.length);
        c.info = JSON.parse(dec.decode(c.take(c.rt.info())));
        const t2 = performance.now();
        table.grow(c.info.funcs);
        c.imports = c.info.imports;
        const imports = {...c.rt};
        host.wrap?.(imports); // 調査用
        c.module = program || await WebAssembly.compile(c.code);
        c.program = await WebAssembly.instantiate(c.module, {r: {...imports, table, asin: Math.asin, acos: Math.acos, atan: Math.atan, log: Math.log, exp: Math.exp, pow: Math.pow}});
        // 段階別: 解析 / IR / 解析パス / 実体の用意 / 生成
        c.times = {init: t1 - t0, codegen: t2 - t1, engine: performance.now() - t2, stages: marks.map((m, i) => m - (i ? marks[i - 1] : t1))};
        return c;
    }
    get u8 () { return this._u && this._u.buffer === this.memory.buffer ? this._u : (this._u = new Uint8Array(this.memory.buffer)); }
    get f32 () { return this._f && this._f.buffer === this.memory.buffer ? this._f : (this._f = new Float32Array(this.memory.buffer)); }
    take (p) { return this.u8.slice(p >>> 0, (p >>> 0) + this.rt.out_len()); }
    text (p, n = this.rt.out_len()) { return dec.decode(this.u8.subarray(p >>> 0, (p >>> 0) + n)); }
    /** 文字列を渡す (受け取り側が解放する) */
    send (s) { const b = enc.encode(s), p = this.rt.alloc(b.length) >>> 0; this.u8.set(b, p); return [p, b.length]; }
}
