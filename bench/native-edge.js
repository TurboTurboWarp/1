// native 版の端の場合。どれも画面のプロセスを落とさずに、web 版と同じ結果か、同じように例外になること (動かすのは native-edge.mjs)
import {Core} from '../web/core.js';
import {NativeCore} from '../web/native.js';

const module = await WebAssembly.compileStreaming(fetch('../dist/ttw.wasm'));

// ---- 小さな作品を組み立てる ----
let blocks, n = 0;
const lit = x => [1, [10, String(x)]], v = k => [3, [12, k, k], [10, '']], r = id => [3, id, [10, '']], b = id => [2, id], F = k => [k, k];
const B = (opcode, inputs = {}, fields = {}, extra = {}) => { const id = `b${n++}`; blocks[id] = {opcode, next: null, parent: null, inputs, fields, shadow: false, topLevel: false, ...extra}; return id; };
const seq = l => { l.forEach((x, i) => { blocks[x].next = l[i + 1] ?? null; }); return b(l[0]); };
const hat = (op, l, inputs = {}, fields = {}) => { const h = B(op, inputs, fields, {topLevel: true, x: 0, y: 0}); blocks[h].next = seq(l)[1]; };
const mut = (code, k, warp, extra = {}) => ({mutation: {tagName: 'mutation', children: [], proccode: code, argumentids: JSON.stringify(k), warp: String(warp), ...extra}});
const def = (code, k, warp, l) => hat('procedures_definition', l, {custom_block: [1, B('procedures_prototype', {}, {}, mut(code, k, warp, {argumentnames: JSON.stringify(k), argumentdefaults: JSON.stringify(k.map(() => ''))}))]});
const call = (code, args = {}, warp = true) => B('procedures_call', args, {}, mut(code, Object.keys(args), warp));
const arg = k => r(B('argument_reporter_string_number', {}, {VALUE: [k, null]}));
const o = (op, x, y) => B(`operator_${op}`, op === 'lt' || op === 'equals' ? {OPERAND1: x, OPERAND2: y} : op === 'join' ? {STRING1: x, STRING2: y} : {NUM1: x, NUM2: y});
const set = (k, x) => B('data_setvariableto', {VALUE: x}, {VARIABLE: F(k)}), add = (k, x) => B('data_changevariableby', {VALUE: x}, {VARIABLE: F(k)}), log = x => B('data_addtolist', {ITEM: x}, {LIST: F('log')});
const repeat = (k, l) => B('control_repeat', {TIMES: lit(k), SUBSTACK: seq(l)}), forever = l => B('control_forever', {SUBSTACK: seq(l)});
const flag = l => hat('event_whenflagclicked', l);
const target = (name, isStage, blocks) => ({isStage, name, broadcasts: {}, comments: {}, currentCostume: 0, sounds: [{name: 's', assetId: '0'.repeat(32), dataFormat: 'wav', md5ext: `${'0'.repeat(32)}.wav`}], volume: 100, layerOrder: isStage ? 0 : 1, blocks, variables: isStage ? Object.fromEntries(['g', 't', 's', 'live'].map(k => [k, [k, 0]])) : {}, lists: isStage ? {log: ['log', []]} : {},
    costumes: [{name: 'c', assetId: '1'.repeat(32), dataFormat: 'svg', md5ext: `${'1'.repeat(32)}.svg`, rotationCenterX: 5, rotationCenterY: 5}], ...(!isStage && {x: 0, y: 0, size: 100, direction: 90, visible: true, draggable: false, rotationStyle: 'all around'})});
const project = (f, sprites = 1) => {
    blocks = {}; n = 0;
    f();
    return new TextEncoder().encode(JSON.stringify({targets: [target('Stage', true, {}), ...(sprites ? [target('S', false, blocks)] : [])], monitors: [], extensions: [], meta: {semver: '3.0.0', vm: '0.2.0', agent: ''}}));
};

// ---- 動かす ----
const start = async (kind, json, host = {}, native = {wait: true, ticks: true}) => {
    let ticks = 0;
    const c = await kind.load(module, json, {js_now: () => 1.7e12, js_elapsed: s => (s ? (ticks = 0) : ticks++), native, ...host});
    c.info.costumes.forEach((_, i) => c.rt.set_skin(i, 10, 10, 5, 5, 1, 1));
    c.rt.ready(); c.rt.seed(1, 2, 3, 4); c.rt.green_flag();
    return c;
};
const dump = c => c.text(c.rt.dump());
const value = (c, k) => JSON.parse(dump(c))[0][1][k][1];
const steps = (c, k) => { const errors = []; for (let i = 0; i < k; i++) try { c.rt.step(); } catch (e) { errors.push(e); } return errors; };
/** 両方を k 回進めて、状態を比べる */
const same = async (json, k = 10, native) => {
    const a = await start(Core, json), c = await start(NativeCore, json, {}, native);
    const x = [steps(a, k).length, dump(a)], y = [steps(c, k).length, dump(c)];
    const r = x.join() === y.join() ? '' : `違い\n web    ${x.join().slice(0, 200)}\n native ${y.join().slice(0, 200)}`;
    if (!r && !native && !c.native) return `違い: native で動いていない ${c.nativeError}`;
    c.dispose();
    return r;
};
const busy = () => flag([repeat(50, [add('g', lit(1)), log(r(o('join', v('g'), lit('x')))), set('t', r(o('multiply', v('g'), lit(1.5))))]), forever([add('g', lit(1))])]);

