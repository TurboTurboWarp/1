// プロジェクト1つの実行環境: レンダラ・入力・音声と wasm をつなぐ
import {Core} from './core.js';
import {Renderer} from './render.js';
import {loadCostume, loadSound, useSvg} from './assets.js';
import {rehearse} from './rehearse.js';
import {Pacer} from './pace.js';

useSvg(() => import('../dist/svg.js'));

export class Player {
    /**
     * @param {WebAssembly.Module} module ttw.wasm
     * @param {Map<string, Uint8Array>} files sb3 の中身
     * @param {HTMLCanvasElement} canvas
     * @param {{host?: object, audio?: boolean, ask?: function, rehearse?: number, Core?: typeof Core}} opt rehearse: 裏で試走する時間 (ms) / Core: デスクトップでは NativeCore (web/native.js)
     */
    static async load (module, files, canvas, opt = {}) {
        const p = new Player();
        p.canvas = canvas;
        p.audio = opt.audio === false ? null : new AudioContext();
        p.playing = new Set();
        p.ask = opt.ask || (() => {});
        const c = p.core = await (opt.Core || Core).load(module, files.get('project.json'), {...p.host(), ...opt.host});
        c.rt.pen_lazy(1);
        const {costumes, sounds, width, height} = c.info;
        p.width = width; p.height = height; p.pointer = [0, 0];
        const r = p.renderer = new Renderer(canvas, width, height);
        r.exact = c.info.colors;
        p.fitPen();
        const cache = new Map();
        await Promise.all(costumes.map(async (info, i) => {
            const key = `${info.file} ${info.x} ${info.y} ${info.res}`;
            if (!cache.has(key)) cache.set(key, loadCostume(files.get(info.file), info).catch(() => loadCostume(null, info)));
            const s = r.skins[i] = await cache.get(key);
            c.rt.set_skin(i, s.w, s.h, s.cx, s.cy, s.svg ? 1 : 0, s.max);
        }));
        r.prepare();
        c.rt.ready();
        r.readAhead(JSON.parse(c.text(c.rt.looks())));
        p.rehearsal = opt.rehearse ? rehearse(c, files.get('project.json'), r.skins, opt.rehearse) : Promise.resolve(false);
        if (p.audio) Promise.all(sounds.map(async (f, i) => { p.sounds[i] = await loadSound(p.audio, files.get(f)); }));
        const seed = crypto.getRandomValues(new Uint32Array(4));
        c.rt.seed(...seed);
        return p;
    }
    constructor () {
        this.sounds = []; this.elapsed = 0;
        this.pacer = new Pacer({step: () => { this.step(); this.onstep?.(); }, draw: k => this.draw(k), behind: () => this.renderer.behind()});
    }
    host () {
        const c = () => this.core, r = () => this.renderer;
        return {
            js_now: () => this.pacer.now(),
            js_elapsed: start => (start ? (this.elapsed = performance.now(), 0) : performance.now() - this.elapsed),
            js_load_skin: (id, scale, dim) => {
                const px = r().pixels(r().skins[id], scale);
                if (!px) return 0;
                const at = c().rt.alloc(px.data.length) >>> 0;
                c().u8.set(px.data, at);
                new Uint32Array(c().memory.buffer, dim >>> 0, 2).set([px.width, px.height]);
                return at;
            },
            js_pen_read: at => r().penRead(c().u8, at >>> 0),
            js_pen_lines: (at, n) => r().penLines(c().f32, at, n),
            js_pen_clear: () => r().penClear(),
            js_pen_stamps: (at, n) => r().penStamps(c().f32, at >>> 2, n),
            js_pen_again: k => r().penAgain(k),
            js_pen_settle: () => r().penSettle(),
            js_bubble: (id, think, at, n, right, size) => {
                const s = r().bubble(id, c().text(at, n), think, right);
                new Float64Array(c().memory.buffer, size >>> 0, 2).set(s);
            },
            js_ask: (at, n, show) => this.ask(show ? c().text(at, n) : null),
            js_play: (id, target, volume, pitch, pan) => {
                const buf = this.sounds[id];
                if (!this.audio || !buf) return 0;
                const s = this.audio.createBufferSource(), g = this.audio.createGain(), q = this.audio.createStereoPanner();
                s.buffer = buf; s.connect(g).connect(q).connect(this.audio.destination);
                const h = {s, g, q, target, id};
                for (const o of this.playing) if (o.id === id) o.s.stop();
                this.playing.add(h);
                s.onended = () => this.playing.delete(h);
                this.tune(h, volume, pitch, pan);
                s.start();
                return buf.duration / s.playbackRate.value;
            },
            js_sound: (cmd, target, volume, pitch, pan) => {
                // cmd 0: 全て止める / 1: 音量などを変える / 2: volume 番の音だけ止める
                for (const h of this.playing) if (!cmd) h.s.stop(); else if (h.target !== target) continue; else if (cmd === 1) this.tune(h, volume, pitch, pan); else if (h.id === volume) h.s.stop();
            },
            js_note: (kind, n, secs, volume) => {
                if (!this.audio) return;
                const a = this.audio, g = a.createGain(), t = a.currentTime;
                g.connect(a.destination);
                g.gain.setValueAtTime(volume / 400, t);
                g.gain.exponentialRampToValueAtTime(0.0001, t + (kind ? Math.max(0.05, secs) + 0.1 : 0.15));
                const o = a.createOscillator();
                o.type = kind ? 'triangle' : 'square';
                o.frequency.value = kind ? 440 * 2 ** ((n - 69) / 12) : 80 + n * 20;
                o.connect(g); o.start(t); o.stop(t + (kind ? secs + 0.1 : 0.15));
            }
        };
    }
    tune (h, volume, pitch, pan) { h.g.gain.value = volume / 100; h.s.playbackRate.value = 2 ** (pitch / 120); h.q.pan.value = pan / 100; }

