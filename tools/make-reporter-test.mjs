// 値を返す手続き (TurboWarp の custom reporter) の検証用プロジェクトを作る。
// node tools/make-reporter-test.mjs && node bench/run.mjs --verify 1
import fs from 'node:fs';
import {zip} from '../web/sb3.js';
const blocks = {};
let n = 0;
const lit = x => [1, [10, String(x)]], v = k => [3, [12, k, k], [10, '']], r = id => [3, id, [10, '']], b = id => [2, id], F = k => [k, k];
const B = (opcode, inputs = {}, fields = {}, extra = {}) => { const id = `b${n++}`; blocks[id] = {opcode, next: null, parent: null, inputs, fields, shadow: false, topLevel: false, ...extra}; return id; };
const seq = l => { l.forEach((x, i) => { blocks[x].next = l[i + 1] ?? null; }); return l[0]; };
const hat = (op, l, inputs = {}, fields = {}) => { const h = B(op, inputs, fields, {topLevel: true, x: 0, y: 0}); blocks[h].next = seq(l); };
const mut = (code, k, warp, extra = {}) => ({mutation: {tagName: 'mutation', children: [], proccode: code, argumentids: JSON.stringify(k), warp: String(warp), ...extra}});
const def = (code, k, warp, l) => hat('procedures_definition', l, {custom_block: [1, B('procedures_prototype', {}, {}, mut(code, k, warp, {argumentnames: JSON.stringify(k), argumentdefaults: JSON.stringify(k.map(() => ''))}))]});
const call = (code, args) => B('procedures_call', args, {}, mut(code, Object.keys(args), true, {return: '1'}));
const stat = (code, args) => B('procedures_call', args, {}, mut(code, Object.keys(args), true));
const arg = k => r(B('argument_reporter_string_number', {}, {VALUE: [k, null]}));
const o = (op, x, y) => B(`operator_${op}`, op === 'lt' || op === 'equals' ? {OPERAND1: x, OPERAND2: y} : op === 'join' ? {STRING1: x, STRING2: y} : {NUM1: x, NUM2: y});
const set = (k, x) => B('data_setvariableto', {VALUE: x}, {VARIABLE: F(k)}), log = x => B('data_addtolist', {ITEM: x}, {LIST: F('log')});
const ret = x => B('procedures_return', {VALUE: x});
// 再帰
def('fib %s', ['a'], true, [B('control_if', {CONDITION: b(o('lt', arg('a'), lit(2))), SUBSTACK: b(ret(arg('a')))}),
    ret(r(o('add', r(call('fib %s', {a: r(o('subtract', arg('a'), lit(1)))})), r(call('fib %s', {a: r(o('subtract', arg('a'), lit(2)))})))))]);
// 副作用のある手続き。評価順が結果に出る
def('next %s', ['a'], true, [set('g', r(o('add', v('g'), arg('a')))), ret(v('g'))]);
// 文字列を返す・ループの途中で返る・値を返さずに終わる
def('rep %s %s', ['s', 'k'], true, [set('t', lit('')), B('control_repeat', {TIMES: lit(1000), SUBSTACK: b(seq([
    B('control_if', {CONDITION: b(o('equals', r(B('operator_length', {STRING: v('t')})), arg('k'))), SUBSTACK: b(ret(v('t')))}), set('t', r(o('join', v('t'), arg('s'))))]))}), ret(lit('too long'))]);
def('none', [], true, [set('g', lit(0))]);
hat('event_whenflagclicked', [B('data_deletealloflist', {}, {LIST: F('log')}), set('g', lit(0)), log(r(call('fib %s', {a: lit(15)}))),
    log(r(o('subtract', r(call('next %s', {a: lit(5)})), r(call('next %s', {a: lit('7')}))))), log(r(o('join', r(call('next %s', {a: lit('x')})), r(call('next %s', {a: lit(0.5)}))))),
    log(r(call('rep %s %s', {s: lit('ab'), k: lit(20)}))), log(r(call('rep %s %s', {s: lit('ab'), k: lit(3)}))), log(r(call('none', {}))), stat('next %s', {a: lit(100)}), log(v('g')),
    B('control_repeat', {TIMES: r(call('fib %s', {a: lit(6)})), SUBSTACK: b(seq([log(r(call('next %s', {a: r(call('fib %s', {a: v('i')}))}))), B('data_changevariableby', {VALUE: lit(1)}, {VARIABLE: F('i')}),
        B('control_if', {CONDITION: b(o('lt', lit(500), r(call('next %s', {a: lit(1)})))), SUBSTACK: b(log(lit('big')))})]))}),
    B('control_repeat_until', {CONDITION: b(o('lt', lit(2000), r(call('next %s', {a: lit(3)})))), SUBSTACK: b(set('u', r(call('rep %s %s', {s: lit('é日'), k: lit(8)}))))}), log(v('u'))]);
const base = {broadcasts: {}, comments: {}, currentCostume: 0, sounds: [], volume: 100, costumes: [{name: 'c', assetId: '0123456789abcdef0123456789abcdef', dataFormat: 'svg', md5ext: '0123456789abcdef0123456789abcdef.svg', rotationCenterX: 5, rotationCenterY: 5}]};
const project = {targets: [
    {...base, isStage: true, name: 'Stage', layerOrder: 0, blocks: {}, variables: Object.fromEntries(['g', 't', 'i', 'u'].map(k => [k, [k, 0]])), lists: {log: ['log', []]}},
    {...base, isStage: false, name: 'S', layerOrder: 1, blocks, variables: {}, lists: {}, x: 0, y: 0, size: 100, direction: 90, visible: true, draggable: false, rotationStyle: 'all around'}
], monitors: [], extensions: [], meta: {semver: '3.0.0', vm: '0.2.0', agent: ''}};
const enc = s => new TextEncoder().encode(s);
fs.mkdirSync('projects', {recursive: true});
fs.writeFileSync('projects/1.sb3', await zip(new Map([['project.json', enc(JSON.stringify(project))], ['0123456789abcdef0123456789abcdef.svg', enc('<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>')]])));