window.cases = {
    'スクリプトが無い': () => same(project(() => {})),
    'スプライトも無い': () => same(project(() => {}, 0)),
    '小さな作品': () => same(project(busy)),
    async '終わらない再帰' () {
        // ワープの中で自分を呼び続ける。その回は例外になり、他のスクリプトは進み続ける
        const json = project(() => { def('down', [], true, [add('g', lit(1)), call('down'), add('t', lit(1))]); flag([call('down')]); flag([forever([add('live', lit(1))])]); });
        const out = [];
        for (const kind of [Core, NativeCore]) {
            const c = await start(kind, json), errors = steps(c, 5);
            out.push([errors.length, errors[0]?.name, value(c, 'live'), value(c, 't')].join());
            if (value(c, 'g') < 1000) return `違い: ${value(c, 'g')} 回しか潜れていない`;
        }
        return out[0] === out[1] ? out[1] : `違い ${out.join(' / ')}`;
    },
    async '実行部の中の深い再帰' () {
        // つないだ文字列は木のまま持つ。片側に深い木を平らにするときに、実行部のスタックを使う
        const json = project(() => flag([set('s', lit('abcdefgh')), repeat(200000, [set('s', r(o('join', lit('abcdefgh'), v('s'))))]), set('t', r(B('operator_length', {STRING: v('s')}))), set('g', r(B('operator_letter_of', {LETTER: lit(100001), STRING: v('s')})))]));
        return same(json, 3);
    },
    async '終わらないループの打ち切り' () {
        const json = project(() => { def('spin', [], true, [B('control_repeat_until', {CONDITION: b(o('lt', lit(1), lit(0))), SUBSTACK: seq([add('g', lit(1))])})]); flag([call('spin')]); });
        const c = await start(NativeCore, json, {guard: 300}, {wait: true});
        const t = performance.now(), errors = steps(c, 1), ms = performance.now() - t;
        return errors.length === 1 && ms > 280 && ms < 1000 ? `${ms.toFixed(0)}ms ${errors[0].name}` : `違い: ${ms}ms ${errors.length}件`;
    },
    async 'メモリ不足' () {
        // 1MB の文字列を溜め続ける。中を探すと、つないだだけの文字列が1続きになる
        const json = project(() => flag([set('s', lit('abcdefghijklmnop')), repeat(16, [set('s', r(o('join', v('s'), v('s'))))]), repeat(10000, [log(r(o('join', v('s'), v('g')))), add('g', lit(1)),
            B('control_if', {CONDITION: b(B('operator_contains', {STRING1: r(B('data_itemoflist', {INDEX: v('g')}, {LIST: F('log')})), STRING2: lit('zz')})), SUBSTACK: seq([add('t', lit(1))])})])]));
        const out = [];
        for (const kind of [Core, NativeCore]) { const c = await start(kind, json), e = steps(c, 200); out.push([e.length, e[0]?.message, `${(c.memory.buffer.byteLength / 2 ** 20).toFixed(0)}MB`]); c.dispose?.(); }
        const again = await same(project(busy)), [x, y] = out;
        return x[0] && y[0] && x[1] === y[1] && !again ? out.join(' / ') : `違い: ${out.join(' / ')} ${again}`;
    },
    async '頼んだ先の例外' () {
        // 音を鳴らす所で例外が出たら、同じ例外が step() から出る
        const json = project(() => { flag([B('sound_play', {SOUND_MENU: [1, B('sound_sounds_menu', {}, {SOUND_MENU: ['s', null]}, {shadow: true})]}), add('g', lit(1))]); flag([forever([add('live', lit(1))])]); });
        const mine = new Error('音が出ない'), out = [];
        for (const kind of [Core, NativeCore]) { const c = await start(kind, json, {js_play: () => { throw mine; }}), e = steps(c, 4); out.push([e.length, e[0] === mine, dump(c)].join()); }
        return out[0] === out[1] && out[0].includes(',true,') ? '' : `違い ${out.map(x => x.slice(0, 80)).join(' / ')}`;
    },
    async '終わるまで鳴らすを何度も' () {
        // 鳴らせない音はすぐ終わるので、1ステップに何度も頼む。native は同じステップの中では聞き直さないが、結果は同じ。鳴る音は毎回頼む
        const sound = op => B(op, {SOUND_MENU: [1, B('sound_sounds_menu', {}, {SOUND_MENU: ['s', null]}, {shadow: true})]});
        const json = project(() => { flag([repeat(3000, [sound('sound_playuntildone'), add('g', lit(1))]), sound('sound_play'), log(v('g'))]); flag([forever([add('live', lit(1))])]); }), out = [];
        for (const secs of [0, 0.05]) for (const kind of [Core, NativeCore]) {
            let asked = 0, now = 1.7e12;
            const c = await start(kind, json, {js_play: () => { asked++; return secs; }, js_now: () => now});
            for (let i = 0; i < 40; i++) { now += 33; steps(c, 1); }
            out.push([dump(c), asked]);
        }
        const [a, b, d, e] = out;
        return a[0] === b[0] && d[0] === e[0] && d[1] === e[1] && b[1] <= 40 ? '' : `違い 回数 ${out.map(x => x[1])}`;
    },
    async '組み立ての途中で捨てる' () {
        const json = project(() => { for (let i = 0; i < 40; i++) busy(); });
        let late = 0;
        for (let i = 0; i < 60; i++) { const c = await NativeCore.load(null, json, {}); const t = performance.now(); if (i % 3) await new Promise(f => setTimeout(f, i % 7)); const u = performance.now(); c.dispose(); late = Math.max(late, performance.now() - u); }
        const x = await same(json);
        return x || `捨てるのに最大 ${late.toFixed(1)}ms`;
    },
    async '出来る前は wasm、途中から native' () {
        const json = project(() => { for (let i = 0; i < 60; i++) busy(); });
        const a = await start(Core, json), c = await start(NativeCore, json, {}, {ticks: true});
        let at = -1;
        for (let i = 0; i < 300 && (at < 0 || i < at + 20); i++) { a.rt.step(); c.rt.step(); if (c.native && at < 0) at = i; if (i % 5 === 0) await new Promise(f => setTimeout(f, 2)); if (dump(a) !== dump(c)) return `違い ${i} 回目 (native は ${at} 回目から)`; }
        return at > 0 ? `${at} 回目から native` : `違い: 切り替わらない ${at} ${c.nativeError}`;
    },
    async '同時に多く' () {
        const json = project(busy), l = await Promise.all(Array.from({length: 20}, () => start(NativeCore, json)));
        for (let i = 0; i < 5; i++) for (const c of l) c.rt.step();
        const s = new Set(l.map(dump));
        l.forEach(c => c.dispose());
        return s.size === 1 ? '' : `違い ${s.size}通り`;
    },
    async '何度も作り直す' () {
        // 編集のたびに作っては捨てる。共有メモリは1つで 10GB ほどの番地を使うので、捨てたものが返らないと、いつか作れなくなる
        const json = project(busy);
        for (let i = 0; i < 300; i++) {
            const c = await start(NativeCore, json).catch(e => e);
            if (c instanceof Error) return `違い: ${i} 回目 ${c.message}`;
            steps(c, 2); c.dispose();
            await new Promise(f => setTimeout(f, 1));
        }
    },
    async '壊れたメモリ' () {
        // ページの中のコードは共有メモリに何でも書ける。番地が壊れても、wasm と同じく例外になるだけで、外には出られない
        const json = project(busy), kinds = new Map();
        for (let seed = 1; seed <= 200; seed++) {
            const c = await start(NativeCore, json, {guard: 200}, {wait: true, ticks: true}), u = new Uint32Array(c.memory.buffer), heap = c.rt.__heap_base ? c.rt.__heap_base.value >>> 2 : 0x40000;
            steps(c, 2);
            const at = c.rt.alloc(64) >>> 2;
            for (let i = 0, x = seed; i < 40; i++) { x = Math.imul(x, 1103515245) + 12345 >>> 0; const p = Math.max(heap, at - 60000) + (x >>> 8) % 60000; if (u[p]) u[p] = seed % 2 ? 0xFFFFFF00 : x; }
            for (const e of steps(c, 2)) kinds.set(e.message, (kinds.get(e.message) || 0) + 1);
            c.dispose();
        }
        return await same(json) || [...kinds].map(x => x.join(' ')).join('、');
    },
    async '正しくない生成物' () {
        const c = await start(NativeCore, project(busy)), bad = c.code.slice();
        for (let i = 200; i < bad.length; i += 7) bad[i] ^= 85;
        const r = c.bridge.build(c.id, bad, 1, 2);
        return typeof r === 'string' && r ? r : '違い: 通ってしまった';
    },
    async '捨てた後に進める' () {
        const c = await start(NativeCore, project(busy));
        steps(c, 2); c.dispose(); c.dispose();
        return steps(c, 2).length ? '違い: 例外' : value(c, 'g');
    }
};
/** 機械語を作れなかったとき (環境変数 TTW_FAIL を付けて起動する)。half: 直接作るのだけができないとき */
window.fallback = async half => {
    const json = project(busy), c = await start(NativeCore, json), s = c.nativeStats;
    if (half ? !c.native || s.direct || !s.why : c.native || !c.nativeError) return `違い: ${c.native} ${c.nativeError} ${JSON.stringify(s)}`;
    return await same(json, 10, {wait: true, ticks: true}) || (half ? s.why : c.nativeError);
};
