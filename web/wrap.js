// 吹き出しの折り返し。scratch-render の TextWrapper と同じく、単語の切れ目 (UAX #14。よく使う文字の規則だけ) で折る
const CLASSES = [
    ['BK', /[\n\v\f\r\x85\u2028\u2029]/], ['SP', / /], ['ZW', /\u200b/], ['WJ', /[\u2060\ufeff]/], ['GL', /[\xa0\u202f\u2007\u2011]/], ['ZJ', /\u200d/],
    ['CM', /[\p{M}\x00-\x08\x0e-\x1f\x7f-\x84\x86-\x9f\u{1f3fb}-\u{1f3ff}\u200c\u200e\u200f]/u],
    ['OP', /[\p{Ps}¡¿]/u], ['CP', /[)\]]/], ['CL', /[\p{Pe}、。，．｡､]/u], ['QU', /[\p{Pi}\p{Pf}"']/u], ['EX', /[!?！？]/], ['IS', /[,.:;]/], ['SY', /\//],
    ['NS', /[々〻ゝゞヽヾーｰァィゥェォッャュョヮヵヶㇰ-ㇿぁぃぅぇぉっゃゅょゎゕゖ・･：；〜゠゛゜ﾞﾟｧ-ｯ‼⁇⁈⁉〼]/], ['AL', /[ｦ-ﾝ]/], ['IN', /[․‥…]/], ['HY', /-/], ['B2', /—/],
    ['BA', /[\t|\xad‐‒–†‡\u2000-\u2006\u2008-\u200a\u3000]/], ['BB', /[´]/], ['PR', /[+\\$£¤¥±€₩₽№−＄￥￡]/], ['PO', /[%¢°‰′″℃℉％￠]/],
    ['RI', /[\u{1f1e6}-\u{1f1ff}]/u], ['HL', /[\u05d0-\u05ea]/], ['H2', /[가-힣]/],
    ['ID', /[\p{Script=Han}\p{Script=Hiragana}\p{Script=Katakana}\u3000-\u33ff\uff01-\uffe6]|[\u231a\u231b\u23f0-\u23f3\u2600-\u2603\u2614\u2615\u2618\u261a-\u261f\u2639-\u263b\u2668\u267f\u26bd-\u26c8\u26cd\u26cf-\u26d1\u26d3\u26d4\u26d8\u26d9\u26dc\u26df-\u26e1\u26ea\u26f1-\u26f5\u26f7-\u26fa\u26fd-\u2704\u2708-\u270d\u2764]|[\u{1f000}-\u{1f0ff}\u{1f10d}-\u{1f10f}\u{1f16c}-\u{1f1ff}\u{1f200}-\u{1f64f}\u{1f680}-\u{1f6ff}\u{1f7e0}-\u{1faff}]/u],
    ['NU', /[\p{Nd}]/u]
];
const memo = new Map();
const kind = c => { let k = memo.get(c); if (!k) memo.set(c, k = (CLASSES.find(x => x[1].test(c)) || ['AL'])[0]); return k; };
const is = (k, s) => s.includes(k);
/** a の後ろ、b の前で折れるか。sp: 間に空白があるか */
const may = (a, b, sp, ri) => {
    if (b === 'ZW' || a === 'WJ' && !sp || b === 'WJ') return a === 'ZW' && b !== 'ZW';
    if (a === 'ZW') return true;
    if (a === 'GL' && !sp) return false;
    if (b === 'GL') return sp || is(a, 'BA HY');
    if (is(b, 'CL CP EX IS SY') || a === 'OP') return false;
    if (a === 'QU' && b === 'OP' || is(a, 'CL CP') && b === 'NS' || a === 'B2' && b === 'B2') return false;
    if (sp) return true;
    if (a === 'QU' || b === 'QU' || is(b, 'BA HY NS') || a === 'BB' || b === 'IN' && is(a, 'AL HL ID H2 NU IN')) return false;
    const al = 'AL HL', id = 'ID H2';
    if (is(a, al) && b === 'NU' || a === 'NU' && is(b, al) || a === 'PR' && is(b, id) || is(a, id) && b === 'PO') return false;
    if (is(a, 'PR PO') && is(b, al) ) return false;
    if (is(a, 'CL CP NU') && is(b, 'PO PR') || is(a, 'PO PR') && is(b, 'OP NU') || is(a, 'HY IS NU SY') && b === 'NU') return false;
    if (is(a, al) && is(b, al) || a === 'IS' && is(b, al) || is(a, 'AL HL NU') && b === 'OP' || a === 'CP' && is(b, 'AL HL NU')) return false;
    return !(a === 'RI' && b === 'RI' && ri % 2);
};
/** 折れるところまでの切れ端 [文字列, 必ず改行するか] */
export const pieces = text => {
    const out = [], cs = Array.from(text);
    let from = 0, at = 0, a = null, sp = false, ri = 0, joined = false;
    const cut = hard => { out.push([text.slice(from, at), hard]); from = at; };
    for (let i = 0; i < cs.length; at += cs[i++].length) {
        const c = cs[i];
        let k = kind(c);
        if (a === 'BK') { if (!(c === '\n' && cs[i - 1] === '\r')) cut(true); a = null; sp = false; }
        if (k === 'BK') { a = k; continue; }
        if (k === 'SP') { a = a === null ? 'WS' : a === 'WS' ? 'AL' : a; sp = true; joined = false; continue; }
        if ((k === 'CM' || k === 'ZJ') && a !== null && a !== 'WS' && !sp && a !== 'ZW') { joined = k === 'ZJ'; continue; }
        if (k === 'CM' || k === 'ZJ') k = 'AL';
        if (a !== null && a !== 'WS' && !joined && may(a, k, sp, ri)) cut(false);
        ri = k === 'RI' ? (a === 'RI' && !sp ? ri + 1 : 1) : 0;
        a = k; sp = false; joined = false;
    }
    if (a === 'BK') cut(true); else if (from < text.length) cut(false);
    return out;
};
const letters = globalThis.Intl?.Segmenter && new Intl.Segmenter(undefined, {granularity: 'grapheme'});
/** @param {(s: string) => number} width */
export const wrap = (text, max, width) => {
    const lines = [];
    let line = null;
    for (const [word, hard] of pieces(text)) {
        if (width((line || '') + word) <= max) line = (line || '') + word;
        else if (width(word) <= max) { if (line !== null) lines.push(line); line = word; }
        else for (const c of letters ? Array.from(letters.segment(word), x => x.segment) : word) {
            if (line === null || width(line + c) <= max) line = (line || '') + c;
            else { lines.push(line); line = c; }
        }
        if (hard) { lines.push(line); line = null; }
    }
    if (line || !lines.length) lines.push(line || '');
    return lines;
};
