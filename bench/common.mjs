// 計測の共通部分: 引数・配信・Chrome の起動
import fs from 'node:fs';
import http from 'node:http';
import path from 'node:path';
import os from 'node:os';
import puppeteer from 'puppeteer-core';

const args = process.argv.slice(2);
/** --名前 値。既定値が真偽値なら値を取らない */
export const arg = (n, d) => { const i = args.indexOf(`--${n}`); return i < 0 ? d : typeof d === 'boolean' ? true : typeof d === 'number' ? Number(args[i + 1]) : args[i + 1]; };
export const titles = Object.fromEntries(JSON.parse(fs.readFileSync('bench/projects.json')).map(p => [p.id, p.title]));
/** 引数の番号。無ければ手元にある全件 */
export const ids = () => {
    const l = args.filter((a, i) => /^\d+$/.test(a) && !/^--(?!verify|shot|warm|keep|native|electron|check)/.test(args[i - 1] || ''));
    return l.length ? l : Object.keys(titles).filter(id => fs.existsSync(`projects/${id}.sb3`));
};

const types = {'.html': 'text/html', '.js': 'text/javascript', '.wasm': 'application/wasm'};
export const serve = async () => {
    const server = http.createServer((q, s) => {
        const f = path.join('.', path.normalize(decodeURIComponent(q.url.split('?')[0])));
        if (!fs.existsSync(f)) { s.writeHead(404); return s.end(); }
        // 分離されたページでは時計の刻みが 100µs → 5µs になる
        s.writeHead(200, {'content-type': types[path.extname(f)] || 'application/octet-stream', 'cross-origin-opener-policy': 'same-origin', 'cross-origin-embedder-policy': 'require-corp'});
        fs.createReadStream(f).pipe(s);
    });
    await new Promise(r => server.listen(0, r));
    return {base: `http://localhost:${server.address().port}/bench/`, close: () => server.close()};
};
const find = () => {
    if (process.env.CHROME) return process.env.CHROME;
    const d = path.join(os.homedir(), '.cache/puppeteer/chrome');
    const v = fs.readdirSync(d).sort().pop();
    const s = path.join(d, v, fs.readdirSync(path.join(d, v))[0]);
    return path.join(s, 'Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing');
};
/** window: 実際のウィンドウで動かす。画面の更新や GPU の割り当てまで、ふだん見るのと同じになる */
export const launch = ({window = false} = {}) => puppeteer.launch({
    executablePath: find(), headless: !window, protocolTimeout: 180000, ...(window && {defaultViewport: null}),
    args: ['--enable-gpu', '--use-angle=metal', '--ignore-gpu-blocklist', '--autoplay-policy=no-user-gesture-required', '--mute-audio', ...(window ? ['--window-size=1280,1000', '--disable-backgrounding-occluded-windows'] : []), ...(process.env.CHROME_ARGS || '').split(' ').filter(Boolean)]
});

/** Electron の場所。ELECTRON で変えられる */
export const electron = () => process.env.ELECTRON || path.resolve('../scratch-gui/desktop/node_modules/electron/dist', {darwin: 'Electron.app/Contents/MacOS/Electron', win32: 'electron.exe'}[process.platform] || 'electron');
/** native 版の入った Electron の画面を1つ開く。newPage() は、その画面を使い回す */
export const launchNative = async ({show = false} = {}) => {
    const browser = await puppeteer.launch({
        executablePath: electron(), headless: false, protocolTimeout: 180000, defaultViewport: null, ignoreDefaultArgs: true, dumpio: !!process.env.DUMPIO,
        args: ['bench/native-main.cjs', '--remote-debugging-port=0', '--mute-audio', `--user-data-dir=${fs.mkdtempSync(path.join(os.tmpdir(), 'ttw-native-'))}`, ...(process.env.CHROME_ARGS || '').split(' ').filter(Boolean)],
        env: {...process.env, ...(show && {TTW_SHOW: '1'})}
    });
    browser.newPage = async () => { for (let i = 0; i < 200; i++) { const [p] = await browser.pages(); if (p) return Object.assign(p, {close: async () => {}}); await new Promise(f => setTimeout(f, 25)); } throw new Error('Electron の画面が開かない'); };
    return browser;
};
