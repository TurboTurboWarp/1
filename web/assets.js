// 画像・音声の読み込み
let svgLib, svgFrom;
/** SVGの正規化ライブラリの取得方法を決める。from: () => {loadSvgString, serializeSvgToString, loadFonts?} (Promise でもよい) */
export const useSvg = from => { svgFrom = from; svgLib = null; };
/** SVGの正規化 (寸法の決定・フォント埋め込み) は TurboWarp と同じ scratch-svg-renderer を使う */
const parseSvg = async text => {
    svgLib ||= svgFrom();
    const {loadSvgString, serializeSvgToString, loadFonts} = await svgLib;
    // Scratch のフォントは、読み込みを済ませておかないと絵に埋め込まれない
    if (loadFonts && text.includes('font-family')) await loadFonts();
    const tag = loadSvgString(text);
    return {vb: tag.viewBox.baseVal, text: serializeSvgToString(tag, {})};
};
const image = src => new Promise((ok, ng) => { const i = new Image(); i.onload = () => ok(i); i.onerror = () => ng(new Error('画像を読めません')); i.src = src; });

/** @returns {{img, w, h, cx, cy, svg, max, mips}} */
export const loadCostume = async (data, info) => {
    const empty = {img: null, w: 0, h: 0, cx: 0, cy: 0, svg: false, max: 1, mips: {}};
    if (!data) return empty;
    if (info.file.endsWith('.svg')) {
        const {vb, text} = await parseSvg(new TextDecoder().decode(data));
        const {x, y, width: w, height: h} = vb;
        if (!w || !h) return empty;
        const img = await image(`data:image/svg+xml;utf8,${encodeURIComponent(text)}`);
        let max = 1;
        for (let s = 2; Math.ceil(Math.max(w, h)) * s <= 2048; s *= 2) max = s;
        return {img, w, h, cx: info.x === null ? w / 2 : info.x - x, cy: info.y === null ? h / 2 : info.y - y, svg: true, max, mips: {}};
    }
    let img = await createImageBitmap(new Blob([data]));
    let k = 2; // 画素/単位
    if (info.res === 1) {
        // 解像度1の画像は最近傍で2倍にする
        const c = new OffscreenCanvas(img.width * 2, img.height * 2).getContext('2d');
        c.imageSmoothingEnabled = false;
        c.drawImage(img, 0, 0, img.width * 2, img.height * 2);
        img = c.canvas.transferToImageBitmap();
    }
    const r = info.res === 1 ? 1 : 2;
    return {img, w: img.width / k, h: img.height / k, cx: info.x === null ? img.width / 4 : info.x / r, cy: info.y === null ? img.height / 4 : info.y / r, svg: false, max: 1, mips: {}};
};

const STEP = [7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767];
const INDEX = [-1, -1, -1, -1, 2, 4, 6, 8];
/** Scratch が使う IMA ADPCM の wav */
const adpcm = (ctx, d) => {
    const v = new DataView(d.buffer, d.byteOffset, d.byteLength);
    let p = 12, rate = 22050, block = 0, at = -1, size = 0;
    while (p + 8 <= d.length) {
        const id = String.fromCharCode(...d.subarray(p, p + 4)), n = v.getUint32(p + 4, true);
        if (id === 'fmt ') { if (v.getUint16(p + 8, true) !== 17) return null; rate = v.getUint32(p + 12, true); block = v.getUint16(p + 20, true); }
        if (id === 'data') { at = p + 8; size = Math.min(n, d.length - at); }
        p += 8 + n + (n & 1);
    }
    if (at < 0 || !block) return null;
    const out = [];
    for (let b = at; b + 4 <= at + size; b += block) {
        let s = v.getInt16(b, true), i = Math.min(d[b + 2], 88);
        out.push(s / 32768);
        for (let q = b + 4; q < Math.min(b + block, at + size); q++) {
            for (const n of [d[q] & 15, d[q] >> 4]) {
                const st = STEP[i];
                let x = st >> 3;
                if (n & 4) x += st; if (n & 2) x += st >> 1; if (n & 1) x += st >> 2;
                s = Math.max(-32768, Math.min(32767, n & 8 ? s - x : s + x));
                i = Math.max(0, Math.min(88, i + INDEX[n & 7]));
                out.push(s / 32768);
            }
        }
    }
    const buf = ctx.createBuffer(1, Math.max(1, out.length), rate);
    buf.copyToChannel(Float32Array.from(out), 0);
    return buf;
};
export const loadSound = async (ctx, data) => {
    if (!data) return null;
    try { return adpcm(ctx, data) || await ctx.decodeAudioData(data.slice().buffer); } catch { return null; }
};
