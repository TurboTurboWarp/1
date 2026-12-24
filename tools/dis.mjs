// スクリプトを読める形で表示: node tools/dis.mjs <id> <正規表現> [スプライト名]
import fs from 'node:fs';
import {unzip} from '../web/sb3.js';
const [id, re, sprite] = process.argv.slice(2);
const files = await unzip(new Uint8Array(fs.readFileSync(`projects/${id}.sb3`)));
const p = JSON.parse(new TextDecoder().decode(files.get('project.json')));
const rx = new RegExp(re);
for (const t of p.targets) {
    if (sprite && t.name !== sprite) continue;
    const B = t.blocks;
    const inp = a => { if (!a) return '∅'; const x = a[1]; if (x === null) return '∅'; if (Array.isArray(x)) return x[0] >= 12 ? `[${x[1]}]` : JSON.stringify(x[1]); return ex(B[x]); };
    const ex = b => {
        if (!b) return '?';
        const f = Object.values(b.fields).map(v => v[0]).join(',');
        const i = Object.entries(b.inputs).filter(([k]) => !k.startsWith('SUBSTACK')).map(([, v]) => inp(v)).join(', ');
        const n = b.mutation?.proccode || b.opcode.replace(/^[a-z]+_/, '');
        return `${n}${f ? `<${f}>` : ''}(${i})`;
    };
    const out = [];
    const walk = (k, d) => { for (let b = B[k]; b; b = B[b.next]) { out.push('  '.repeat(d) + ex(b)); for (const s of ['SUBSTACK', 'SUBSTACK2']) if (b.inputs[s]?.[1]) { if (s === 'SUBSTACK2') out.push('  '.repeat(d) + 'else'); walk(b.inputs[s][1], d + 1); } } };
    for (const k in B) {
        if (!B[k].topLevel) continue;
        out.length = 0;
        if (B[k].opcode === 'procedures_definition') out.push(`DEF ${ex(B[B[k].inputs.custom_block[1]])}`);
        walk(k, 0);
        const s = out.join('\n');
        if (rx.test(s)) console.log(`--- ${t.name}\n${s}\n`);
    }
}
