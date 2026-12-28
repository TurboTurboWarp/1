// WebGL2 レンダラ。描画リストとペン頂点は wasm の線形メモリから直接読む。
// 精度指定 (mediump) と式の形は scratch-render に合わせる。変えると画素値が±1ずれ、色の当たり判定が変わり得る
import {wrap} from './wrap.js';

const FONT = '14px Helvetica, sans-serif';
const penVs = `#version 300 es
precision mediump float;
layout(location=0) in vec2 p; layout(location=1) in highp vec4 rgb; layout(location=2) in vec2 tl0; layout(location=3) in vec4 pts0; layout(location=4) in highp float a;
uniform highp vec2 stage; uniform float k, up, edge;
flat out vec4 vc; out float th; out float len; out vec2 uv;
void main() {
  vec2 tl = vec2(tl0.x, tl0.y > 0.0 ? tl0.y : length(pts0.zw)) * k; vec4 pts = pts0 * vec4(k, -k, k, -k);
  vec2 q = p;
  float r = (tl.x * 0.5) + edge;
  uv.x = mix(0.0, tl.y + (r * 2.0), p.x) - r;
  uv.y = ((p.y - 0.5) * r) + 0.5;
  q.x *= tl.y + (2.0 * r);
  q.y *= 2.0 * r;
  q -= r;
  vec2 d = pts.zw;
  d.x = (abs(d.x) < 1e-3 && abs(d.y) < 1e-3) ? 1e-3 : d.x;
  vec2 n = d / max(tl.y, 1e-3);
  q = mat2(n.x, n.y, -n.y, n.x) * q;
  q += pts.xy;
  q *= 2.0 / stage;
  // 完全に透明な線は描かない
  gl_Position = a == 0.0 ? vec4(2, 2, 2, 1) : vec4(q.x, q.y * up, 0, 1);
  // rgb.a: CPU で求めた正しい値との最下位ビットのずれ (src/rt.rs の ink_fix)
  highp ivec3 fix = (ivec3(rgb.a * 255.0 + 0.5) / ivec3(1, 6, 36)) % 6;
  highp vec3 c = rgb.rgb * a;
  vc = vec4(intBitsToFloat(floatBitsToInt(c) + fix - ivec3(greaterThan(fix, ivec3(2))) * 6), a); th = tl.x; len = tl.y;
}`;
const PEN_FS = `#version 300 es
precision mediump float;
flat in vec4 vc; in vec2 uv; in float th; in float len; out vec4 o;
void main() {
  float d = ((uv.x - clamp(uv.x, 0.0, len)) * 0.5) + 0.5;
  float line = distance(vec2(0.5), vec2(d, uv.y)) * 2.0;
  line -= ((th - 1.0) * 0.5);
  o = vc * clamp(1.0 - line, 0.0, 1.0);
}`;
// ペン画面より細かい画面 (1画素が zoom×zoom 画素) に直に描くとき。ペン画面の画素の中心で計算し、ペン画面を拡大したのと同じ絵にする
const BLOCK_VS = penVs.replace('out vec2 uv;', 'vec2 uv; flat out highp vec4 at;').replace('  q *= 2.0 / stage;', '  at = vec4(pts.xy, n);\n  q *= 2.0 / stage;');
const BLOCK_FS = `#version 300 es
precision highp float;
flat in mediump vec4 vc; in mediump float th; in mediump float len; flat in vec4 at; uniform vec2 stage; uniform float zoom; out vec4 o;
void main() {
  vec2 p = (floor(gl_FragCoord.xy / zoom) + 0.5 - stage * 0.5) * vec2(1, -1) - at.xy, q = vec2(dot(at.zw, p), dot(vec2(-at.w, at.z), p));
  o = vc * clamp((th + 1.0) * 0.5 - length(vec2(q.x - clamp(q.x, 0.0, len), q.y)), 0.0, 1.0);
}`;
// 2枚の絵で値が違う画素だけを塗る
const ALL_VS = `#version 300 es
void main() { gl_Position = vec4(vec2(gl_VertexID & 1, gl_VertexID >> 1) * 4.0 - 1.0, 0, 1); }`;
const DIFF_FS = `#version 300 es
precision highp float;
uniform highp sampler2D s, pen; out vec4 o;
void main() { ivec2 p = ivec2(gl_FragCoord.xy); if (texelFetch(s, p, 0) == texelFetch(pen, p, 0)) discard; o = vec4(1); }`;
// 不透明でない画素だけを塗る
const CLEAR_FS = `#version 300 es
precision highp float;
uniform highp sampler2D s; out vec4 o;
void main() { if (texelFetch(s, ivec2(gl_FragCoord.xy), 0).a == 1.0) discard; o = vec4(1); }`;
// 絵を CELLS×CELLS のマスに分け、中身 (透明でない画素) があるマスを塗る。補間で隣の画素も混ざるので、1画素広く調べる
const CELLS = 32;
const INK_FS = `#version 300 es
precision highp float;
uniform highp sampler2D s; uniform int x0; out vec4 o;
void main() {
  ivec2 size = textureSize(s, 0), c = ivec2(gl_FragCoord.xy) - ivec2(x0, 0);
  ivec2 a = max(c * size / ${CELLS} - 1, 0), b = min(((c + 1) * size + ${CELLS - 1}) / ${CELLS} + 1, size);
  o = vec4(0);
  // 4画素の角を読むと、4画素の平均になる
  for (int y = a.y; y < b.y; y += 2) for (int x = a.x; x < b.x; x += 2) if (textureLod(s, vec2(x + 1, y + 1) / vec2(size), 0.0).a > 0.0) { o = vec4(1); return; }
}`;
// 行列の掛け順・頂点の並びは scratch-render と同じ (テクセル境界での丸めまで揃える)
const VS = `#version 300 es
precision mediump float;
layout(location=0) in vec2 p; layout(location=1) in vec2 tc; uniform mat4 proj; uniform mat4 model; out vec2 uv;
void main() { gl_Position = proj * model * vec4(p, 0, 1); uv = tc; }`;
const ortho = (l, r, b, t) => new Float32Array([2 / (r - l), 0, 0, 0, 0, 2 / (t - b), 0, 0, 0, 0, -1, 0, (l + r) / (l - r), (b + t) / (b - t), 0, 1]);
const FS = `#version 300 es
precision mediump float;
in vec2 uv; out vec4 o; uniform sampler2D s; uniform int bits; uniform float e[7]; uniform vec2 size;
vec3 hsv(vec3 c) {
  vec4 a = c.b > c.g ? vec4(c.bg, -1.0, 2.0 / 3.0) : vec4(c.gb, 0.0, -1.0 / 3.0);
  vec4 b = c.r > a.x ? vec4(c.r, a.yzx) : vec4(a.xyw, c.r);
  float C = b.x - min(b.y, b.w);
  return vec3(abs(b.z + (b.w - b.y) / (6.0 * C + 1e-3)), C / (b.x + 1e-3), b.x);
}
vec3 rgb(vec3 c) {
  vec3 h = clamp(vec3(abs(c.x * 6.0 - 3.0) - 1.0, 2.0 - abs(c.x * 6.0 - 2.0), 2.0 - abs(c.x * 6.0 - 4.0)), 0.0, 1.0);
  float k = c.z * c.y; return h * k + c.z - k;
}
void main() {
  vec2 c = uv;
  if ((bits & 16) != 0) c = fract(e[4] * c);
  if ((bits & 8) != 0) { vec2 z = size / e[3]; c = (floor(c * z) + 0.5) / z; }
  if ((bits & 4) != 0) {
    vec2 d = c - 0.5; float w = max(1.0 - length(d) / 0.5, 0.0), a = e[2] * w * w;
    c = mat2(cos(a), -sin(a), sin(a), cos(a)) * d + 0.5;
  }
  if ((bits & 2) != 0) { vec2 v = (c - 0.5) / 0.5; float l = length(v); c = 0.5 + pow(min(l, 1.0), e[1]) * max(1.0, l) * (v / l) * 0.5; }
  o = texture(s, c);
  if ((bits & 33) != 0) {
    o.rgb = clamp(o.rgb / (o.a + 1e-3), 0.0, 1.0);
    if ((bits & 1) != 0) {
      vec3 h = hsv(o.rgb);
      if (h.z < 0.055) h = vec3(0.0, 1.0, 0.055); else if (h.y < 0.09) h = vec3(0.0, 0.09, h.z);
      h.x = mod(h.x + e[0], 1.0); if (h.x < 0.0) h.x += 1.0;
      o.rgb = rgb(h);
    }
    if ((bits & 32) != 0) o.rgb = clamp(o.rgb + e[5], 0.0, 1.0);
    o.rgb *= o.a + 1e-3;
  }
  if ((bits & 64) != 0) o *= e[6];
}`;

// 絵が多いときは、まとめて1回で描く。1件ごとの uniform を頂点属性に移し、テクスチャは複数のユニットに貼ったままにして番号で選ぶ。
// テクスチャを選ぶ分だけ画素あたりの手間が増えるので、少ないときや大きい絵は1件ずつ描く
/** これ以下なら1件ずつ描く */
const FEW = 20;
/** 1件の平均がこの画素数を超えても、1件ずつ描く */
const LARGE = 20000;
/** まとめて描くものの種類: 使う効果の集まり。1件ごとに使う効果が違うなら MIXED も足す */
const MIXED = 128, ALL = 255;
/** 効果の値の受け渡し。画素ごとに受け取る値と分岐が多いほど遅い (ALL は、決まった効果だけのときの約3倍かかる) ので、使うものだけにする */
const pass = (fx, dir) => [0, 1, 2, 3, 4, 5, 6].map(i => (fx >> i & 1 ? `flat ${dir} float e${i};` : dir === 'in' ? `const float e${i} = 0.0;` : '')).join(' ')
    + (fx & MIXED ? ` flat ${dir} int kind;` : '') + (fx & 8 ? ` flat ${dir} vec2 size;` : '');
