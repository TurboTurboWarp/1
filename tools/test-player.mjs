// 再生画面の動作確認 (実際の Chrome で操作する): node tools/test-player.mjs [id...]
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {spawn} from 'node:child_process';
import puppeteer from 'puppeteer-core';
import {zip} from '../web/sb3.js';

const PORT = 8123, out = 'bench/out';
fs.mkdirSync(out, {recursive: true});
const lit = x => [1, [10, String(x)]], v = n => [3, [12, n, n], [10, '']], r = id => [3, id, [10, '']], b = id => [2, id];
const B = (opcode, next, inputs = {}, fields = {}, topLevel = false) => ({opcode, next, parent: null, inputs, fields, shadow: false, topLevel, ...(topLevel ? {x: 0, y: 0} : {})});
const F = n => [n, n];
const blocks = {
    a: B('event_whenflagclicked', 'a1', {}, {}, true), a1: B('data_deletealloflist', 'a2', {}, {LIST: F('log')}), a2: B('sensing_askandwait', 'a3', {QUESTION: lit('名前は?')}),
    a3: B('data_addtolist', 'a4', {ITEM: r('a3r')}, {LIST: F('log')}), a3r: B('sensing_answer', null), a4: B('data_showvariable', 'a5', {}, {VARIABLE: F('hidden')}),
    a5: B('control_forever', null, {SUBSTACK: b('a6')}), a6: B('data_setvariableto', 'a7', {VALUE: r('a6m')}, {VARIABLE: F('double')}), a6m: B('operator_multiply', null, {NUM1: v('slide'), NUM2: lit(2)}),
    a7: B('motion_gotoxy', null, {X: r('mx'), Y: r('my')}), mx: B('sensing_mousex', null), my: B('sensing_mousey', null),
    k: B('event_whenkeypressed', 'k1', {}, {KEY_OPTION: ['a', null]}, true), k1: B('data_addtolist', null, {ITEM: lit('key a')}, {LIST: F('log')}),
    c: B('event_whenthisspriteclicked', 'c1', {}, {}, true), c1: B('data_addtolist', null, {ITEM: lit('click')}, {LIST: F('log')})
};
const svg = '<svg xmlns="http://www.w3.org/2000/svg" width="40" height="40" viewBox="0 0 40 40"><rect width="40" height="40" fill="#2f6fde"/></svg>';
const mon = (id, mode, x, y, o = {}) => ({id, mode, opcode: mode === 'list' ? 'data_listcontents' : 'data_variable', params: {}, spriteName: null, value: 0, width: 0, height: 0, x, y, visible: true, sliderMin: 0, sliderMax: 100, isDiscrete: true, ...o});
const base = {lists: {}, broadcasts: {}, comments: {}, currentCostume: 0, sounds: [], volume: 100};
const project = {
    targets: [
        {...base, isStage: true, name: 'Stage', layerOrder: 0, blocks: {}, variables: {slide: ['slide', 10], double: ['double', 0], hidden: ['hidden', 'x']}, lists: {log: ['log', []]}, costumes: [{name: 'b', assetId: 'w', dataFormat: 'svg', md5ext: 'w.svg', rotationCenterX: 0, rotationCenterY: 0}]},
        {...base, isStage: false, name: 'S', layerOrder: 1, blocks, variables: {}, costumes: [{name: 'c', assetId: 'c', dataFormat: 'svg', md5ext: 'c.svg', rotationCenterX: 20, rotationCenterY: 20}], x: 0, y: 0, size: 100, direction: 90, visible: true, draggable: false, rotationStyle: 'all around'}
    ],
    monitors: [mon('slide', 'slider', 5, 5), mon('double', 'large', 150, 5), mon('log', 'list', 5, 60, {width: 120, height: 150}), mon('x', 'default', 5, 230, {id: 'S_xposition', opcode: 'motion_xposition', spriteName: 'S'})],
    meta: {semver: '3.0.0'}
};
const enc = s => new TextEncoder().encode(s);
fs.writeFileSync(`${out}/player-test.sb3`, await zip(new Map([['project.json', enc(JSON.stringify(project))], ['c.svg', enc(svg)], ['w.svg', enc(svg.replace('#2f6fde', '#ffffff'))]])));

