// SVG正規化ライブラリ (フォント込み) を1ファイルに束ねる → dist/svg.js
import esbuild from 'esbuild';
await esbuild.build({
    stdin: {contents: `
const loadSvgString = require('@turbowarp/scratch-svg-renderer/src/load-svg-string.js');
const serializeSvgToString = require('@turbowarp/scratch-svg-renderer/src/serialize-svg-to-string.js');
const {loadFonts} = require('@turbowarp/scratch-render-fonts');
export {loadSvgString, serializeSvgToString, loadFonts};`, resolveDir: '.'},
    bundle: true, format: 'esm', minify: true, outfile: 'dist/svg.js', define: {global: 'window'}, logLevel: 'warning',
    loader: {'.woff2': 'dataurl', '.ttf': 'binary'},
    plugins: [{name: 'l', setup (b) {
        b.onResolve({filter: /!/}, async a => { const r = await b.resolve(a.path.split('!').pop(), {resolveDir: a.resolveDir, kind: 'require-call'}); return {path: r.path, namespace: 'bin'}; });
        b.onLoad({filter: /.*/, namespace: 'bin'}, async a => ({contents: await (await import('node:fs/promises')).readFile(a.path), loader: 'binary'}));
    }}]
});