    get rt () { return this.core.rt; }
    greenFlag () { this.audio?.resume(); this.guard(() => this.rt.green_flag()); }
    stop () { this.rt.stop_all(); }
    /** スタックあふれ等でスレッドが死んでも全体は続ける */
    guard (f) { try { f(); } catch (e) { console.error(e); this.error = e; } }
    step () { this.guard(() => this.rt.step()); }
    /** 高品質ペンのペン画面を画面の解像度に合わせる */
    fitPen () {
        const r = this.renderer, k = this.canvas.width / this.width;
        if (this.core.info.hq && r.hq !== k && r.setPen(k)) this.rt.pen_resize(r.penW, r.penH);
    }
    /** @param {number|null} [k] フレーム補間の進み具合 */
    draw (k = null) {
        this.fitPen();
        const at = k === null ? this.rt.draw_list() : this.rt.draw_list_at(k), drawn = this.renderer.draw(this.core.f32, at, this.rt.draw_count());
        if (drawn) this.renderer.mark();
        return drawn;
    }
    /** 画面の更新に合わせて進め始める。fps: 省略すると作品の設定 */
    play (fps = this.core.info.fps) { this.pacer.start(fps, {clock: this.core.info.clock}); }
    key (name, down) { this.rt.on_key(...this.core.send(name), down ? 1 : 0); }
    mouse (x, y, down) { const w = this.width / 2, h = this.height / 2; this.pointer = [Math.max(-w, Math.min(w, x)), Math.max(-h, Math.min(h, y))]; this.rt.on_mouse(x, y, down ? 1 : 0, Math.abs(x) < w && Math.abs(y) < h ? 1 : 0); }
    /** 音とWebGLの資源を手放す */
    dispose () { this.pacer.dispose(); this.stop(); this.audio?.close(); this.renderer.gl.getExtension('WEBGL_lose_context')?.loseContext(); }
    answer (text) { this.rt.on_answer(...this.core.send(text)); }
}
