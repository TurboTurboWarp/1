// 再生画面を手元で開く: node tools/serve.mjs [ポート] → http://localhost:8080/web/
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
const port = +process.argv[2] || 8080, root = path.resolve(import.meta.dirname, '..');
const types = {'.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.wasm': 'application/wasm'};
// 公開してよいものだけを配る
const allowed = /^\/(web|dist)\//;
http.createServer((q, s) => {
    let p = path.posix.normalize(decodeURIComponent(q.url.split('?')[0]));
    if (p === '/' || p === '/web') { s.writeHead(302, {location: '/web/'}); return s.end(); }
    if (p.endsWith('/')) p += 'index.html';
    const f = path.join(root, p);
    if (!allowed.test(p) || !fs.existsSync(f) || !fs.statSync(f).isFile()) { s.writeHead(404); return s.end('not found'); }
    s.writeHead(200, {'content-type': types[path.extname(f)] || 'application/octet-stream', 'cache-control': 'no-cache'});
    fs.createReadStream(f).pipe(s);
}).listen(port, '127.0.0.1', () => console.log(`http://localhost:${port}/web/`));