/** n: 選べるテクスチャの数 */
const MANY_FS = (n, fx) => FS.replace(/\be\[(\d)\]/g, 'e$1')
    .replace('uniform sampler2D s; uniform int bits; uniform float e7; uniform vec2 size;', `uniform sampler2D s[${n}]; flat in int slot; ${pass(fx, 'in')} ${fx & 8 ? '' : 'const vec2 size = vec2(1);'}
vec4 pick(vec2 c) { switch (slot) { ${Array.from({length: n}, (_, i) => `${i === n - 1 ? 'default' : `case ${i}`}: return textureLod(s[${i}], c, 0.0);`).join(' ')} } }`)
    .replace('texture(s, c)', 'pick(c)').replace('void main() {', `void main() {\n  ${fx & MIXED ? 'int bits = kind &' : 'const int bits ='} ${fx & 127};`);
const MANY_VS = (fx, inputs, uniforms, body) => `#version 300 es
precision mediump float;
layout(location=0) in vec2 p; layout(location=1) in vec2 tc;
layout(location=2) in vec4 head; layout(location=3) in vec4 m; layout(location=4) in vec2 at;${fx ? ' layout(location=5) in vec4 ea; layout(location=6) in vec3 eb; layout(location=7) in vec2 sz;' : ''} ${inputs}
${uniforms}
out vec2 uv; flat out int slot; ${pass(fx, 'out')}
void main() {
  uv = tc; slot = int(head.x);
  ${['ea.x', 'ea.y', 'ea.z', 'ea.w', 'eb.x', 'eb.y', 'eb.z'].map((v, i) => (fx >> i & 1 ? `e${i} = ${v};` : '')).join(' ')} ${fx & MIXED ? 'kind = int(head.z);' : ''} ${fx & 8 ? 'size = sz;' : ''}
  // 絵の無いもの
  if (head.x < 0.0) { gl_Position = vec4(2, 2, 2, 1); return; }
  mat4 model = mat4(m.x, m.y, 0, 0, m.z, m.w, 0, 0, 0, 0, 1, 0, at, 0, 1);
${body}
}`;
const SCREEN_VS = fx => MANY_VS(fx, '', 'uniform mat4 proj;', '  gl_Position = proj * model * vec4(p, 0, 1);');
// 端で切れる絵の補間が GPU の丸めで ±1 階調ずれることがあるので、色を判定に使う作品 (exact) では scratch-render と同じく1件ずつ描く。
// まとめるときも、1件ずつ使う小さな viewport での計算を同じ順序で行ってからペン画面の座標へ移す
const STAMP_VS = (W, H) => fx => MANY_VS(fx, 'layout(location=8) in vec4 box;', 'uniform float k, up; uniform vec2 size0;', `
  float l = box.x, r = box.y, b = box.z, t = box.w;
  vec4 px = vec4(floor(l * k), ceil(r * k), floor(b * k), ceil(t * k));
  if (k > 0.0) { l = px.x / k; r = px.y / k; b = px.z / k; t = px.w / k; }
  mat4 proj = mat4(2.0 / (r - l), 0, 0, 0, 0, 2.0 / (b - t), 0, 0, 0, 0, -1, 0, (l + r) / (l - r), (t + b) / (t - b), 0, 1);
  vec4 q = proj * model * vec4(p, 0, 1);
  gl_Position = vec4((q.x * (r - l) + (l + r)) / ${W}.0, (q.y * (t - b) - (t + b)) / ${H}.0, 0, 1);
  // 高品質ペン: 画素に揃えた範囲に描く
  if (k > 0.0) {
    vec2 at = trunc(size0 / 2.0 + vec2(px.x, -px.w));
    gl_Position = vec4((at + (q.xy + 1.0) / 2.0 * vec2(px.y - px.x, px.w - px.z)) / floor(size0 + 0.5) * 2.0 - 1.0, 0, 1);
  }
  gl_Position.y *= up;`);
/** まとめて描くときに使うユニット: 0 は常にペン画面、絵は1〜15。作るときと1件ずつ描くときは SPARE */
const UNITS = 16, SPARE = 31;
const ITEM = 20, STAMP = 24;
/** 絵のテクスチャに使ってよい量 (バイト)。端末のメモリの 1/16 で、多くても 1GB。8GB の端末と、分からないときは 512MB */
const ROOM = Math.min(globalThis.navigator?.deviceMemory || 8, 16) * 2 ** 26;
/** しばらく使っていないとみなすまでの、描画の回数 */
const IDLE = 60;
/** 絵をこの画素数より大きく描くときに、中身のあるマスだけを塗る */
const BROAD = 50000;
/** 1度に調べる絵の数 */
const LOOK = 16;
/** 不透明度が THIN より低いものが DEEP 枚より多く重なるなら、直には描かない。丸めの誤差が溜まって、ペン画面を通した絵と色がずれる */
const THIN = .25, DEEP = 8;
/** 溜める上限。描き足すときの命令の数と、手間を画素の数に直したもの (描き足すとき, 全消しから始まるとき) */
const PILE = 8, PILED = 400000, FRESH = 600000;
/** 続いて来た線を1つの命令にまとめる上限 */
const FLOCK = 1024;
/** GPU がこれより遅れているなら、ステップも待つ (ms) */
const STUCK = 100;
const CLEAR = new Float32Array(4), WHITE = new Float32Array([1, 1, 1, 1]);

/** マスの頂点の番号を組み立てる所 */
const INDEX = new Uint16Array(CELLS * CELLS * 6);

export class Renderer {
    constructor (canvas, W = 480, H = 360) {
        this.canvas = canvas; this.W = W; this.H = H;
        const gl = this.gl = canvas.getContext('webgl2', {alpha: false, antialias: false, depth: false, powerPreference: 'high-performance'});
        if (!gl) throw new Error('WebGL2 が使えません');
        // flat の値は、図形のどの頂点から取っても同じ。Metal や Direct3D の決まり (最初の頂点) に合わせないと、描くたびに頂点の順番を直す処理が入り、1回 6µs ほど余計にかかる
        const first = gl.getExtension('WEBGL_provoking_vertex');
        if (first) first.provokingVertexWEBGL(first.FIRST_VERTEX_CONVENTION_WEBGL);
        this.samplers = [gl.LINEAR, gl.NEAREST].map(f => {
            const s = gl.createSampler();
            gl.samplerParameteri(s, gl.TEXTURE_MIN_FILTER, f); gl.samplerParameteri(s, gl.TEXTURE_MAG_FILTER, f);
            gl.samplerParameteri(s, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE); gl.samplerParameteri(s, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
            return s;
        });
        // 初めて使うときに止まらないよう全部を先に頼んでおき、出来上がりは使うときに確かめる
        const pen = (vs, fs) => this.link(vs, fs, (at, s) => { for (const n of ['stage', 'k', 'up', 'edge', 'zoom']) s[n] = at(n); });
        this.pen0 = pen(penVs, PEN_FS); this.blocks = pen(BLOCK_VS, BLOCK_FS);
        // 1件ずつ描くもの。効果の組み合わせごとに専用のものを使う。よく使う効果なし (0) と幽霊だけ (64) 以外は、出てきてから作る
        this.one = bits => this.link(VS, bits === null ? FS : FS.replace('uniform int bits;', `const int bits = ${bits};`), (at, s) => {
            for (const n of ['proj', 'model', 'bits', 'e', 'size']) s[n] = at(n);
            gl.uniform1i(at('s'), SPARE);
        });
        this.any = this.one(null); this.ones = Array(128).fill(null); this.ones[0] = this.one(0); this.ones[64] = this.one(64);
        this.parallel = gl.getExtension('KHR_parallel_shader_compile');
        // まとめて描くもの。効果の種類ごと
        const many = (vs, first) => {
            const list = Array(256).fill(null);
            list.make = fx => (list[fx] = this.link(vs(fx), MANY_FS(UNITS - first, fx), (at, s) => {
                s.k = at('k'); s.up = at('up'); s.size0 = at('size0');
                gl.uniform1iv(at('s'), Int32Array.from({length: UNITS - first}, (_, i) => i + first));
                gl.uniformMatrix4fv(at('proj'), false, this.proj);
            }));
            list.make(0); list.make(ALL);
            return list;
        };
        this.screens = many(SCREEN_VS, 0);
        this.stampers = many(STAMP_VS(W, H), 1);

        const buffer = data => { const b = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, b); if (data) gl.bufferData(gl.ARRAY_BUFFER, new Float32Array(data), gl.STATIC_DRAW); return b; };
        /** [番号, 個数, 位置] の属性を今のバッファから読む。each: 1件ごとに進める */
        const attribs = (list, stride, each) => list.forEach(([l, n, o]) => { gl.enableVertexAttribArray(l); gl.vertexAttribPointer(l, n, gl.FLOAT, false, stride * 4, o * 4); if (each) gl.vertexAttribDivisor(l, 1); });
        const vao = () => { const v = gl.createVertexArray(); gl.bindVertexArray(v); return v; };
        const quad = [[0, 2, 0], [1, 2, 2]], item = [[2, 4, 0], [3, 4, 4], [4, 2, 8], [5, 4, 10], [6, 3, 14], [7, 2, 17]];
        this.quadVao = vao();
        const corners = buffer([-.5, -.5, 1, 0, .5, -.5, 0, 0, -.5, .5, 1, 1, -.5, .5, 1, 1, .5, -.5, 0, 0, .5, .5, 0, 1]);
        attribs(quad, 4);
        // 線・スタンプの置き場。番号は、溜めている命令の中で何番目か
        const strip = buffer([0, 0, 1, 0, 0, 1, 1, 1]);
        const spot = make => { const l = []; return i => (l[i] ||= make()); };
        this.lineSpot = spot(() => {
            const v = vao();
            gl.bindBuffer(gl.ARRAY_BUFFER, strip); attribs([[0, 2, 0]], 2);
            const b = buffer();
            attribs([[3, 4, 0], [2, 2, 4], [4, 1, 7]], 8, true);
            gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 4, gl.UNSIGNED_BYTE, true, 32, 24); gl.vertexAttribDivisor(1, 1);
            return {vao: v, buffer: b};
        });
        this.lineSpot(0);
        this.itemVao = vao();
        gl.bindBuffer(gl.ARRAY_BUFFER, corners); attribs(quad, 4);
        this.items = buffer();
        attribs(item, ITEM, true);
        this.stampSpot = spot(() => {
            const v = vao();
            gl.bindBuffer(gl.ARRAY_BUFFER, corners); attribs(quad, 4);
            const b = buffer();
            attribs([...item, [8, 4, 20]], STAMP, true);
            return {vao: v, buffer: b};
        });
        this.stampSpot(0);

