// Scratch API からの取得と、sb3 (ZIP) の読み書き。依存なし。ブラウザと Node で共用。

const API = 'https://api.scratch.mit.edu/projects/';
const PROJECTS = 'https://projects.scratch.mit.edu/';
const ASSETS = 'https://assets.scratch.mit.edu/internalapi/asset/';
// api.scratch.mit.edu は CORS を許可しないため、ブラウザでは中継を使う
const TRAMPOLINE = 'https://trampoline.turbowarp.org/api/projects/';

const get = async (url, tries = 4) => {
    for (let i = 0; ; i++) {
        let error;
        try {
            const res = await fetch(url);
            if (res.ok) return new Uint8Array(await res.arrayBuffer());
            error = new Error(`HTTP ${res.status} ${url.split('?')[0]}`);
            if (res.status === 404 || res.status === 403) throw Object.assign(error, {fatal: true});
        } catch (e) { error = e; }
        if (error.fatal || i + 1 >= tries) throw error;
        await new Promise(r => setTimeout(r, 500 * 2 ** i));
    }
};

const isBrowser = typeof document !== 'undefined';

/** project.json と全アセットを取得する。files: Map<name, Uint8Array> */
export const fetchProject = async (id, onProgress = () => {}) => {
    const meta = JSON.parse(new TextDecoder().decode(await get((isBrowser ? TRAMPOLINE : API) + id)));
    const raw = await get(`${PROJECTS}${id}?token=${meta.project_token}`);
    if (raw[0] === 0x50 && raw[1] === 0x4b) return {title: meta.title, files: await unzip(raw)};
    const files = new Map([['project.json', raw]]);
    const project = JSON.parse(new TextDecoder().decode(raw));
    if (!project.targets) throw new Error('Scratch 3 形式ではありません (sb/sb2)');
    const names = new Set();
    for (const t of project.targets) {
        for (const a of [...t.costumes, ...t.sounds]) names.add(a.md5ext || `${a.assetId}.${a.dataFormat}`);
    }
    const queue = [...names];
    let done = 0;
    await Promise.all(Array.from({length: 12}, async () => {
        while (queue.length) {
            const name = queue.shift();
            try { files.set(name, await get(`${ASSETS}${name}/get/`)); } catch (e) { if (!e.fatal) throw e; }
            onProgress(++done, names.size);
        }
    }));
    return {title: meta.title, files};
};

export const fetchSb3 = async id => zip((await fetchProject(id)).files);

const crcTable = Uint32Array.from({length: 256}, (_, n) => {
    for (let k = 0; k < 8; k++) n = n & 1 ? 0xedb88320 ^ (n >>> 1) : n >>> 1;
    return n;
});
const crc32 = d => {
    let c = -1;
    for (let i = 0; i < d.length; i++) c = crcTable[(c ^ d[i]) & 255] ^ (c >>> 8);
    return ~c >>> 0;
};
const pipe = async (data, stream) =>
    new Uint8Array(await new Response(new Blob([data]).stream().pipeThrough(stream)).arrayBuffer());

export const zip = async files => {
    const parts = [], central = [];
    let offset = 0;
    for (const [name, data] of files) {
        const nm = new TextEncoder().encode(name);
        const deflate = /\.(json|svg|wav)$/.test(name);
        const body = deflate ? await pipe(data, new CompressionStream('deflate-raw')) : data;
        const h = new DataView(new ArrayBuffer(46));
        h.setUint32(0, 0x02014b50, true); h.setUint16(4, 20, true); h.setUint16(6, 20, true);
        h.setUint16(8, 0x800, true); h.setUint16(10, deflate ? 8 : 0, true); h.setUint16(14, 0x21, true);
        h.setUint32(16, crc32(data), true); h.setUint32(20, body.length, true); h.setUint32(24, data.length, true);
        h.setUint16(28, nm.length, true); h.setUint32(42, offset, true);
        const l = new DataView(new ArrayBuffer(30));
        l.setUint32(0, 0x04034b50, true);
        new Uint8Array(l.buffer, 4).set(new Uint8Array(h.buffer, 6, 26));
        parts.push(new Uint8Array(l.buffer), nm, body);
        central.push(new Uint8Array(h.buffer), nm);
        offset += 30 + nm.length + body.length;
    }
    const size = central.reduce((a, b) => a + b.length, 0);
    const e = new DataView(new ArrayBuffer(22));
    e.setUint32(0, 0x06054b50, true); e.setUint16(8, files.size, true); e.setUint16(10, files.size, true);
    e.setUint32(12, size, true); e.setUint32(16, offset, true);
    const all = [...parts, ...central, new Uint8Array(e.buffer)];
    const out = new Uint8Array(all.reduce((a, b) => a + b.length, 0));
    let p = 0;
    for (const a of all) { out.set(a, p); p += a.length; }
    return out;
};

export const unzip = async data => {
    const v = new DataView(data.buffer, data.byteOffset, data.byteLength);
    let e = data.length - 22;
    while (e >= 0 && v.getUint32(e, true) !== 0x06054b50) e--;
    if (e < 0) throw new Error('ZIPではありません');
    const files = new Map(), jobs = [];
    let p = v.getUint32(e + 16, true);
    for (let n = v.getUint16(e + 10, true); n > 0; n--) {
        const method = v.getUint16(p + 10, true), size = v.getUint32(p + 20, true);
        const nl = v.getUint16(p + 28, true), xl = v.getUint16(p + 30, true), cl = v.getUint16(p + 32, true);
        const o = v.getUint32(p + 42, true);
        const name = new TextDecoder().decode(data.subarray(p + 46, p + 46 + nl)).split('/').pop();
        const start = o + 30 + v.getUint16(o + 26, true) + v.getUint16(o + 28, true);
        const body = data.subarray(start, start + size);
        jobs.push((async () => { files.set(name, method === 8 ? await pipe(body, new DecompressionStream('deflate-raw')) : body.slice()); })());
        p += 46 + nl + xl + cl;
    }
    await Promise.all(jobs);
    return files;
};
