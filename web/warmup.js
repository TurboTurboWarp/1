// コンパイラ自身を先に暖める。ttw.wasm の関数は初めて呼ばれたときに機械語になるので、
// プロジェクトを取得している間に小さな見本を数回コンパイルしておくと、本番の待ち時間が減る。
import {Core} from './core.js';

/** ひと通りの種類のブロックを含む project.json */
export const sample = () => {
    const blocks = {}, V = ['v', 'v'], L = ['l', 'l'];
    let n = 0;
    const B = (opcode, inputs = {}, fields = {}, extra = {}) => { const id = `b${n++}`; blocks[id] = {opcode, next: null, parent: null, inputs, fields, shadow: false, topLevel: false, ...extra}; return id; };
    const lit = x => [1, [10, String(x)]], r = id => [3, id, [10, '']], vr = [3, [12, 'v', 'v'], [10, '']], b = id => [2, id];
    const seq = ids => { ids.forEach((id, i) => { if (ids[i + 1]) blocks[id].next = ids[i + 1]; }); return ids[0]; };
    const hat = (op, ids, fields = {}, inputs = {}) => { const h = B(op, inputs, fields, {topLevel: true, x: 0, y: 0}); blocks[h].next = seq(ids); };
    const op2 = (op, x, y) => B(`operator_${op}`, {NUM1: x, NUM2: y});
    const cmp = (op, x, y) => B(`operator_${op}`, {OPERAND1: x, OPERAND2: y});
    const arg = B('argument_reporter_string_number', {}, {VALUE: ['a', null]});
    const item = x => B('data_itemoflist', {INDEX: x}, {LIST: L});
    const set = x => B('data_setvariableto', {VALUE: x}, {VARIABLE: V});
    const math = () => {
        const e = ['add', 'subtract', 'multiply', 'divide', 'mod'].reduce((a, o, i) => op2(o, r(a), lit(i + 1.5)), arg);
        return [set(r(e)), set(r(B('operator_mathop', {NUM: r(op2('add', r(item(vr)), lit(1)))}, {OPERATOR: ['sin', null]}))), set(r(B('operator_round', {NUM: vr}))),
            set(r(B('operator_join', {STRING1: lit('sample text'), STRING2: vr}))), set(r(B('operator_letter_of', {LETTER: vr, STRING: vr}))), set(r(B('operator_length', {STRING: vr}))),
            set(r(B('operator_random', {FROM: lit(1), TO: lit(10)}))), set(r(B('data_lengthoflist', {}, {LIST: L}))),
            B('data_changevariableby', {VALUE: lit(1)}, {VARIABLE: V}), B('data_addtolist', {ITEM: vr}, {LIST: L}), B('data_replaceitemoflist', {INDEX: vr, ITEM: r(item(vr))}, {LIST: L}),
            B('data_insertatlist', {INDEX: lit(1), ITEM: vr}, {LIST: L}), B('data_deleteoflist', {INDEX: lit('last')}, {LIST: L})];
    };
    const body = () => {
        const c = B('operator_and', {OPERAND1: b(cmp('equals', vr, lit('x'))), OPERAND2: b(B('operator_not', {OPERAND: b(cmp('lt', r(item(vr)), lit(5)))}))});
        return [B('control_repeat', {TIMES: lit(10), SUBSTACK: b(seq(math()))}), B('control_if_else', {CONDITION: b(c), SUBSTACK: b(seq(math())), SUBSTACK2: b(set(vr))}),
            B('control_repeat_until', {CONDITION: b(cmp('gt', vr, lit(3))), SUBSTACK: b(seq([...math(), B('motion_movesteps', {STEPS: vr})]))})];
    };
    const mut = (code, extra = {}) => ({mutation: {tagName: 'mutation', children: [], proccode: code, argumentids: '["a"]', warp: 'true', ...extra}});
    const call = code => B('procedures_call', {a: vr}, {}, mut(code));
    for (const code of ['f %s', 'g %s']) {
        const p = B('procedures_prototype', {}, {}, mut(code, {argumentnames: '["a"]', argumentdefaults: '[""]'}));
        hat('procedures_definition', [...body(), ...(code[0] === 'g' ? [...body(), ...body(), call('f %s')] : [])], {}, {custom_block: [1, p]});
    }
    hat('event_whenflagclicked', [call('f %s'), call('g %s'), B('control_forever', {SUBSTACK: b(seq([...body(), call('g %s'), B('control_wait', {DURATION: lit(0)}), B('looks_show'), B('motion_gotoxy', {X: vr, Y: lit(0)}), B('pen_penDown')]))})]);
    hat('event_whenbroadcastreceived', [B('control_wait_until', {CONDITION: b(cmp('equals', vr, lit(1)))}), B('looks_switchcostumeto', {COSTUME: lit('c')})], {BROADCAST_OPTION: ['m', 'm']});
    const t = {variables: {}, lists: {}, broadcasts: {}, blocks: {}, comments: {}, currentCostume: 0, sounds: [], volume: 100, costumes: [{name: 'c', assetId: '0', dataFormat: 'svg', rotationCenterX: 0, rotationCenterY: 0}]};
    return {targets: [
        {...t, isStage: true, name: 'Stage', layerOrder: 0, broadcasts: {m: 'm'}},
        {...t, isStage: false, name: 's', layerOrder: 1, blocks, variables: {v: ['v', 0]}, lists: {l: ['l', Array.from({length: 3000}, (_, i) => (i % 3 ? i / 8 : `n${i}`))]}, x: 0, y: 0, size: 100, direction: 90, visible: true}
    ], monitors: [], meta: {semver: '3.0.0'}};
};

/** @param {WebAssembly.Module} module ttw.wasm */
export const warmUp = async (module, rounds = 3) => {
    const json = new TextEncoder().encode(JSON.stringify(sample()));
    for (let i = 0; i < rounds; i++) {
        await Core.load(module, json, {});
        await new Promise(r => setTimeout(r));
    }
};