        // 絵を格子に分けた頂点。番号で選んで使う
        const grid = new Float32Array((CELLS + 1) ** 2 * 4);
        for (let y = 0, i = 0; y <= CELLS; y++) for (let x = 0; x <= CELLS; x++, i += 4) grid.set([.5 - x / CELLS, y / CELLS - .5, x / CELLS, y / CELLS], i);
        this.gridVao = vao(); buffer(grid); attribs(quad, 4);
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, this.warped = gl.createBuffer());
        gl.bindVertexArray(null);
        // 中身を調べてほしい絵 / 調べている途中の絵
        this.asks = []; this.look = null; this.reach = [];

        this.model = new Float32Array(16); this.model[10] = this.model[15] = 1;
        this.proj = ortho(-W / 2, W / 2, -H / 2, H / 2);
        // スタンプ1件ごとの proj と番号 (0 は this.proj)
        this.proj1 = ortho(-1, 1, -1, 1); this.serial = 0;
        // SPARE に貼ってあるテクスチャと補間
        this.spare = null; this.spareNear = -1;
        // ユニットごとの、貼ってあるテクスチャ・補間・最後に使った描画の番号
        this.units = Array(UNITS).fill(null); this.nears = Array(UNITS).fill(-1); this.used = Array(UNITS).fill(0); this.batch = 1;
        // 前回描いた内容。種類は kinds に置き、種類の欄にはユニットの番号が入る
        this.last = new Float32Array(ITEM * 32); this.kinds = new Uint8Array(32); this.count = 0; this.size = [0, 0];
        this.stale = this.penStale = true;
        gl.enable(gl.BLEND);
        gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
        this.onPen = false;
        // defer: ペン画面は queue を描いたものになるはずだが、まだ描いていない
        // steady: 「全消しから描き直して画面に出す」が続いた回数 / begun: 前に画面に出した後で全消しした
        this.queue = []; this.defer = this.begun = this.blank = false; this.steady = this.piled = 0;
        // 薄いものの数・面積の合計・囲む四角
        this.thin = new Float64Array(6);
        // rough: この回までは直に描かない
        this.rough = -1;
        this.setPen(0);
        // 絵のテクスチャの一覧と合計の大きさ / draw を呼ばれた回数 / 次に古いものを捨ててよい回
        this.live = []; this.held = 0; this.clock = 0; this.trimAt = 0; this.room = ROOM;
        // GPU がまだ描き終えていない画面: [印, 頼んだ時刻]
        this.marks = [];
        this.skins = [];
        this.exact = false;
        this.bubbles = new Map();
        // 輪郭のアンチエイリアスまで TurboWarp と揃えるため、描画用と読み出し用を分ける
        this.scratch = document.createElement('canvas').getContext('2d');
        // 何度も読み戻すと Chrome は CPU で描く canvas に替え、SVG の縁の画素が TurboWarp とずれる。false と明示すれば替えない
        this.reader = document.createElement('canvas').getContext('2d', {willReadFrequently: false});
        // 写すだけの絵は、GPU を通さずに読む
        this.copier = document.createElement('canvas').getContext('2d', {willReadFrequently: true});
        this.penClear();
    }
    /**
     * 色を判定に使う作品か (描画の結果で動きが変わる)。
     * 線を囲む四角は scratch-render だと線の縁より 0.9 画素ほど広い。縁までに縮めると、補間の丸めで ±1〜2 階調ずれることがある
     */
    get exact () { return this._exact; }
    set exact (on) { this._exact = on; this.edge = on ? Math.SQRT2 : .5625; }
    get skins () { return this._skins; }
    set skins (s) {
        if (this.queue.length) this.paint();
        this._skins = s; this.stale = true;
        // 番号ごとの、最後に使った大きさとテクスチャ
        this.slots = [];
        // 使わなくなった絵のテクスチャは、渡す側が消す
        const now = new Set(s);
        this.live = this.live.filter(t => now.has(t.skin) && (t.level < 0 ? t.skin.tex : t.skin.mips[t.level]) === t || (t.skin = null));
        this.held = this.live.reduce((n, t) => n + t.w * t.h * 4, 0);
    }
    /** 次の draw は、変化が無くても描く。描いた直後の canvas を読むときや、canvas の大きさを代入したときに呼ぶ */
    invalidate () { this.stale = true; }
    /** init(名前から uniform の場所を得る関数, 戻り値): 初めて使うときに呼ぶ */
    link (vs, fs, init) {
        const gl = this.gl, p = gl.createProgram();
        for (const [t, s] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]]) {
            const x = gl.createShader(t); gl.shaderSource(x, s); gl.compileShader(x); gl.attachShader(p, x);
        }
        gl.linkProgram(p);
        // now: 最後に渡した行列かペン画面の版
        return {p, init, now: null, wait: 0};
    }
    /** まとめて描くものを選ぶ。専用のものが出来るまでは、何にでも使えるもので描く */
    choose (list, fx) {
        const s = list[fx];
        if (s && !s.wait) return s;
        if (!s) list.make(fx).wait = 30;
        else if (!--s.wait && this.parallel && !this.gl.getProgramParameter(s.p, this.parallel.COMPLETION_STATUS_KHR)) s.wait = 30;
        return list[ALL];
    }
    use (s) {
        const {gl} = this, {p, init} = s;
        if (init && !gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) || gl.getAttachedShaders(p).map(x => gl.getShaderInfoLog(x)).join());
        gl.useProgram(p);
        if (init) { s.init = null; init(n => gl.getUniformLocation(p, n), s); }
        return s;
    }
    texture (src, w, h) {
        const gl = this.gl, t = gl.createTexture();
        t.w = src ? src.width : w; t.h = src ? src.height : h;
        gl.activeTexture(gl.TEXTURE0 + SPARE);
        gl.bindTexture(gl.TEXTURE_2D, this.spare = t);
        gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, true);
        if (src) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, src);
        else gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
        gl.pixelStorei(gl.UNPACK_PREMULTIPLY_ALPHA_WEBGL, false);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
        gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
        return t;
    }

    // --- スキン: {img, w, h, svg, max, mips} ---

    /** SVGを scale 倍で描いた canvas */
    raster (skin, scale) {
        const c = this.scratch;
        c.canvas.width = skin.w * scale; c.canvas.height = skin.h * scale;
        if (!c.canvas.width || !c.canvas.height) return null;
        c.setTransform(scale, 0, 0, scale, 0, 0);
        c.drawImage(skin.img, 0, 0);
        return c.canvas;
    }
    /** id 番の絵を scale で描くときのテクスチャ。絵が無ければ null */
    skinTexture (id, scale) {
        // 同じフレームで同じ大きさ
        const q = this.slots[id];
        return q !== undefined && q.at === this.clock && q.scale === scale ? q.now : this.pick(id, scale);
    }
    pick (id, scale) {
        const skin = this._skins[id];
        if (!skin?.img) return null;
        let q = this.slots[id];
        // skin はあとから入ることも、入れ替わることもある
        if (q?.skin !== skin) q = this.slots[id] = {skin, scale: -1, now: null, at: -1};
        if (q.scale !== scale) {
            q.scale = scale;
            if (!skin.svg) q.now = skin.tex || (skin.tex = this.hold(skin, -1, this.texture(skin.img)));
            else {
                const level = Math.max(Math.ceil(Math.log2(Math.min(scale / 100, skin.max))) + 8, 0);
                if (!(level in skin.mips)) {
                    const c = this.raster(skin, 2 ** (level - 8));
                    skin.mips[level] = c && this.hold(skin, level, this.texture(c));
                }
                q.now = skin.mips[level];
            }
        }
        q.at = this.clock;
        if (q.now) q.now.used = this.clock;
        return q.now;
    }
    /**
     * 絵のテクスチャを数え、多すぎるなら長く使っていないものから捨てる。要るときにまた作る。
     * SVG を大きさごとに残しておくと数GBになる作品があり、メモリの少ない端末ではスワップで止まる
     */
    hold (skin, level, t) {
        t.skin = skin; t.level = level; t.used = this.clock;
        this.live.push(t);
        this.held += t.w * t.h * 4;
        if (this.held > this.room && this.clock >= this.trimAt) this.trim();
        return t;
    }
    trim () {
        const gl = this.gl;
        this.trimAt = this.clock + 10;
        // 溜めている命令で使うものは残す
        for (const c of this.queue) for (const t of c.tex || c.binds?.map(b => b[1]) || []) if (t) t.used = this.clock;
        const old = this.live.filter(t => t.used < this.clock - IDLE).sort((a, b) => a.used - b.used);
        for (const t of old) {
            if (this.held <= this.room * .75) break;
            const {skin} = t;
            if (t.level < 0) skin.tex = undefined; else delete skin.mips[t.level];
            for (const q of this.slots) if (q?.now === t) { q.now = null; q.scale = q.at = -1; }
            if (this.units[t.unit] === t) this.units[t.unit] = null;
            if (this.spare === t) this.spare = null;
            if (t.query) gl.deleteQuery(t.query);
            if (t.ink) gl.deleteBuffer(t.ink.buffer);
            gl.deleteTexture(t);
            this.held -= t.w * t.h * 4;
            t.skin = null;
        }
        this.live = this.live.filter(t => t.skin);
    }
    /**
     * 絵が揃ったら呼ぶ。初めて描くときに止まらないよう、ビットマップの転送とシェーダーの用意を済ませておく。
     * SVG は使う大きさが決まってから描く。シェーダーの用意 (約30ms) は初めの1回だけなので、絵を替えるたびに呼んでよい
     */
    prepare () {
        this._skins.forEach((s, i) => { if (s.img && !s.svg && this.held < this.room / 2) this.skinTexture(i, 0); });
        if (this.warmed) return;
        this.warmed = true;
        // 絵の無いものを1度ずつ描く
        const gl = this.gl, none = new Float32Array(STAMP); none[0] = -1;
        gl.activeTexture(gl.TEXTURE0 + SPARE); gl.bindTexture(gl.TEXTURE_2D, this.spare = null);
        const warm = (list, vao, buf) => {
            gl.bindVertexArray(this.quadVao);
            for (const s of [this.any, this.ones[0], this.ones[64]]) { this.use(s); gl.uniformMatrix4fv(s.model, false, new Float32Array(16)); gl.drawArrays(gl.TRIANGLES, 0, 6); }
            gl.bindVertexArray(vao); gl.bindBuffer(gl.ARRAY_BUFFER, buf); gl.bufferData(gl.ARRAY_BUFFER, none, gl.STREAM_DRAW);
            for (const s of [list[0], list[ALL]]) { this.use(s); gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, 1); }
        };
        this.toPen(); warm(this.stampers, this.stampSpot(0).vao, this.stampSpot(0).buffer);
        this.toScreen(); warm(this.screens, this.itemVao, this.items);
        gl.flush();
        // 読み出し用の canvas は、初めの何回かだけ遅い
        const dot = {svg: true, w: 1, h: 1, img: this.scratch.canvas};
        for (let i = 0; i < 3; i++) for (const svg of [true, false]) this.pixels(svg ? {...dot, img: document.createElement('canvas')} : {svg, img: this.scratch.canvas}, 1);
    }
    toScreen () { const gl = this.gl; this.onPen = false; gl.bindFramebuffer(gl.FRAMEBUFFER, null); gl.viewport(0, 0, this.canvas.width, this.canvas.height); }
    /** 絵を貼ったユニットの番号 (1〜)。全部使用中なら 0 */
    unit (tex, near) {
        const {units, nears, used, batch} = this, at = tex.unit;
        if (at && units[at] === tex && nears[at] === near) { used[at] = batch; return at; }
        // 空けるのは、最後に使ったのが最も古いもの
        let free = 0, oldest = batch;
        for (let u = 1; u < UNITS; u++) if (used[u] < oldest) { oldest = used[u]; free = u; }
        if (!free) return 0;
        this.bind(free, tex, near);
        used[free] = batch;
        return free;
    }
    bind (u, tex, near) {
        const gl = this.gl;
        if (this.units[u] !== tex) { gl.activeTexture(gl.TEXTURE0 + u); gl.bindTexture(gl.TEXTURE_2D, this.units[u] = tex); }
        if (this.nears[u] !== near) gl.bindSampler(u, this.samplers[this.nears[u] = near]);
        tex.unit = u;
    }
    /** 当たり判定用のRGBA画素 */
    pixels (skin, scale) {
        if (!skin.img) return null;
        const early = skin.early?.[scale];
        if (early) { delete skin.early[scale]; return early; }
        const src = skin.svg ? this.raster(skin, scale) : skin.img;
        if (!src) return null;
        const c = skin.svg ? this.reader : this.copier;
        c.canvas.width = src.width; c.canvas.height = src.height;
        c.drawImage(src, 0, 0);
        return c.getImageData(0, 0, src.width, src.height);
    }

    /**
     * 触れたか・押されたかを調べる絵を先に読んでおく。GPU から読み戻すので、初めて触れたフレームが止まってしまう
     * @param {[number, number][]} list 絵の番号と大きさ (rt.looks())
     */
    readAhead (list, ms = 200) {
        const end = performance.now() + ms;
        for (const _ of this.outlines(list)) if (performance.now() > end) break;
    }
    /** readAhead を1枚ずつ行う。組み込む側が、手の空いた隙に少しずつ進めるときに使う */
    *outlines (list, skins = this._skins, room = 16e6) {
        for (const [id, scale] of list) {
            const s = skins[id], n = s?.img ? s.w * s.h * (s.svg ? scale * scale : 4) : 0;
            if (!n || s.early?.[scale] || n > room) continue;
            const data = this.pixels(s, scale);
            if (data) { (s.early ||= {})[scale] = data; room -= n; }
            yield;
        }
    }

    // --- ペン ---

    /**
     * ペン画面の解像度を変える。描いてあるものは引き伸ばして残す
     * @param {number} hq 高品質ペン (スタンプを画素に揃えて描く) ならステージに対する倍率。0: 普通のペン
     * @returns {boolean} 画素数が変わったか (変わったら rt.pen_resize を呼ぶ)
     */
    setPen (hq) {
        if (this.defer) this.paint();
        const gl = this.gl, k = hq || 1, w = Math.round(this.W * k), h = Math.round(this.H * k);
        const same = this.penFb && w === this.penW && h === this.penH, old = this.penFb, tex = this.penTex, [ow, oh] = [this.penW, this.penH];
        this.hq = hq; this.penK = k; this.penW = w; this.penH = h;
        this.penVersion = (this.penVersion || 0) + 1;
        if (same) return false;
        this.penTex = this.texture(null, w, h);
        this.penFb = gl.createFramebuffer();
        gl.bindFramebuffer(gl.FRAMEBUFFER, this.penFb);
        gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, this.penTex, 0);
        if (old) {
            gl.bindFramebuffer(gl.READ_FRAMEBUFFER, old);
            gl.blitFramebuffer(0, 0, ow, oh, 0, 0, w, h, gl.COLOR_BUFFER_BIT, gl.NEAREST);
            gl.deleteFramebuffer(old); gl.deleteTexture(tex);
        }
        gl.activeTexture(gl.TEXTURE0); gl.bindTexture(gl.TEXTURE_2D, this.penTex); gl.bindSampler(0, this.samplers[1]);
        this.onPen = false; this.stale = true;
        const c = this.calm;
        if (c?.tex) { gl.deleteTexture(c.tex); gl.deleteFramebuffer(c.fb); gl.deleteRenderbuffer(c.rb); gl.deleteQuery(c.query); }
        this.calm = c && {shader: c.shader, tex: null, busy: false, armed: false, next: 0};
        return true;
    }
    toPen () {
        this.penStale = true;
        if (this.defer) this.paint();
        if (this.onPen) return;
        this.onPen = true;
        const gl = this.gl;
        gl.bindFramebuffer(gl.FRAMEBUFFER, this.penFb); gl.viewport(0, 0, this.penW, this.penH);
    }
    /**
     * ペンの命令はすぐには描かず溜めておき、draw で画面に直に重ねる。描く先をペン画面と画面とで切り替えるだけで 13µs ほどかかるため。
     *   blank: 全消しから始まる (毎フレーム描き直す作品)。溜めたものだけでペン画面と同じ絵になる
     *   それ以外: ペン画面に描いてあるものの上に重ねる。数フレーム分が溜まったら、まとめてペン画面に描く
     * ペン画面そのものが要るときは paint で作る。半透明の縁が ±1 階調ずれることがあるので、色を判定に使う作品 (exact) ではやらない
     */
    penClear () {
        this.begun = true;
        this.queue.length = 0;
        this.blank = this.defer = this.steady > 3 && !this.exact && this.clock > this.rough && this.fits() > 0; this.piled = 0; this.thin.fill(0);
        if (this.defer) { this.penStale = true; return; }
        this.toPen(); this.gl.clearBufferfv(this.gl.COLOR, 0, CLEAR);
    }
    /** ペン画面の1画素が画面の何画素に当たるか。整数でなければ 0 (直には描けない) */
    fits () { const {width, height} = this.canvas, n = width / this.penW; return Number.isInteger(n) && height === this.penH * n ? n : 0; }
    /** 溜めておいた命令をペン画面に描く */
    paint () {
        this.defer = false;
        const stale = this.penStale;
        this.toPen(); this.penStale = stale;
        if (this.blank) { this.steady = 0; this.gl.clearBufferfv(this.gl.COLOR, 0, CLEAR); }
        for (const c of this.queue) this.perform(c, 1);
        this.queue.length = 0; this.thin.fill(0);
    }
    /** 描き始める。全消しせずに描き足すなら、少しだけ溜める (溜めたものは毎フレーム描くことになる)。cost: 描く手間を画素の数に直したもの */
    penStart (cost) {
        this.steady = 0;
        if (this.defer && (this.blank || this.queue.length >= PILE || this.piled + cost > PILED)) this.paint();
        if (this.defer) this.piled += cost;
        else if (cost <= PILED / 3 && this.clock > this.rough && !this.exact && !this.calm?.armed && this.fits() > 0) { this.defer = true; this.blank = false; this.piled = cost; }
        if (this.defer) this.penStale = true;
    }
    /** 溜めた命令を描く。up: 1: ペン画面へ, -1: 画面へ直に (上下が逆) */
    perform (c, up) {
        if (c.line) {
            if (c.late) { c.late = false; this.load(c.spot, c.spot.f, 0, c.n * 8); }
            this.strokes(c.spot, c.n, up);
        } else if (c.tex) this.each(c.f, 0, c.n, c.tex, up);
        else {
            // 溜めている間に、ほかの絵が貼られたかもしれない
            for (const [u, t, near] of c.binds) this.bind(u, t, near);
            this.swarm(c.program, c.spot, c.n, up);
        }
    }
    strokes (spot, n, up) {
        const gl = this.gl, zoom = up < 0 ? this.fits() : 1, s = this.use(zoom > 1 ? this.blocks : this.pen0), edge = zoom > 1 ? Math.SQRT2 : this.edge;
        if (s.now !== this.penVersion) { s.now = this.penVersion; gl.uniform2f(s.stage, this.penW, this.penH); gl.uniform1f(s.k, this.penK); }
        if (s.up0 !== up) gl.uniform1f(s.up, s.up0 = up);
        if (s.edge0 !== edge) gl.uniform1f(s.edge, s.edge0 = edge);
        if (zoom > 1) gl.uniform1f(s.zoom, zoom);
        gl.bindVertexArray(spot.vao);
        gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, n);
    }
    swarm (program, spot, n, up) {
        const gl = this.gl, s = this.use(program);
        if (s.up0 !== up) gl.uniform1f(s.up, s.up0 = up);
        if (s.now !== this.penVersion) { s.now = this.penVersion; gl.uniform1f(s.k, this.hq); gl.uniform2f(s.size0, this.W * this.penK, this.H * this.penK); }
        gl.bindVertexArray(spot.vao);
        gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, n);
    }
    load (spot, f32, at, n) { const gl = this.gl; gl.bindBuffer(gl.ARRAY_BUFFER, spot.buffer); gl.bufferData(gl.ARRAY_BUFFER, f32, gl.STREAM_DRAW, at, n); return spot; }
    penLines (f32, ptr, n) {
        if (this.defer || !this.begun && !this.exact) this.weigh(f32, ptr >>> 2, n);
        else if (!this.begun) this.penStart(Infinity);
        const q = this.queue, c = q[q.length - 1], at = ptr >>> 2;
        if (this.defer && n <= FLOCK) {
            // 描く命令を減らすため、続いて来た線は1つにまとめ、描くときに渡す
            const more = c?.line && c.n + n <= FLOCK, spot = more ? c.spot : this.lineSpot(q.length), f = spot.f ||= new Float32Array(FLOCK * 8);
            let k = more ? c.n * 8 : 0;
            for (let j = at, end = at + n * 8; j < end;) f[k++] = f32[j++];
            if (more) { c.n += n; c.late = true; } else q.push({line: true, spot, n, late: true});
            return;
        }
        const spot = this.load(this.lineSpot(q.length), f32, at, n * 8);
        if (this.defer) q.push({line: true, spot, n, late: false}); else { this.toPen(); this.strokes(spot, n, 1); }
    }
    /** これから描く線を、画面に直に描いてよいか調べる */
    weigh (f32, at, n) {
        const zoom = this.fits(), more = !this.begun, end = at + n * 8;
        // 描き足すときと、拡大して描くときは、塗る画素の数も効く。それ以外は薄い線を探すだけなので、多ければ間引く
        const area = more || zoom > 1 ? (this.penK * zoom) ** 2 : 0, skip = area ? 1 : 1 + (n >> 10);
        let cost = area ? n * (more ? 400 : 40) : 0;
        for (let j = at; j < end && cost <= FRESH; j += 8 * skip) {
            const a = f32[j + 7], w = f32[j + 4];
            if (a < THIN && a > 0) {
                const x = f32[j], y = f32[j + 1], u = f32[j + 2], v = f32[j + 3], e = w / 2;
                if (this.faint(Math.min(x, x + u) - e, Math.max(x, x + u) + e, Math.min(y, y + v) - e, Math.max(y, y + v) + e, (Math.sqrt(u * u + v * v) + w) * w * skip)) cost = Infinity;
            }
            if (area) cost += (Math.abs(f32[j + 2]) + Math.abs(f32[j + 3]) + w) * w * area;
        }
        if (more) this.penStart(cost); else if ((this.piled += cost) > FRESH) this.paint();
    }
    /** 薄いものを数える。重なりすぎているなら、しばらく直には描かない */
    faint (l, r, b, t, area) {
        const q = this.thin;
        if (!q[0]++) { q[2] = l; q[3] = r; q[4] = b; q[5] = t; }
        else { if (l < q[2]) q[2] = l; if (r > q[3]) q[3] = r; if (b < q[4]) q[4] = b; if (t > q[5]) q[5] = t; }
        q[1] += area;
        const room = (q[3] - q[2]) * (q[5] - q[4]);
        // 点のように小さいものはずれても見えない
        if (q[0] <= DEEP || room < 100 || q[1] <= DEEP * room) return false;
        this.rough = this.clock + 300;
        return true;
    }
    /** f32[i..] から STAMP 個ずつ n 件 */
    penStamps (f32, i, n) {
        let area = 0;
        for (let k = 0, j = i + 20; k < n; k++, j += STAMP) {
            const s = (f32[j + 1] - f32[j]) * (f32[j + 3] - f32[j + 2]);
            area += s;
            if (f32[j - 18] & 64 && f32[j - 4] < THIN && f32[j - 4] > 0) this.faint(f32[j], f32[j + 1], f32[j + 2], f32[j + 3], s);
        }
        area *= this.penK * this.penK;
        // 拡大して描くのは線だけ
        const never = this.clock <= this.rough || this.fits() > 1;
        if (!this.begun) this.penStart(never ? Infinity : area + n * 30000); else if (never && this.defer) this.paint();
        if (this.exact || n <= FEW || area > LARGE * n) return this.penStampsEach(f32, i, n);
        let from = 0, id = -1, scale = 0, near = 0, slot = -1, fx = f32[i + 2], binds = this.defer ? [] : null;
        const flush = to => {
            if (from === to) return;
            const program = this.choose(this.stampers, fx), spot = this.load(this.stampSpot(this.queue.length), f32, i + from * STAMP, (to - from) * STAMP), n = to - from;
            if (binds) { this.queue.push({program, spot, n, binds}); binds = []; } else { this.toPen(); this.swarm(program, spot, n, 1); }
            from = to; fx = f32[i + to * STAMP + 2]; this.batch++;
        };
        this.batch++;
        for (let k = 0, j = i; k < n; k++, j += STAMP) {
            if (f32[j + 1] !== id || f32[j + 19] !== scale || f32[j + 3] !== near) {
                id = f32[j + 1]; scale = f32[j + 19]; near = f32[j + 3];
                const tex = this.skinTexture(id, scale * this.penK);
                slot = -1;
                if (tex) {
                    slot = this.unit(tex, near);
                    if (!slot) { flush(k); slot = this.unit(tex, near); }
                    binds?.push([slot, tex, near]);
                    slot--;
                }
            }
            const bits = f32[j + 2];
            if (bits !== fx) fx |= bits | MIXED;
            // 完全に透明なものは描かない
            f32[j] = bits & 64 && f32[j + 16] === 0 ? -1 : slot;
        }
        flush(n);
        // wasm が次のフレームと比べるので、書き換えた欄を戻す
        for (let k = 0, j = i; k < n; k++, j += STAMP) f32[j] = 0;
    }
    /**
     * f[i..] の絵を1件描く。quadVao と SPARE を選んでから呼ぶ
     * @param {object} on 直前の戻り値
     * @param {number} serial proj の番号。前に描いたときと同じなら渡し直さない
     * @param {number} mesh gridVao の番号の数。0: 四角
     */
    single (on, f, i, tex, proj, serial, mesh) {
        const {gl, model: m} = this, bits = f[i + 2], near = f[i + 3];
        let s = this.ones[bits];
        if (!s) { s = this.ones[bits] = this.one(bits); s.wait = 30; }
        // 専用のものが出来るまでは、何にでも使えるもので描く
        if (s.wait) {
            if (!--s.wait && this.parallel && !gl.getProgramParameter(s.p, this.parallel.COMPLETION_STATUS_KHR)) s.wait = 30;
            s = this.any;
        }
        if (s !== on) this.use(s);
        if (s.now !== serial) { s.now = serial; gl.uniformMatrix4fv(s.proj, false, proj); }
        if (bits) {
            gl.uniform1fv(s.e, f, i + 10, 7);
            if (bits & 8) gl.uniform2f(s.size, f[i + 17], f[i + 18]);
        }
        if (s === this.any) gl.uniform1i(s.bits, bits);
        if (this.spare !== tex) gl.bindTexture(gl.TEXTURE_2D, this.spare = tex);
        if (this.spareNear !== near) gl.bindSampler(SPARE, this.samplers[this.spareNear = near]);
        m[0] = f[i + 4]; m[1] = f[i + 5]; m[4] = f[i + 6]; m[5] = f[i + 7]; m[12] = f[i + 8]; m[13] = f[i + 9];
        gl.uniformMatrix4fv(s.model, false, m);
        if (mesh) gl.drawElements(gl.TRIANGLES, mesh, gl.UNSIGNED_SHORT, 0);
        else gl.drawArrays(gl.TRIANGLES, 0, 6);
        return s;
    }
    /**
     * 中身のあるマスだけを塗るよう gridVao に番号を用意し、その数を返す。全部塗った方がよければ 0。
     * 輪や細い模様を画面いっぱいに何十枚も重ねる作品では、塗る画素のほとんどが透明で、それが描く時間の大半になる
     */
    sparse (t, f, i) {
        const bits = f[i + 2], gl = this.gl;
        // 渦巻き・ピクセル化・モザイクは、どこが塗られるかが簡単には決まらない。最近傍で読むときは、画素の境目がずれないようにする
        if (bits & 28 || f[i + 3]) return 0;
        if (!t.ink) { if (!t.asked) { t.asked = true; this.asks.push(t); } return 0; }
        const n = bits & 2 ? this.bulge(t.ink, f[i + 11]) : t.ink.n;
        if (!n) return 0;
        if (!this.onGrid) { this.onGrid = true; gl.bindVertexArray(this.gridVao); }
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, bits & 2 ? this.warped : t.ink.buffer);
        if (bits & 2) gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, INDEX, gl.STREAM_DRAW, 0, n);
        return n;
    }
    /**
     * 魚眼の効果があるときに塗るマス。中心からの距離だけが変わるので、マスの行き先は扇形になる。それを囲む四角に中身があるかを見る
     * @returns {number} INDEX に入れた番号の数。0: 全部塗る
     */
    bulge (ink, power) {
        // 行き先は強さだけで決まる。強さを約4%の幅で区切り、区切りごとに1度だけ計算する
        const step = Math.max(-128, Math.min(128, Math.floor(Math.log2(power) * 16))), to = this.reach[step + 128] ||= this.spread(step === -128 ? 0 : 2 ** (step / 16), step === 128 ? Infinity : 2 ** ((step + 1) / 16)), sum = ink.sum;
        let n = 0;
        for (let i = 0; i < to.length; i += 5) if (sum[to[i]] - sum[to[i + 1]] - sum[to[i + 2]] + sum[to[i + 3]]) {
            const a = to[i + 4], c = a + 2 * (CELLS + 1);
            INDEX[n] = a; INDEX[n + 1] = a + 2; INDEX[n + 2] = c; INDEX[n + 3] = c; INDEX[n + 4] = a + 2; INDEX[n + 5] = c + 2;
            n += 6;
        }
        return n > CELLS * CELLS / 4 * 6 * .85 ? 0 : n;
    }
    /** 魚眼の強さが low〜high のときの、マスの行き先。2×2マスごとに [行き先を囲む四角の角4つの sum での番号, 最初の頂点の番号] */
    spread (low, high) {
        const G = CELLS / 4, W = CELLS + 1, half = CELLS / 2, to = new Uint16Array(G * G * 4 * 5), len = (x, y) => Math.sqrt(x * x + y * y);
        let i = 0;
        for (let b = 0; b < G; b++) for (let a = 0; a < G; a++) {
            const x0 = a / G, x1 = (a + 1) / G, y0 = b / G, y1 = (b + 1) / G, near = len(x0, y0), far = len(x1, y1);
            const p = near < 1 ? near ** high : near, q = far < 1 ? far ** low : far;
            const l = Math.max(0, Math.floor(p * x0 / len(x0, y1) * half - 1e-3)), r = Math.min(half, Math.ceil(q * x1 / len(x1, y0) * half + 1e-3));
            const t = Math.max(0, Math.floor(p * y0 / len(x1, y0) * half - 1e-3)), u = Math.min(half, Math.ceil(q * y1 / len(x0, y1) * half + 1e-3));
            for (let k = 0; k < 4; k++, i += 5) {
                // 端より外は、端の画素が伸びる
                const L = Math.min(k & 1 ? half + l : half - r, CELLS - 1), R = Math.max(k & 1 ? half + r : half - l, 1);
                const T = Math.min(k & 2 ? half + t : half - u, CELLS - 1) * W, B = Math.max(k & 2 ? half + u : half - t, 1) * W;
                to[i] = B + R; to[i + 1] = T + R; to[i + 2] = B + L; to[i + 3] = T + L;
                to[i + 4] = (k & 2 ? half + b * 2 : half - b * 2 - 2) * W + (k & 1 ? half + a * 2 : half - a * 2 - 2);
            }
        }
        return to;
    }
    /** sparse が欲しがった絵を GPU に調べさせ、前に頼んだ分の答えが出ていれば受け取る。draw の始めに呼ぶ */
    inspect () {
        const gl = this.gl, k = this.look;
        if (k?.sync) {
            if (gl.getSyncParameter(k.sync, gl.SYNC_STATUS) !== gl.SIGNALED) return;
            gl.deleteSync(k.sync); k.sync = null;
            gl.bindBuffer(gl.PIXEL_PACK_BUFFER, k.buffer);
            gl.getBufferSubData(gl.PIXEL_PACK_BUFFER, 0, k.data);
            gl.bindBuffer(gl.PIXEL_PACK_BUFFER, null);
            k.list.forEach((t, i) => t.skin && this.inked(t, k.data, i * CELLS));
        }
        if (!this.asks.length) return;
        const look = this.look ||= {fb: gl.createFramebuffer(), rb: gl.createRenderbuffer(), buffer: gl.createBuffer(), data: new Uint8Array(CELLS * CELLS * LOOK * 4), list: [], sync: null, shader: this.link(ALL_VS, INK_FS, (at, s) => { gl.uniform1i(at('s'), SPARE); s.x0 = at('x0'); })};
        if (this.parallel && look.shader.init && !gl.getProgramParameter(look.shader.p, this.parallel.COMPLETION_STATUS_KHR)) return;
        look.list = this.asks.splice(0, LOOK).filter(t => t.skin);
        gl.bindFramebuffer(gl.FRAMEBUFFER, look.fb); this.onPen = false;
        if (!look.ready) {
            look.ready = true;
            gl.bindRenderbuffer(gl.RENDERBUFFER, look.rb);
            gl.renderbufferStorage(gl.RENDERBUFFER, gl.RGBA8, CELLS * LOOK, CELLS);
            gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, look.rb);
            gl.bindBuffer(gl.PIXEL_PACK_BUFFER, look.buffer);
            gl.bufferData(gl.PIXEL_PACK_BUFFER, look.data.length, gl.STREAM_READ);
        }
        this.use(look.shader);
        gl.disable(gl.BLEND);
        gl.bindVertexArray(this.quadVao);
        gl.activeTexture(gl.TEXTURE0 + SPARE); gl.bindSampler(SPARE, this.samplers[this.spareNear = 0]);
        look.list.forEach((t, i) => {
            gl.viewport(i * CELLS, 0, CELLS, CELLS);
            gl.uniform1i(look.shader.x0, i * CELLS);
            gl.bindTexture(gl.TEXTURE_2D, this.spare = t);
            gl.drawArrays(gl.TRIANGLES, 0, 3);
        });
        gl.enable(gl.BLEND);
        gl.bindBuffer(gl.PIXEL_PACK_BUFFER, look.buffer);
        gl.readPixels(0, 0, CELLS * LOOK, CELLS, gl.RGBA, gl.UNSIGNED_BYTE, 0);
        gl.bindBuffer(gl.PIXEL_PACK_BUFFER, null);
        look.sync = gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0);
        gl.flush();
    }
    /** 中身のあるマスが分かった。sum: 左上からの個数の合計 / buffer, n: そのまま塗るときの頂点の番号と数 */
    inked (t, data, x0) {
        const gl = this.gl, W = CELLS + 1, sum = new Uint16Array(W * W);
        let n = 0;
        for (let y = 0; y < CELLS; y++) for (let x = 0; x < CELLS; x++) {
            const on = data[(y * CELLS * LOOK + x0 + x) * 4] ? 1 : 0;
            sum[(y + 1) * W + x + 1] = on + sum[y * W + x + 1] + sum[(y + 1) * W + x] - sum[y * W + x];
            if (!on) continue;
            const a = y * W + x;
            INDEX.set([a, a + 1, a + W, a + W, a + 1, a + W + 1], n);
            n += 6;
        }
        t.ink = {sum, buffer: null, n: 0};
        if (n > CELLS * CELLS * 6 * .85) return;
        t.ink.buffer = gl.createBuffer(); t.ink.n = n;
        gl.bindVertexArray(this.gridVao);
        gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, t.ink.buffer);
        gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, INDEX, gl.STATIC_DRAW, 0, n);
        gl.bindVertexArray(null);
    }
    /** 1件ずつ、scratch-render と同じ小さな viewport で描く */
    penStampsEach (f, i, n) {
        if (!this.defer) { this.toPen(); return this.each(f, i, n, null, 1); }
        this.queue.push({n, f: f.slice(i, i + n * STAMP), tex: Array.from({length: n}, (_, j) => this.skinTexture(f[i + j * STAMP + 1], f[i + j * STAMP + 19] * this.penK))});
    }
    /** tex: 溜めたときに用意した絵 */
    each (f, i, n, tex, up) {
        const gl = this.gl, k = this.penK, {W, H, proj1: p} = this;
        let area = 0, on = null;
        if (!this.exact) for (let j = i + 4, end = i + n * STAMP; j < end; j += STAMP) area += Math.abs(f[j] * f[j + 3] - f[j + 1] * f[j + 2]);
        // 画面何枚分も塗るなら、中身のあるマスだけにする。頂点が増えて縁が ±1 階調ずれることがあるので、軽い作品ではやらない
        const sparse = area > W * H * 3;
        gl.bindVertexArray(this.quadVao);
        gl.activeTexture(gl.TEXTURE0 + SPARE);
        this.onGrid = false;
        // 絵にする順番は変えない (src/rt.rs の emit)
        for (let c = 0; c < n; c++, i += STAMP) {
            const t0 = tex ? tex[c] : this.skinTexture(f[i + 1], f[i + 19] * k);
            // 絵が無いか、完全に透明
            if (!t0 || f[i + 2] & 64 && f[i + 16] === 0) continue;
            let l = f[i + 20], r = f[i + 21], b = f[i + 22], t = f[i + 23];
            if (this.hq) { l = Math.floor(l * k); r = Math.ceil(r * k); b = Math.floor(b * k); t = Math.ceil(t * k); }
            const y = H / 2 * k - t;
            gl.viewport(W / 2 * k + l, up > 0 ? y : this.penH - y - (t - b), r - l, t - b);
            const mesh = sparse && Math.abs(f[i + 4] * f[i + 7] - f[i + 5] * f[i + 6]) * k * k > BROAD ? this.sparse(t0, f, i) : 0;
            if (!mesh && this.onGrid) { this.onGrid = false; gl.bindVertexArray(this.quadVao); }
            l /= k; r /= k; b /= k; t /= k;
            p[0] = 2 / (r - l); p[5] = 2 * up / (b - t); p[12] = (l + r) / (l - r); p[13] = up * (t + b) / (t - b);
            on = this.single(on, f, i, t0, p, ++this.serial, mesh);
        }
        gl.viewport(0, 0, this.penW, this.penH);
    }
    /**
     * 全消しせずに同じ列を重ねるのが続けて k 回目 (これから描く)。
     * 重ねる前と後でペン画面が同じだったら、その後は何度重ねても同じ。それを GPU に比べさせ、結果は後のフレームで受け取る (待たない)
     * @returns {number} 1: もう描かなくてよい, 2: 描いた後に penSettle を呼ぶ, 0: 普通に描く
     */
    penAgain (k) {
        const gl = this.gl, c = this.calm ||= {tex: null, fb: null, rb: null, query: null, busy: false, armed: false, next: 0};
        if (k === 1) { c.busy = c.armed = false; c.next = 2; c.shader ||= this.link(ALL_VS, DIFF_FS, at => { gl.uniform1i(at('s'), SPARE); gl.uniform1i(at('pen'), 0); }); }
        if (c.busy) {
            if (!gl.getQueryParameter(c.query, gl.QUERY_RESULT_AVAILABLE)) return 0;
            c.busy = false;
            if (!gl.getQueryParameter(c.query, gl.QUERY_RESULT)) return 1;
            c.next = k * 2;
        }
        if (k < c.next) return 0;
        if (this.parallel && c.shader.init && !gl.getProgramParameter(c.shader.p, this.parallel.COMPLETION_STATUS_KHR)) return 0;
        if (!c.tex) {
            c.tex = this.texture(null, this.penW, this.penH);
            c.fb = gl.createFramebuffer(); c.rb = gl.createRenderbuffer(); c.query = gl.createQuery();
            gl.bindRenderbuffer(gl.RENDERBUFFER, c.rb);
            gl.renderbufferStorage(gl.RENDERBUFFER, gl.R8, this.penW, this.penH);
            gl.bindFramebuffer(gl.FRAMEBUFFER, c.fb); this.onPen = false;
            gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, c.rb);
        }
        const stale = this.penStale;
        this.toPen(); this.penStale = stale;
        gl.activeTexture(gl.TEXTURE0 + SPARE);
        gl.bindTexture(gl.TEXTURE_2D, this.spare = c.tex);
        gl.copyTexSubImage2D(gl.TEXTURE_2D, 0, 0, 0, 0, 0, this.penW, this.penH);
        c.armed = true;
        return 2;
    }
    penSettle () {
        const gl = this.gl, c = this.calm;
        if (!c?.armed) return;
        c.armed = false; c.busy = true;
        this.use(c.shader);
        gl.bindFramebuffer(gl.FRAMEBUFFER, c.fb); this.onPen = false;
        gl.viewport(0, 0, this.penW, this.penH);
        gl.activeTexture(gl.TEXTURE0 + SPARE);
        gl.bindTexture(gl.TEXTURE_2D, this.spare = c.tex);
        gl.bindVertexArray(this.quadVao);
        gl.beginQuery(gl.ANY_SAMPLES_PASSED, c.query);
        gl.drawArrays(gl.TRIANGLES, 0, 3);
        gl.endQuery(gl.ANY_SAMPLES_PASSED);
    }
    /** ペン画面を丸ごと置き換える。u8: penRead と同じ並びの penW×penH×4 */
    penWrite (u8) {
        const gl = this.gl;
        this.penStale = true; this.defer = this.begun = false; this.queue.length = 0; this.steady = 0;
        gl.activeTexture(gl.TEXTURE0 + SPARE);
        gl.bindTexture(gl.TEXTURE_2D, this.spare = this.penTex);
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, this.penW, this.penH, gl.RGBA, gl.UNSIGNED_BYTE, u8);
    }
    penRead (u8, ptr) { const gl = this.gl, stale = this.penStale; this.toPen(); this.penStale = stale; gl.readPixels(0, 0, this.penW, this.penH, gl.RGBA, gl.UNSIGNED_BYTE, u8, ptr); }

    // --- 画面 ---

    /** 画面全体を覆う不透明な絵のうち、最も手前のものの番号 (無ければ 0)。それより奥は見えない */
    cover (f32, at, count, scale) {
        const w = this.W / 2 - 1e-3, h = this.H / 2 - 1e-3;
        let n = count - 1;
        for (let j = at + n * ITEM; n > 0; n--, j -= ITEM) {
            // 大きさ・位置・傾き (向き90度でも 1e-14 ほどの誤差がある)・種類・効果。大きさで大半が外れる
            if (!(Math.abs(f32[j + 4]) / 2 - Math.abs(f32[j + 8]) >= w && Math.abs(f32[j + 7]) / 2 - Math.abs(f32[j + 9]) >= h)) continue;
            if (Math.abs(f32[j + 5]) < 1e-3 && Math.abs(f32[j + 6]) < 1e-3 && f32[j] === 0 && f32[j + 2] === 0 && this.solid(f32[j + 1], f32[j + 19] * scale)) break;
        }
        if (n <= 0) return 0;
        // 絵にする順番は変えない (src/rt.rs の emit)
        for (let i = 0, j = at; i < n; i++, j += ITEM) if (f32[j] === 0 && this._skins[f32[j + 1]].svg) this.skinTexture(f32[j + 1], f32[j + 19] * scale);
        return n;
    }
    /** どの画素も不透明か。しばらく使われ続けた絵だけを GPU に調べさせ、結果は後のフレームで受け取る (待たない) */
    solid (id, scale) {
        const gl = this.gl, t = this.skinTexture(id, scale);
        if (!t || t.solid !== undefined) return !!t && t.solid;
        if (t.query) {
            if (!gl.getQueryParameter(t.query, gl.QUERY_RESULT_AVAILABLE)) return false;
            t.solid = !gl.getQueryParameter(t.query, gl.QUERY_RESULT);
            gl.deleteQuery(t.query); t.query = null;
            return t.solid;
        }
        const s = this.clear ||= this.link(ALL_VS, CLEAR_FS, at => gl.uniform1i(at('s'), SPARE));
        if ((t.seen = (t.seen || 0) + 1) < 20) return false;
        if (this.parallel && s.init && !gl.getProgramParameter(s.p, this.parallel.COMPLETION_STATUS_KHR)) return false;
        const fb = gl.createFramebuffer(), rb = gl.createRenderbuffer();
        gl.bindRenderbuffer(gl.RENDERBUFFER, rb);
        gl.renderbufferStorage(gl.RENDERBUFFER, gl.R8, t.w, t.h);
        gl.bindFramebuffer(gl.FRAMEBUFFER, fb); this.onPen = false;
        gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.RENDERBUFFER, rb);
        gl.viewport(0, 0, t.w, t.h);
        this.use(s);
        gl.activeTexture(gl.TEXTURE0 + SPARE);
        gl.bindTexture(gl.TEXTURE_2D, this.spare = t);
        gl.bindVertexArray(this.quadVao);
        gl.beginQuery(gl.ANY_SAMPLES_PASSED, t.query = gl.createQuery());
        gl.drawArrays(gl.TRIANGLES, 0, 3);
        gl.endQuery(gl.ANY_SAMPLES_PASSED);
        gl.deleteFramebuffer(fb); gl.deleteRenderbuffer(rb);
        return false;
    }
    /**
     * SVG は、向きが直角の倍数で、画面での大きさがちょうど元の大きさのときだけ最近傍で読む。ペン画面は、縮めるときだけ滑らかに読む。
     * 描画リストには等倍の画面での答えが入っているので、画面の拡大率に合わせて直す
     */
    aim (f32, at, count, scale) {
        const same = v => Math.abs(v * scale - 1) < .01, none = v => Math.abs(v) < 1e-6;
        for (let j = at; count--; j += ITEM) {
            if (f32[j] === 1) { f32[j + 3] = scale * 1.0001 < this.penK ? 0 : 1; continue; }
            if (f32[j] || !this._skins[f32[j + 1]]?.svg) continue;
            const a = f32[j + 4], b = f32[j + 5], c = f32[j + 6], d = f32[j + 7], w = f32[j + 17], h = f32[j + 18];
            f32[j + 3] = !(f32[j + 2] & 30) && (none(b / w) && none(c / h) || none(a / w) && none(d / h)) && same(Math.hypot(a, b) / w) && same(Math.hypot(c, d) / h) ? 1 : 0;
        }
    }
    /**
     * 描画リスト (src/rt.rs の list) を描く。前回と同じ絵になるなら何もしない
     * @returns {boolean} 描いたか
     */
    draw (f32, ptr, count) {
        this.clock++;
        if (this.asks.length || this.look?.sync) this.inspect();
        const {width, height} = this.canvas, size = this.size, top = this.cover(f32, ptr >>> 2, count, width / this.W), at = (ptr >>> 2) + top * ITEM;
        count -= top;
        if (width !== this.W) this.aim(f32, at, count, width / this.W);
        if (this.kinds.length < count) { this.last = new Float32Array(ITEM * count * 2); this.kinds = new Uint8Array(count * 2); this.stale = true; }
        const last = this.last, kinds = this.kinds;
        let same = !this.stale && count === this.count && width === size[0] && height === size[1], fx = count ? f32[at + 2] : 0, pen = false;
        for (let n = 0, i = 0, j = at; n < count; n++, i += ITEM, j += ITEM) {
            if (kinds[n] !== f32[j]) { kinds[n] = f32[j]; same = false; }
            for (let k = 1; k < ITEM; k++) {
                const v = f32[j + k], w = last[i + k];
                // NaN どうしは同じとみなす
                if (w !== v && (w === w || v === v)) { last[i + k] = v; same = false; }
            }
            if (last[i + 2] !== fx) fx |= last[i + 2] | MIXED;
            if (kinds[n] === 1) pen = true;
        }
        // ペン画面が隠れているなら、変わっていてもよい
        if (same && !(pen && this.penStale)) return false;
        const changed = this.penStale;
        this.stale = false; if (pen) this.penStale = false; this.count = count; size[0] = width; size[1] = height;
        // direct: ペン画面を通さず、溜めた命令を直に描く。ペンが変わっていないなら、ペン画面を作って使い回す
        const direct = pen && this.defer && changed && this.fits();
        if (pen) { if (this.defer && !direct) this.paint(); this.steady = changed && this.begun ? this.steady + 1 : 0; }
        this.begun = false;
        const gl = this.gl, scale = width / this.W;
        const tex = (n, i) => (kinds[n] === 1 ? this.penTex : kinds[n] ? this.balloon(last[i + 1], scale) : this.skinTexture(last[i + 1], last[i + 19] * scale));
        this.toScreen();
        gl.clearBufferfv(gl.COLOR, 0, WHITE);
        let area = 0;
        if (count > FEW) for (let n = 0, i = 4; n < count; n++, i += ITEM) area += Math.abs(last[i] * last[i + 3] - last[i + 1] * last[i + 2]);
        if (count <= FEW || area * scale * scale > LARGE * count) {
            gl.bindVertexArray(this.quadVao);
            gl.activeTexture(gl.TEXTURE0 + SPARE);
            for (let n = 0, i = 0, on = null; n < count; n++, i += ITEM) {
                const over = direct && kinds[n] === 1, t = over && this.blank ? null : tex(n, i);
                if (t && !(last[i + 2] & 64 && last[i + 16] === 0)) on = this.single(on, last, i, t, this.proj, 0, 0);
                if (over) { this.penDirect(); gl.bindVertexArray(this.quadVao); gl.activeTexture(gl.TEXTURE0 + SPARE); on = null; }
            }
            return true;
        }
        let from = 0;
        const flush = to => {
            if (from === to) return;
            gl.bindVertexArray(this.itemVao);
            gl.bindBuffer(gl.ARRAY_BUFFER, this.items);
            this.use(this.choose(this.screens, fx));
            gl.bufferData(gl.ARRAY_BUFFER, last, gl.STREAM_DRAW, from * ITEM, (to - from) * ITEM);
            gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, to - from);
            from = to; this.batch++;
        };
        this.batch++;
        for (let n = 0, i = 0; n < count; n++, i += ITEM) {
            if (direct && kinds[n] === 1) { last[i] = 0; flush(this.blank ? n : n + 1); this.penDirect(); from = n + 1; continue; }
            const t = kinds[n] !== 1 && tex(n, i);
            let u = t === false ? 0 : -1;
            if (t && !(last[i + 2] & 64 && last[i + 16] === 0)) {
                u = this.unit(t, last[i + 3]);
                if (!u) { flush(n); u = this.unit(t, last[i + 3]); }
            }
            last[i] = u;
        }
        flush(count);
        return true;
    }

    /** 画面を1枚描いた後に呼ぶ。すぐ GPU に始めさせ、終わったかを behind で調べられるようにする */
    mark () {
        const gl = this.gl, sync = gl.fenceSync(gl.SYNC_GPU_COMMANDS_COMPLETE, 0);
        if (sync) this.marks.push([sync, performance.now()]);
        gl.flush();
    }
    /**
     * GPU がどれだけ遅れているか。続けて頼んでも、溜まって画面に出るのが遅くなるだけ
     * @returns {number} 0: 描いてよい, 1: 描かずに待つ, 2: 大きく遅れている。描き足すペンはステップのたびに GPU を使うので、ステップも待つ
     */
    behind () {
        const {gl, marks} = this;
        while (marks.length && gl.clientWaitSync(marks[0][0], 0, 0) !== gl.TIMEOUT_EXPIRED) gl.deleteSync(marks.shift()[0]);
        return marks.length < 2 ? 0 : performance.now() - marks[0][1] < STUCK ? 1 : 2;
    }

    /** 溜めた命令を画面に描く。後でペン画面が要るかもしれないので、命令は残しておく */
    penDirect () { for (const c of this.queue) this.perform(c, -1); }

    /** 吹き出しを決め [幅, 高さ] を返す。形と寸法は scratch-render の TextBubbleSkin と同じ */
    bubble (id, text, think, right) {
        const c = this.pad ||= document.createElement('canvas').getContext('2d');
        c.font = FONT;
        const width = s => c.measureText(s).width, lines = wrap(text.normalize(), 170, width);
        const w = Math.max(50, ...lines.map(width)) + 20, h = lines.length * 16 + 20, old = this.bubbles.get(id);
        if (old?.tex) this.gl.deleteTexture(old.tex);
        this.bubbles.set(id, {lines, think, right, w, h, scale: 0, tex: null});
        this.stale = true;
        return [w + 4, h + 16];
    }
    /** 画面の拡大率に合わせた吹き出しの絵 */
    balloon (id, scale) {
        const b = this.bubbles.get(id);
        if (!b || b.scale === scale) return b?.tex;
        const {w, h} = b, c = document.createElement('canvas').getContext('2d');
        c.canvas.width = Math.ceil((w + 4) * scale); c.canvas.height = Math.ceil((h + 16) * scale);
        c.scale(scale, scale); c.translate(2, 2);
        c.save();
        if (b.right) { c.scale(-1, 1); c.translate(-w, 0); }
        c.beginPath(); c.moveTo(16, h);
        c.arcTo(0, h, 0, h - 16, 16); c.arcTo(0, 0, w, 0, 16); c.arcTo(w, 0, w, h, 16); c.arcTo(w, h, w - 16, h, 16);
        c.save(); c.translate(w - 16, h);
        if (b.think) {
            c.arc(-16, 0, 4, 0, Math.PI); c.closePath();
            c.moveTo(-7, 7.25); c.arc(-9.25, 7.25, 2.25, 0, Math.PI * 2);
            c.moveTo(0, 9.5); c.arc(-1.5, 9.5, 1.5, 0, Math.PI * 2);
        } else { c.bezierCurveTo(0, 4, 4, 8, 4, 10); c.arcTo(4, 12, 2, 12, 2); c.bezierCurveTo(-1, 12, -11, 8, -16, 0); c.closePath(); }
        c.restore();
        c.fillStyle = '#fff'; c.strokeStyle = 'rgba(0,0,0,.15)'; c.lineWidth = 4;
        c.stroke(); c.fill();
        c.restore();
        c.font = FONT; c.fillStyle = '#575E75';
        b.lines.forEach((l, i) => c.fillText(l, 10, 10 + i * 16 + 12.6));
        if (b.tex) this.gl.deleteTexture(b.tex);
        b.scale = scale;
        return b.tex = this.texture(c.canvas);
    }
}
