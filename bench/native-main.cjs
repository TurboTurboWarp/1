// native 版を計測・検証するための、最小の Electron の画面。contextIsolation のまま、配信元のページを開く
const {app, BrowserWindow} = require('electron');
const path = require('node:path');
const url = process.env.TTW_URL || 'about:blank';
app.commandLine.appendSwitch('ignore-gpu-blocklist');
app.commandLine.appendSwitch('autoplay-policy', 'no-user-gesture-required');
app.whenReady().then(() => {
    const w = new BrowserWindow({
        width: 1000, height: 800, show: !!process.env.TTW_SHOW,
        webPreferences: {contextIsolation: true, sandbox: false, nodeIntegration: false, backgroundThrottling: false, preload: path.join(__dirname, 'native-preload.cjs')}
    });
    w.loadURL(url);
});
app.on('render-process-gone', (_, w, d) => console.error('画面のプロセスが落ちた', JSON.stringify(d)));
app.on('window-all-closed', () => app.quit());
