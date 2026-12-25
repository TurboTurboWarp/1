// 再生画面
import {Player} from './player.js';
import {Monitors} from './monitors.js';
import {fetchProject, unzip} from './sb3.js';
import {warmUp} from './warmup.js';

const $ = id => document.getElementById(id);
const stage = $('stage'), layer = $('layer'), note = $('note'), info = $('info'), ask = $('ask'), reply = $('reply'), start = $('start');
const KEYS = {
    ' ': 'space', ArrowLeft: 'left arrow', ArrowUp: 'up arrow', ArrowRight: 'right arrow', ArrowDown: 'down arrow', Enter: 'enter', Backspace: 'backspace', Delete: 'delete',
    Shift: 'shift', CapsLock: 'caps lock', ScrollLock: 'scroll lock', Control: 'control', Escape: 'escape', Insert: 'insert', Home: 'home', End: 'end', PageUp: 'page up', PageDown: 'page down'
};

// 取得を待つ間にコンパイラを暖めておく
const compiled = WebAssembly.compileStreaming(fetch(new URL('../dist/ttw.wasm', import.meta.url)));
compiled.then(m => warmUp(m)).catch(() => {});

let cur = null, turn = 0, size = [480, 360];

/** ステージを画面に収まる大きさにし、描画の解像度を合わせる */
const layout = () => {
    const [W, H] = size, full = document.fullscreenElement === $('wrap');
    const room = full ? [innerWidth, innerHeight] : [Math.min(960, document.documentElement.clientWidth - 34), Math.max(240, innerHeight - stage.getBoundingClientRect().top - scrollY - 18)];
    const k = Math.max(0.1, Math.min(room[0] / W, room[1] / H));
    stage.style.width = `${W * k + (full ? 0 : 2)}px`; stage.style.height = `${H * k + (full ? 0 : 2)}px`;
    layer.style.width = `${W}px`; layer.style.height = `${H}px`; layer.style.transform = `scale(${k})`;
    if (cur) {
        const d = devicePixelRatio || 1;
        cur.canvas.width = Math.round(W * k * d); cur.canvas.height = Math.round(H * k * d);
        cur.player.renderer.invalidate();
        cur.player.draw();
    }
};
addEventListener('resize', layout);
document.addEventListener('fullscreenchange', layout);

const close = () => {
    if (!cur) return;
    cancelAnimationFrame(cur.raf);
    cur.player.dispose(); cur.canvas.remove();
    cur = null;
    layer.replaceChildren(); ask.hidden = true; start.hidden = true;
    for (const b of ['go', 'halt', 'full']) $(b).disabled = true;
};

/** @param {(say: (s: string) => void) => Promise<{title: string, files: Map<string, Uint8Array>}>} get */
const open = async get => {
    const me = ++turn;
    close();
    $('title').textContent = ''; info.textContent = '';
    const say = s => { if (me === turn) note.textContent = s; };
    say('読み込み中…');
    let canvas, player;
    try {
        const {title, files} = await get(say);
        if (me !== turn) return;
        if (!files.has('project.json')) throw new Error('project.json がありません。Scratch 3 の .sb3 ではないようです');
        say('準備中…');
        canvas = document.createElement('canvas');
        player = await Player.load(await compiled, files, canvas, {rehearse: 1500, ask: q => {
            const was = !ask.hidden;
            ask.hidden = q === null;
            if (q === null) { if (was && document.activeElement === reply) stage.focus(); return; }
            ask.querySelector('label').textContent = q; reply.value = ''; reply.focus();
        }});
        if (me !== turn) { player.dispose(); return; }
        $('title').textContent = title; document.title = title ? `${title} - TurboTurboWarp` : 'TurboTurboWarp';
        say('');
        stage.prepend(canvas);
        size = [player.width, player.height];
        cur = {player, canvas, monitors: new Monitors(layer, player), last: 0, raf: 0, n: 0, since: performance.now(), busy: 0};
        const t = player.core.times, ms = (t.codegen + t.engine).toFixed(1);
        info.textContent = `コンパイル ${ms} ms`;
        layout();
        cur.monitors.update();
        for (const b of ['go', 'halt', 'full']) $(b).disabled = false;
        start.hidden = false;
        const me2 = cur, frame = 1000 / player.core.info.fps;
        const tick = now => {
            if (cur !== me2) return;
            cur.raf = requestAnimationFrame(tick);
            // 画面の更新間隔の揺れで1回飛ばさないよう、少し早めでも進める
            if (now - cur.last < frame - 1.5) return;
            cur.last = Math.max(cur.last + frame, now - frame);
            const a = performance.now();
            player.step(); player.draw(); cur.monitors.update();
            cur.busy += performance.now() - a; cur.n++;
            if (now - cur.since > 1000) {
                info.textContent = `コンパイル ${ms} ms ・ ${Math.round(cur.n * 1000 / (now - cur.since))} fps ・ 1フレーム ${(cur.busy / cur.n).toFixed(1)} ms`;
                cur.n = 0; cur.busy = 0; cur.since = now;
            }
        };
        cur.raf = requestAnimationFrame(tick);
    } catch (e) {
        console.error(e);
        if (me === turn) { close(); say(`読み込めませんでした。\n${/HTTP 404/.test(e.message) ? 'プロジェクトが見つかりません (非公開または削除済み)。' : e.message}`); }
    }
};
const openId = id => { $('id').value = id; open(say => fetchProject(id, (n, all) => say(`素材を取得中… ${n} / ${all}`))); };
const openFile = f => open(async () => ({title: f.name.replace(/\.sb3$/i, ''), files: await unzip(new Uint8Array(await f.arrayBuffer()))}));

