// WebGL2 レンダラ。描画リストとペン頂点は wasm の線形メモリから直接読む。
// 精度指定 (mediump) と式の形は scratch-render に合わせる。変えると画素値が±1ずれ、色の当たり判定が変わり得る
const penVs = `#version 300 es
precision mediump float;
layout(location=0) in vec2 p; layout(location=1) in vec4 color; layout(location=2) in vec2 tl0; layout(location=3) in vec4 pts0;
uniform vec2 stage; uniform float k;
out vec4 vc; out float th; out float len; out vec2 uv;
void main() {
  vec2 tl = tl0 * k; vec4 pts = pts0 * k;
  vec2 q = p;
  float r = (tl.x * 0.5) + 1.4142135623730951;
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
  gl_Position = vec4(q, 0, 1);
  vc = color; th = tl.x; len = tl.y;
}`;
const PEN_FS = `#version 300 es
precision mediump float;
in vec4 vc; in vec2 uv; in float th; in float len; out vec4 o;
void main() {
  float d = ((uv.x - clamp(uv.x, 0.0, len)) * 0.5) + 0.5;
  float line = distance(vec2(0.5), vec2(d, uv.y)) * 2.0;
  line -= ((th - 1.0) * 0.5);
  o = vc * clamp(1.0 - line, 0.0, 1.0);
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

// スタンプはまとめて1回で描く。端で切れる絵の補間が GPU の丸めで ±1 階調ずれることがあるので、色を判定に使う作品 (exact) では
// scratch-render と同じく1件ずつ描く。1件ごとの uniform を頂点属性に移し、直前まで1件ずつ使っていた小さな viewport での計算を
// 同じ順序で行ってからペン画面の座標へ移す
const SLOTS = 16;
const STAMP_VS = (W, H) => `#version 300 es
precision mediump float;
layout(location=0) in vec2 p; layout(location=1) in vec2 tc;
layout(location=2) in vec4 head; layout(location=3) in vec4 m; layout(location=4) in vec2 at; layout(location=5) in vec4 ea; layout(location=6) in vec3 eb; layout(location=7) in vec2 sz; layout(location=8) in vec4 box;
uniform float k; uniform vec2 size0;
out vec2 uv; flat out int slot; flat out int bits; flat out float e[7]; flat out vec2 size;
void main() {
  float l = box.x, r = box.y, b = box.z, t = box.w;
  vec4 px = vec4(floor(l * k), ceil(r * k), floor(b * k), ceil(t * k));
  if (k > 0.0) { l = px.x / k; r = px.y / k; b = px.z / k; t = px.w / k; }
  mat4 proj = mat4(2.0 / (r - l), 0, 0, 0, 0, 2.0 / (b - t), 0, 0, 0, 0, -1, 0, (l + r) / (l - r), (t + b) / (t - b), 0, 1);
  mat4 model = mat4(m.x, m.y, 0, 0, m.z, m.w, 0, 0, 0, 0, 1, 0, at, 0, 1);
  vec4 q = proj * model * vec4(p, 0, 1);
  gl_Position = head.x < 0.0 ? vec4(2, 2, 2, 1) : vec4((q.x * (r - l) + (l + r)) / ${W}.0, (q.y * (t - b) - (t + b)) / ${H}.0, 0, 1);
  // 高品質ペン: 画素に揃えた範囲に描く
  if (k > 0.0 && head.x >= 0.0) {
    vec2 at = trunc(size0 / 2.0 + vec2(px.x, -px.w));
    gl_Position = vec4((at + (q.xy + 1.0) / 2.0 * vec2(px.y - px.x, px.w - px.z)) / floor(size0 + 0.5) * 2.0 - 1.0, 0, 1);
  }
  uv = tc; slot = int(head.x); bits = int(head.z); size = sz;
  e = float[7](ea.x, ea.y, ea.z, ea.w, eb.x, eb.y, eb.z);
}`;
const STAMP_FS = FS.replace('uniform sampler2D s; uniform int bits; uniform float e[7]; uniform vec2 size;', `uniform sampler2D s[${SLOTS}]; flat in int slot; flat in int bits; flat in float e[7]; flat in vec2 size;
vec4 pick(vec2 c) { switch (slot) { ${Array.from({length: SLOTS}, (_, i) => `case ${i}: return textureLod(s[${i}], c, 0.0);`).join(' ')} } return vec4(0); }`).replace('texture(s, c)', 'pick(c)');

export class Renderer {
    constructor (canvas, W = 480, H = 360) {
        this.canvas = canvas; this.W = W; this.H = H;
        const gl = this.gl = canvas.getContext('webgl2', {alpha: false, antialias: false, depth: false, powerPreference: 'high-performance'});
        if (!gl) throw new Error('WebGL2 が使えません');
        this.pen = this.program(penVs, PEN_FS);
        this.sprite = this.program(VS, FS);
        const u = this.u = {};
        for (const n of ['proj', 'model', 'bits', 'e', 'size']) u[n] = gl.getUniformLocation(this.sprite, n);
        this.penU = ['stage', 'k'].map(n => gl.getUniformLocation(this.pen, n));
        const quad = gl.createBuffer();
        gl.bindBuffer(gl.ARRAY_BUFFER, quad);
        gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([0, 0, 1, 0, 0, 1, 1, 1]), gl.STATIC_DRAW);
        this.quadVao = gl.createVertexArray();
        gl.bindVertexArray(this.quadVao);
        const sq = gl.createBuffer();
        gl.bindBuffer(gl.ARRAY_BUFFER, sq);
        gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-.5, -.5, 1, 0, .5, -.5, 0, 0, -.5, .5, 1, 1, -.5, .5, 1, 1, .5, -.5, 0, 0, .5, .5, 0, 1]), gl.STATIC_DRAW);
        gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 16, 0);
        gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 2, gl.FLOAT, false, 16, 8);
        gl.bindBuffer(gl.ARRAY_BUFFER, quad);
        this.model = new Float32Array(16); this.model[10] = this.model[15] = 1;
        this.proj = ortho(-W / 2, W / 2, -H / 2, H / 2);
        this.lineVao = gl.createVertexArray();
        gl.bindVertexArray(this.lineVao);
        gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 0, 0);
        this.lines = gl.createBuffer();
        gl.bindBuffer(gl.ARRAY_BUFFER, this.lines);
        [[1, 4, 0], [2, 2, 16], [3, 4, 24]].forEach(([l, n, o]) => {
            gl.enableVertexAttribArray(l); gl.vertexAttribPointer(l, n, gl.FLOAT, false, 40, o); gl.vertexAttribDivisor(l, 1);
        });
        this.stamp = this.program(STAMP_VS(W, H), STAMP_FS);
        gl.useProgram(this.stamp);
        this.stampU = ['k', 'size0'].map(n => gl.getUniformLocation(this.stamp, n));
        gl.uniform1iv(gl.getUniformLocation(this.stamp, 's'), Int32Array.from({length: SLOTS}, (_, i) => i));
        this.stampVao = gl.createVertexArray();
        gl.bindVertexArray(this.stampVao);
        gl.bindBuffer(gl.ARRAY_BUFFER, sq);
        gl.enableVertexAttribArray(0); gl.vertexAttribPointer(0, 2, gl.FLOAT, false, 16, 0);
        gl.enableVertexAttribArray(1); gl.vertexAttribPointer(1, 2, gl.FLOAT, false, 16, 8);
        this.stamps = gl.createBuffer();
        gl.bindBuffer(gl.ARRAY_BUFFER, this.stamps);
        [[2, 4, 0], [3, 4, 4], [4, 2, 8], [5, 4, 10], [6, 3, 14], [7, 2, 17], [8, 4, 20]].forEach(([l, n, o]) => {
            gl.enableVertexAttribArray(l); gl.vertexAttribPointer(l, n, gl.FLOAT, false, 96, o * 4); gl.vertexAttribDivisor(l, 1);
        });
        this.setPen(0);
        this.samplers = [gl.LINEAR, gl.NEAREST].map(f => {
            const s = gl.createSampler();
            gl.samplerParameteri(s, gl.TEXTURE_MIN_FILTER, f); gl.samplerParameteri(s, gl.TEXTURE_MAG_FILTER, f);
            gl.samplerParameteri(s, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE); gl.samplerParameteri(s, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
            return s;
        });
        gl.enable(gl.BLEND);
        gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
        this.skins = [];
        this.exact = false;
        this.bubbles = new Map();
        // 輪郭のアンチエイリアスまで TurboWarp と揃えるため、描画用と読み出し用を分ける
        this.scratch = document.createElement('canvas').getContext('2d');
        this.reader = document.createElement('canvas').getContext('2d');
        this.penClear();
    }
    program (vs, fs) {
        const gl = this.gl, p = gl.createProgram();
        for (const [t, s] of [[gl.VERTEX_SHADER, vs], [gl.FRAGMENT_SHADER, fs]]) {
            const x = gl.createShader(t); gl.shaderSource(x, s); gl.compileShader(x); gl.attachShader(p, x);
        }
        gl.linkProgram(p);
        if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) || gl.getAttachedShaders(p).map(s => gl.getShaderInfoLog(s)).join());
        return p;
    }
    texture (src, w, h) {
        const gl = this.gl, t = gl.createTexture();
        gl.bindTexture(gl.TEXTURE_2D, t);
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
    skinTexture (skin, scale) {
        if (!skin.img) return null;
        if (!skin.svg) return skin.tex || (skin.tex = this.texture(skin.img));
        const level = Math.max(Math.ceil(Math.log2(Math.min(scale / 100, skin.max))) + 8, 0);
        if (!(level in skin.mips)) {
            const c = this.raster(skin, 2 ** (level - 8));
            skin.mips[level] = c && this.texture(c);
        }
        return skin.mips[level];
    }
    /** 当たり判定用のRGBA画素 */
    pixels (skin, scale) {
        if (!skin.img) return null;
        const src = skin.svg ? this.raster(skin, scale) : skin.img;
        if (!src) return null;
        const c = this.reader;
        c.canvas.width = src.width; c.canvas.height = src.height;
        c.drawImage(src, 0, 0);
        return c.getImageData(0, 0, src.width, src.height);
    }

    // --- ペン ---

    /**
     * ペン画面の解像度を変える。描いてあるものは引き伸ばして残す
     * @param {number} hq 高品質ペン (スタンプを画素に揃えて描く) ならステージに対する倍率。0: 普通のペン
     * @returns {boolean} 画素数が変わったか (変わったら rt.pen_resize を呼ぶ)
     */
    setPen (hq) {
        const gl = this.gl, k = hq || 1, w = Math.round(this.W * k), h = Math.round(this.H * k);
        const same = this.penFb && w === this.penW && h === this.penH, old = this.penFb, tex = this.penTex, [ow, oh] = [this.penW, this.penH];
        this.hq = hq; this.penK = k; this.penW = w; this.penH = h;
        gl.useProgram(this.pen); gl.uniform2f(this.penU[0], w, h); gl.uniform1f(this.penU[1], k);
        gl.useProgram(this.stamp); gl.uniform1f(this.stampU[0], hq); gl.uniform2f(this.stampU[1], this.W * k, this.H * k);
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
        return true;
    }
    toPen () { const gl = this.gl; gl.bindFramebuffer(gl.FRAMEBUFFER, this.penFb); gl.viewport(0, 0, this.penW, this.penH); }
    penClear () { this.toPen(); this.gl.clearColor(0, 0, 0, 0); this.gl.clear(this.gl.COLOR_BUFFER_BIT); }
    penLines (f32, ptr, n) {
        const gl = this.gl;
        this.toPen();
        gl.useProgram(this.pen);
        gl.bindVertexArray(this.lineVao);
        gl.bindBuffer(gl.ARRAY_BUFFER, this.lines);
        gl.bufferData(gl.ARRAY_BUFFER, f32, gl.STREAM_DRAW, ptr >>> 2, n * 10);
        gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, 4, n);
    }
    /** f32[i..] から24個ずつ n 件。先頭の数はここで使うテクスチャの番号に書き換える */
    penStamps (f32, i, n) {
        const gl = this.gl, texs = [], nears = [];
        this.toPen();
        // 少ないときは転送の手間の方が大きい
        if (this.exact || n < 4) {
            for (let j = i; n--; j += 24) {
                const k = this.penK;
                let l = f32[j + 20], r = f32[j + 21], b = f32[j + 22], t = f32[j + 23];
                if (this.hq) { l = Math.floor(l * k); r = Math.ceil(r * k); b = Math.floor(b * k); t = Math.ceil(t * k); }
                gl.viewport(this.W / 2 * k + l, this.H / 2 * k - t, r - l, t - b);
                this.begin(ortho(l / k, r / k, t / k, b / k), k);
                this.item(f32, j);
            }
            return;
        }
        const flush = (from, to) => {
            if (from === to) return;
            for (let k = 0; k < texs.length; k++) { gl.activeTexture(gl.TEXTURE0 + k); gl.bindTexture(gl.TEXTURE_2D, texs[k]); gl.bindSampler(k, this.samplers[nears[k]]); }
            gl.activeTexture(gl.TEXTURE0);
            gl.useProgram(this.stamp);
            gl.bindVertexArray(this.stampVao);
            gl.bindBuffer(gl.ARRAY_BUFFER, this.stamps);
            gl.bufferData(gl.ARRAY_BUFFER, f32, gl.STREAM_DRAW, i + from * 24, (to - from) * 24);
            gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, to - from);
            texs.length = nears.length = 0;
        };
        let from = 0, id = -1, scale = 0, near = 0, slot = -1;
        for (let k = 0, j = i; k < n; k++, j += 24) {
            if (f32[j + 1] !== id || f32[j + 19] !== scale || f32[j + 3] !== near) {
                id = f32[j + 1]; scale = f32[j + 19]; near = f32[j + 3];
                const tex = this.skinTexture(this.skins[id], scale * this.penK);
                slot = -1;
                if (tex) {
                    slot = texs.indexOf(tex);
                    while (slot >= 0 && nears[slot] !== near) slot = texs.indexOf(tex, slot + 1);
                    if (slot < 0) {
                        if (texs.length === SLOTS) { flush(from, k); from = k; }
                        slot = texs.length; texs.push(tex); nears.push(near);
                    }
                }
            }
            f32[j] = slot;
        }
        flush(from, n);
    }
    /** ペン画面を丸ごと置き換える。u8: penRead と同じ並びの penW×penH×4 */
    penWrite (u8) {
        const gl = this.gl;
        gl.bindTexture(gl.TEXTURE_2D, this.penTex);
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, this.penW, this.penH, gl.RGBA, gl.UNSIGNED_BYTE, u8);
    }
    penRead (u8, ptr) { const gl = this.gl; this.toPen(); gl.readPixels(0, 0, this.penW, this.penH, gl.RGBA, gl.UNSIGNED_BYTE, u8, ptr); }

    // --- 画面 ---

    begin (proj, k) {
        const gl = this.gl;
        gl.useProgram(this.sprite);
        gl.bindVertexArray(this.quadVao);
        gl.uniformMatrix4fv(this.u.proj, false, proj);
        this.k = k;
    }
    quad (tex, near, m0, m1, m2, m3, x, y, bits) {
        const gl = this.gl, u = this.u, m = this.model;
        gl.bindTexture(gl.TEXTURE_2D, tex);
        gl.bindSampler(0, this.samplers[near]);
        m[0] = m0; m[1] = m1; m[4] = m2; m[5] = m3; m[12] = x; m[13] = y;
        gl.uniformMatrix4fv(u.model, false, m); gl.uniform1i(u.bits, bits);
        gl.drawArrays(gl.TRIANGLES, 0, 6);
    }
    item (f, i) {
        const tex = this.skinTexture(this.skins[f[i + 1]], f[i + 19] * this.k);
        if (!tex) return;
        const bits = f[i + 2];
        if (bits) { this.gl.uniform1fv(this.u.e, f, i + 10, 7); this.gl.uniform2f(this.u.size, f[i + 17], f[i + 18]); }
        this.quad(tex, f[i + 3], f[i + 4], f[i + 5], f[i + 6], f[i + 7], f[i + 8], f[i + 9], bits);
    }
    draw (f32, ptr, count) {
        const gl = this.gl;
        gl.bindFramebuffer(gl.FRAMEBUFFER, null);
        gl.viewport(0, 0, this.canvas.width, this.canvas.height);
        gl.clearColor(1, 1, 1, 1);
        gl.clear(gl.COLOR_BUFFER_BIT);
        this.begin(this.proj, this.canvas.width / this.W);
        for (let n = 0, i = ptr >>> 2; n < count; n++, i += 20) {
            if (f32[i] === 0) this.item(f32, i);
            else if (f32[i] === 1) this.quad(this.penTex, 1, -this.W, 0, 0, -this.H, 0, 0, 0);
            else {
                const b = this.bubbles.get(f32[i + 1]);
                if (b) this.quad(b.tex, 0, -f32[i + 4], 0, 0, -f32[i + 5], f32[i + 2] + f32[i + 4] / 2, f32[i + 3] - f32[i + 5] / 2, 0);
            }
        }
        gl.bindSampler(0, null);
    }

    /** 吹き出しを作り [幅, 高さ] を返す */
    bubble (id, text, think, right) {
        const c = document.createElement('canvas').getContext('2d');
        const font = '14px Helvetica, Arial, sans-serif';
        c.font = font;
        const lines = [];
        for (const para of text.split('\n')) {
            let line = '';
            for (const word of para.split(/(?<=\s)|(?=[^\x00-\xff])/)) {
                let w = word;
                if (line && c.measureText(line + w).width > 170) { lines.push(line); line = ''; }
                while (c.measureText(w).width > 170 && w.length > 1) {
                    let n = w.length - 1;
                    while (n > 1 && c.measureText(w.slice(0, n)).width > 170) n--;
                    lines.push(w.slice(0, n)); w = w.slice(n);
                }
                line += w;
            }
            lines.push(line);
        }
        const tw = Math.max(50, ...lines.map(l => c.measureText(l).width)), w = Math.ceil(tw + 20), h = lines.length * 16 + 20;
        const W2 = w + 4, H2 = h + 16, k = 2;
        c.canvas.width = W2 * k; c.canvas.height = H2 * k;
        c.scale(k, k); c.translate(2, 2);
        c.save();
        if (!right) { c.translate(w, 0); c.scale(-1, 1); }
        c.lineWidth = 4; c.strokeStyle = 'rgba(0,0,0,.15)'; c.fillStyle = '#fff'; c.lineJoin = 'round';
        c.beginPath(); c.roundRect(0, 0, w, h, 16);
        if (think) { c.moveTo(30, h + 3); c.arc(24, h + 3, 5, 0, 7); c.moveTo(16, h + 9); c.arc(13, h + 9, 3, 0, 7); } else { c.moveTo(16, h); c.quadraticCurveTo(16, h + 8, 8, h + 11); c.quadraticCurveTo(26, h + 10, 32, h); }
        c.stroke(); c.fill();
        c.restore();
        c.font = font; c.fillStyle = '#575E75'; c.textBaseline = 'middle';
        lines.forEach((l, i) => c.fillText(l, 10, 10 + 8 + i * 16));
        const old = this.bubbles.get(id);
        if (old) this.gl.deleteTexture(old.tex);
        this.bubbles.set(id, {tex: this.texture(c.canvas)});
        return [W2, H2];
    }
}