const server = spawn('node', ['tools/serve.mjs', PORT], {stdio: 'ignore'});
const d = path.join(os.homedir(), '.cache/puppeteer/chrome'), ver = fs.existsSync(d) ? fs.readdirSync(d).sort().pop() : '';
const exe = process.env.CHROME || path.join(d, ver, fs.readdirSync(path.join(d, ver))[0], 'Google Chrome for Testing.app/Contents/MacOS/Google Chrome for Testing');
const browser = await puppeteer.launch({executablePath: exe, headless: true, args: ['--enable-gpu', '--use-angle=metal', '--ignore-gpu-blocklist']});
let bad = 0;
const ok = (name, c, more = '') => { if (!c) bad++; console.log(`${c ? 'ok  ' : 'NG  '} ${name} ${c ? '' : more}`); };
const wait = ms => new Promise(f => setTimeout(f, ms));
try {
    await wait(300);
    const page = await browser.newPage();
    await page.setViewport({width: 1000, height: 860});
    const errors = [];
    page.on('pageerror', e => errors.push(e.message)); page.on('console', m => { if (m.type() === 'error') errors.push(m.text()); });
    const url = `http://localhost:${PORT}/web/`;
    const open = async f => { await (await page.$('#file')).uploadFile(f); await page.waitForFunction('!document.getElementById("start").hidden || /読み込めません/.test(document.getElementById("note").textContent)', {timeout: 60000}); };
    const text = s => page.$$eval(s, l => l.map(e => e.textContent));
    await page.goto(url);
    await open(`${out}/player-test.sb3`);
    ok('読み込み', await page.$eval('#start', e => !e.hidden), (await text('#note')).join());
    await page.click('#start'); await wait(300);
    ok('質問が出る', await page.$eval('#ask', e => !e.hidden && e.querySelector('input') === document.activeElement));
    await page.keyboard.type('はなこ'); await page.keyboard.press('Enter'); await wait(300);
    ok('質問が閉じる', await page.$eval('#ask', e => e.hidden));
    await page.keyboard.press('a'); await wait(200);
    const box = await (await page.$('canvas')).boundingBox();
    const at = (x, y) => [box.x + box.width * (x / 480 + .5), box.y + box.height * (.5 - y / 360)];
    await page.mouse.move(...at(100, -50)); await wait(200);
    await page.mouse.down(); await wait(100); await page.mouse.up(); await wait(200);
    const cells = await text('.row .cell');
    ok('答え・キー・クリック', cells.join() === 'はなこ,key a,click', cells.join());
    ok('x座標のモニター', (await text('.mon.default .val'))[0] === '100', (await text('.mon.default .val')).join());
    ok('スライダーの初期値', (await text('.mon.large .val'))[0] === '20', (await text('.mon.large .val'))[0]);
    await page.focus('.mon input[type=range]'); await page.keyboard.press('ArrowRight'); await wait(200);
    ok('スライダーの操作', (await text('.mon.large .val'))[0] === '22', (await text('.mon.large .val'))[0]);
    ok('表示ブロックで現れる変数', (await text('.mon.default .name')).includes('hidden'));
    await page.screenshot({path: `${out}/player-test.png`});
    const px = await page.evaluate(() => { const c = document.querySelector('canvas'); return c.width / c.clientWidth; });
    ok('描画の解像度', px >= .99, px);
    await page.click('#halt'); await wait(100);
    fs.writeFileSync(`${out}/broken.sb3`, 'not a zip');
    await open(`${out}/broken.sb3`);
    ok('壊れたファイル', /ZIP/.test((await text('#note'))[0]));
    ok('ページのエラー', errors.filter(e => !/ZIP/.test(e)).length === 0, errors.join(' | '));
    for (const id of process.argv.slice(2)) {
        errors.length = 0;
        await open(`projects/${id}.sb3`);
        await page.click('#start'); await wait(4000);
        console.log(`     ${id} ${(await text('#info'))[0]} ${errors.slice(0, 2).join(' | ')}`);
        await page.screenshot({path: `${out}/player-${id}.png`});
    }
    await page.setViewport({width: 380, height: 760}); await wait(200);
    ok('狭い画面で横にはみ出さない', await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    await page.screenshot({path: `${out}/player-narrow.png`});
} finally { await browser.close(); server.kill(); }
process.exitCode = bad ? 1 : 0;
