// デスクトップ専用の実行系の preload 側。contextIsolation のまま、ページに機械語の入口だけを渡す。
//   require('ttw/native/preload.cjs').install()
// ページから届くのは数だけで、Node には触れられない。機械語にする wasm は V8 に検査させてから通すので、
// ページの中のコードが何を渡しても、wasm と同じく共有メモリの中しか読み書きできない。
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const NAMES = ['sin', 'cos', 'tan', 'atan2', 'pow', 'asin', 'acos', 'atan', 'log', 'exp'];
/** native の数学関数が、この V8 の Math と1ビットも違わないか */
const checkMath = native => {
    const same = (i, x, y) => Object.is(Math[NAMES[i]](x, y), native.math(i, x, y));
    let s = 12345;
    const next = () => (s = (Math.imul(s, 1103515245) + 12345) >>> 0) / 2 ** 32;
    for (let i = 0; i < NAMES.length; i++) {
        for (const x of [0, -0, 1, -1, 0.5, -0.5, Infinity, -Infinity, NaN, 1e-310, 1e300]) for (const y of [0, -0, 1, -1, 0.5, 2, Infinity, -Infinity, NaN]) if (!same(i, x, y)) return NAMES[i];
        for (let k = 0; k < 500; k++) {
            const wide = i === 5 || i === 6 ? 1 : 10 ** (k % 7 - 2), x = (next() * 2 - (i === 4 || i === 8 ? 0 : 1)) * wide;
            if (!same(i, x, (next() * 2 - 1) * 8)) return NAMES[i];
        }
    }
    return null;
};

/** 実行系を読み込む。使えなければ例外 */
const open = dir => {
    dir ||= path.join(__dirname, '..', 'dist', 'native', `${process.platform}-${process.arch}`).replace(/([\\/])app\.asar([\\/])/, '$1app.asar.unpacked$2');
    const native = require(path.join(dir, 'ttw.node')), wasm = fs.readFileSync(path.join(dir, 'ttw.wasm'));
    const bad = checkMath(native);
    if (bad) throw new Error(`Math.${bad} の結果がこの V8 と違う`);
    return {native, wasm};
};

/** ページに渡すもの。例外は壁を越えると中身が失われるので、失敗は文字列で返す */
const api = ({native, wasm}) => {
    const buffers = new Map(), views = new Map();
    const compile = native.names().indexOf('compile'), step = native.names().indexOf('step');
    // ページが替わった後でも、捨てられた実体の後片付け (FinalizationRegistry) は呼ばれることがある。
    // そのときには Node の環境がもう無く、native に触れると落ちる
    let gone = false;
    addEventListener('pagehide', () => { gone = true; });
    addEventListener('pageshow', () => { gone = false; });
    const safe = f => (...a) => { if (gone) return 'native: ページはもう無い'; try { return f(...a); } catch (e) { return String(e && e.message || e) || 'native: 失敗'; } };
    const own = id => { if (!views.has(id)) throw new Error('無い番号'); return id; };
    // 受け取られなかったものは捨てる。タイマーには名前だけを持たせる (メモリごと掴むと、作り直しが続いたときに番地が尽きる)
    const forget = key => setTimeout(() => buffers.delete(key), 10000);
    addEventListener('message', e => {
        const d = e.data;
        if (e.source === window && d && typeof d.ttwNative === 'string' && d.buffer instanceof SharedArrayBuffer) { buffers.set(d.ttwNative, d.buffer); forget(d.ttwNative); }
    });
    return {
        runtime: () => new Uint8Array(wasm),
        has: key => buffers.has(key),
        create: safe((key, host, top) => {
            const u8 = new Uint8Array(buffers.get(key));
            buffers.delete(key);
            const id = native.create(u8, host, top);
            views.set(id, u8);
            return id;
        }),
        ticks: safe((id, on) => { native.option(own(id), 0, on ? 1 : 0); return 0; }),
        compile: safe((id, at, n, base) => native.call(own(id), compile, at, n, base)),
        /** 始められなければ理由を返す */
        build: safe((id, code, level, jobs) => {
            // 壁を越えるときに写されているので、検査の後で書き換えられることはない
            if (!WebAssembly.validate(code)) throw new Error('native: 生成物が正しくない');
            native.build(own(id), code, level, jobs > 0 ? jobs : Math.max(1, os.availableParallelism() - 2));
            return '';
        }),
        /** 0: まだ, 1: 出来た, 文字列: 作れなかった */
        state: safe(id => native.state(own(id), 0)),
        stats: safe(id => native.stats(own(id))),
        step: safe(id => { native.call(id, step); return 0; }),
        destroy: safe(id => { if (views.delete(id)) native.destroy(id); return 0; })
    };
};

/**
 * ページの window.ttwNative に、web/native.js が使うものを出す。使えない環境でも例外は出さず、理由を出しておく
 * @param {{dir?: string}} [opt] dir: ttw.node と ttw.wasm のある場所
 * @returns {string|null} 使えない理由
 */
const install = ({dir} = {}) => {
    const {contextBridge} = require('electron');
    let it;
    try { it = api(open(dir)); } catch (e) { it = {error: `native: ${e && e.message || e}`}; }
    contextBridge.exposeInMainWorld('ttwNative', it);
    return it.error || null;
};

module.exports = {install, open, checkMath};