const fromHash = () => { const id = /^#(\d+)$/.exec(location.hash)?.[1]; if (id) openId(id); };
$('open').onsubmit = e => {
    e.preventDefault();
    const id = /\d+/.exec($('id').value)?.[0];
    if (!id) { note.textContent = cur ? '' : 'URL か番号を入力してください。'; $('id').focus(); return; }
    if (location.hash === `#${id}`) openId(id); else location.hash = id;
};
addEventListener('hashchange', fromHash);
$('file').onchange = e => { const f = e.target.files[0]; e.target.value = ''; if (f) openFile(f); };
addEventListener('dragover', e => e.preventDefault());
addEventListener('drop', e => { e.preventDefault(); const f = e.dataTransfer.files[0]; if (f) openFile(f); });

stage.tabIndex = -1;
stage.style.outline = 'none';
const go = () => { if (!cur) return; start.hidden = true; cur.player.greenFlag(); stage.focus({preventScroll: true}); };
$('go').onclick = go; start.onclick = go;
$('halt').onclick = () => { cur?.player.stop(); };
$('full').onclick = () => $('wrap').requestFullscreen?.();
ask.onsubmit = e => { e.preventDefault(); const v = reply.value; reply.value = ''; stage.focus({preventScroll: true}); cur?.player.answer(v); };

// --- 入力 ---
let down = false;
const point = e => {
    if (!cur) return;
    const b = cur.canvas.getBoundingClientRect();
    cur.player.mouse(((e.clientX - b.left) / b.width - 0.5) * size[0], (0.5 - (e.clientY - b.top) / b.height) * size[1], down);
};
const onStage = e => cur && start.hidden && (e.target === cur.canvas || e.target === layer || e.target === stage);
stage.addEventListener('pointerdown', e => { if (!onStage(e)) return; down = true; cur.canvas.setPointerCapture(e.pointerId); stage.focus({preventScroll: true}); point(e); });
addEventListener('pointermove', point);
for (const t of ['pointerup', 'pointercancel']) addEventListener(t, e => { if (down) { down = false; point(e); } });
stage.addEventListener('contextmenu', e => e.preventDefault());

const typing = e => e.target instanceof HTMLInputElement || e.target instanceof HTMLButtonElement;
const held = new Map(); // 物理キー → 送った名前 (Shift を先に離しても対応する名前で離す)
const key = (e, on) => {
    if (!cur || (on && (typing(e) || e.metaKey))) return;
    const name = on ? KEYS[e.key] || ([...e.key].length === 1 ? e.key : null) : held.get(e.code);
    if (!name) return;
    if (on) held.set(e.code, name); else held.delete(e.code);
    if (on && !e.ctrlKey && !e.altKey) e.preventDefault();
    cur.player.key(name, on);
};
addEventListener('keydown', e => key(e, true));
addEventListener('keyup', e => key(e, false));
addEventListener('blur', () => { for (const name of held.values()) cur?.player.key(name, false); held.clear(); });

layout();
fromHash();
