// 画面に出さないステップのペンを省いても、見える絵が変わらないかを調べる
import {Player} from '../web/player.js';
import {load} from './page.js';

window.compareLazy = async (id, steps) => {
    let now = 1.7e12, ticks = 0;
    const files = await load(id);
    const open = async lazy => {
        const canvas = document.createElement('canvas'); canvas.width = 960; canvas.height = 720;
        const p = await Player.load(await WebAssembly.compileStreaming(fetch('../dist/ttw.wasm')), files, canvas, {audio: false, host: {js_now: () => now, js_elapsed: s => (s ? (ticks = 0) : ticks++), js_perf: () => 0}});
        canvas.width = p.width * 2; canvas.height = p.height * 2;
        p.rt.pen_lazy(lazy); p.rt.seed(1, 2, 3, 4);
        // ペン画面の大きさは、描くときに画面へ合わせる
        p.draw(); p.greenFlag();
        return p;
    };
    // 0: どのステップのペンもすぐ描く / 1: 画面に出すときに描く
    const pair = [await open(0), await open(1)], fps = pair[0].core.info.fps || 60;
    const read = p => { const gl = p.renderer.gl, d = new Uint8Array(gl.drawingBufferWidth * gl.drawingBufferHeight * 4); p.renderer.invalidate(); p.draw(); gl.readPixels(0, 0, gl.drawingBufferWidth, gl.drawingBufferHeight, gl.RGBA, gl.UNSIGNED_BYTE, d); return d; };
    const r = {looks: 0, worst: 0, most: 0, commands: [0, 0]}, end = performance.now() + 9000;
    pair.forEach((p, i) => { const f = p.renderer.penLines.bind(p.renderer); p.renderer.penLines = (a, b, n) => { r.commands[i] += n; f(a, b, n); }; });
    for (let s = 0, n = 1; s < steps && performance.now() < end; n = n % 4 + 1) {
        for (let k = 0; k < n; k++, s++) { now += 1000 / fps; for (const p of pair) { ticks = 0; p.step(); } }
        // 同じ SVG を違う大きさで描く順番が変わると、Chrome のキャッシュのせいで写りが変わる。両者で揃える
        for (const p of pair) p.rt.pen_show();
        const look = (r.groups = (r.groups || 0) + 1) % 8 === 0;
        if (!look) { for (const p of pair) p.draw(); continue; }
        const [a, b] = pair.map(read);
        let worst = 0, most = 0;
        for (let i = 0; i < a.length; i += 4) { const d = Math.max(Math.abs(a[i] - b[i]), Math.abs(a[i + 1] - b[i + 1]), Math.abs(a[i + 2] - b[i + 2])); if (d) { most++; if (d > worst) worst = d; } }
        r.looks++; r.worst = Math.max(r.worst, worst); r.most = Math.max(r.most, most / (a.length / 4));
        await new Promise(ok => setTimeout(ok));
    }
    for (const p of pair) p.dispose();
    return r;
};
window.lazyReady = true;
