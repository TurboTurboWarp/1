// TurboWarp公式ソース (package-lock.json の版) をブラウザ用に束ねる → bench/out/reference.js
import esbuild from 'esbuild';
import fs from 'node:fs';
import path from 'node:path';

const loaders = {
    name: 'webpack-loaders',
    setup (b) {
        b.onResolve({filter: /!/}, a => {
            const parts = a.path.split('!');
            const file = parts.pop();
            const kind = parts.join('!');
            if (/plain-text|worker/.test(kind)) return {path: a.path, namespace: 'empty'};
            const p = file.startsWith('.') ? path.join(a.resolveDir, file) : path.join('node_modules', file);
            return {path: path.resolve(p), namespace: /raw|text/.test(kind) ? 'rawtext' : 'binary'};
        });
        b.onLoad({filter: /.*/, namespace: 'empty'}, () => ({contents: 'module.exports = "";'}));
        b.onLoad({filter: /.*/, namespace: 'rawtext'}, a => ({contents: fs.readFileSync(a.path), loader: 'text'}));
        b.onLoad({filter: /.*/, namespace: 'binary'}, a => ({contents: fs.readFileSync(a.path), loader: 'binary'}));
        // uid() は Math.random を消費するので、乱数列を揃えるため連番にする
        b.onLoad({filter: /scratch-vm\/src\/util\/uid\.js$/}, () => ({contents: 'let n = 0; module.exports = () => "uid" + (++n);'}));
    }
};
await esbuild.build({
    entryPoints: ['bench/reference/entry.js'], bundle: true, outfile: 'bench/out/reference.js', minify: true,
    plugins: [loaders], define: {'process.env.NODE_ENV': '"production"', global: 'window'}, logLevel: 'warning',
    alias: {buffer: 'buffer', events: 'events'}, loader: {'.vert': 'text', '.frag': 'text', '.mp3': 'binary', '.wav': 'binary', '.woff2': 'dataurl', '.ttf': 'binary'}
});
