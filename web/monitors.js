// 変数・リストなどのモニター。値は表示中のものだけを wasm から読む。
const ATTR = {
    motion_xposition: [0, 'x座標'], motion_yposition: [1, 'y座標'], motion_direction: [2, '向き'], looks_size: [3, '大きさ'], sound_volume: [4, '音量'],
    sensing_answer: [7, '答え'], sensing_timer: [8, 'タイマー'], music_getTempo: [9, 'テンポ'], sensing_username: [10, 'ユーザー名'], sensing_loudness: [11, '音量 (マイク)']
};
const ROW = 22; // リスト1行の高さ
const el = (tag, cls, text) => { const e = document.createElement(tag); e.className = cls; if (text !== undefined) e.textContent = text; return e; };

export class Monitors {
    /** @param {HTMLElement} root ステージと同じ座標系 (480×360等) の要素 */
    constructor (root, player) {
        this.root = root; this.p = player;
        root.replaceChildren();
        const {vars, monitors, sprites} = player.core.info;
        this.items = [];
        const used = new Set();
        for (const m of monitors) {
            const isVar = m.opcode === 'data_variable' || m.opcode === 'data_listcontents';
            if (isVar) {
                const i = vars.findIndex(v => v[0] === m.id);
                if (i < 0 || used.has(i)) continue;
                used.add(i);
                this.add({i, list: vars[i][3], label: this.label(i), mode: m.mode, on: m.visible, x: m.x, y: m.y, w: m.width, h: m.height, min: m.sliderMin ?? 0, max: m.sliderMax ?? 100, whole: m.isDiscrete !== false});
                continue;
            }
            if (!m.visible) continue;
            const who = m.spriteName ? sprites.indexOf(m.spriteName) : 0;
            if (who < 0) continue;
            const pre = m.spriteName ? `${m.spriteName}: ` : '';
            const {rt} = player.core, text = at => player.core.text(at);
            let read, label;
            if (ATTR[m.opcode]) { const [k, l] = ATTR[m.opcode]; label = pre + l; read = () => text(rt.attr_text(who, k)); }
            else if (m.opcode === 'looks_costumenumbername' || m.opcode === 'looks_backdropnumbername') {
                const k = m.params?.NUMBER_NAME === 'name' ? 6 : 5;
                label = `${pre}${m.opcode.includes('backdrop') ? '背景' : 'コスチューム'}の${k === 6 ? '名前' : '番号'}`;
                read = () => text(rt.attr_text(who, k));
            } else if (m.opcode === 'sensing_mousex') { label = 'マウスのx座標'; read = () => String(Math.round(player.pointer[0])); }
            else if (m.opcode === 'sensing_mousey') { label = 'マウスのy座標'; read = () => String(Math.round(player.pointer[1])); }
            else continue;
            this.add({i: -1, label, read, mode: m.mode, on: true, x: m.x, y: m.y});
        }
        // モニターの定義が無い変数も「表示する」ブロックで現れる
        vars.forEach((v, i) => { if (!used.has(i)) this.add({i, list: v[3], label: this.label(i), mode: v[3] ? 'list' : 'default', on: false, x: null, y: null}); });
    }
    label (i) { const [, name, target] = this.p.core.info.vars[i]; return target ? `${this.p.core.info.sprites[target]}: ${name}` : name; }
    add (m) { this.items.push(m); }
    /** 表示する時に初めて要素を作る */
    build (m) {
        const box = m.box = el('div', `mon ${m.list ? 'list' : m.mode}`);
        if (m.list) {
            box.style.width = `${m.w || 100}px`; box.style.height = `${m.h || 200}px`;
            m.view = el('div', 'rows'); m.pad = el('div', 'pad'); m.foot = el('div', 'foot');
            m.view.append(m.pad);
            box.append(el('div', 'head', m.label), m.view, m.foot);
        } else {
            m.val = el('span', 'val');
            if (m.mode !== 'large') box.append(el('span', 'name', m.label));
            box.append(m.val);
            if (m.mode === 'slider') {
                const s = m.slider = el('input', 'slider');
                s.type = 'range'; s.min = m.min; s.max = m.max; s.step = m.whole ? 1 : 0.01; s.setAttribute('aria-label', m.label);
                s.oninput = () => this.p.core.rt.set_var(m.i, ...this.p.core.send(s.value));
                box.append(s);
            }
        }
        this.root.append(box);
        if (m.x === null) this.place(m);
        box.style.left = `${m.x}px`; box.style.top = `${m.y}px`;
    }
    /** 位置の指定が無いモニターを、他と重ならない所へ置く */
    place (m) {
        const {offsetWidth: w, offsetHeight: h} = m.box;
        const others = this.items.filter(o => o !== m && o.box && !o.box.hidden && o.x !== null).map(o => [o.x, o.y, o.box.offsetWidth, o.box.offsetHeight]);
        m.x = m.y = 5;
        for (let x = 5; x + w < this.p.width; x += 40) {
            for (let y = 5; y + h < this.p.height; y += 5) {
                if (others.every(([a, b, c, d]) => x >= a + c || a >= x + w || y >= b + d || b >= y + h)) { m.x = x; m.y = y; return; }
            }
        }
    }
    update () {
        const {rt} = this.p.core, text = at => this.p.core.text(at);
        for (const m of this.items) {
            if (m.i >= 0) { const s = rt.var_shown(m.i); if (s < 2) m.on = s === 1; }
            if (!m.on) { if (m.box && !m.box.hidden) m.box.hidden = true; continue; }
            if (!m.box) this.build(m);
            if (m.box.hidden) m.box.hidden = false;
            if (m.list) { this.rows(m, rt, text); continue; }
            let v = m.read ? m.read() : text(rt.var_text(m.i));
            if (/^-?\d+(\.\d{7,}|(\.\d+)?e-\d+)$/.test(v)) v = String(+(+v).toFixed(6));
            if (v !== m.last) { m.last = v; m.val.textContent = v; if (m.slider && document.activeElement !== m.slider) m.slider.value = v; }
        }
    }
    /** 見えている行だけを読む */
    rows (m, rt, text) {
        const n = rt.list_count(m.i), from = Math.min(Math.floor(m.view.scrollTop / ROW), Math.max(0, n - 1)), k = Math.min(Math.ceil((m.h || 200) / ROW) + 1, n - from);
        const all = k > 0 ? text(rt.list_rows(m.i, from, k)) : '', key = `${n} ${from} ${all}`;
        if (key === m.last) return;
        m.last = key;
        // 要素の高さには上限があるので、非常に長いリストは末尾を省く
        m.pad.style.height = `${Math.min(n * ROW, 1.5e7)}px`;
        m.pad.replaceChildren(...(k > 0 ? all.split('\u0001') : []).map((s, j) => {
            const r = el('div', 'row'); r.style.top = `${(from + j) * ROW}px`;
            r.append(el('span', 'no', from + j + 1), el('span', 'cell', s.slice(0, 200)));
            return r;
        }));
        m.foot.textContent = n ? `長さ ${n}` : '(空)';
    }
}
