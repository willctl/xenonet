// electron scripts/capture-window.mjs [--bin <xenolith>] [--out <png>] [--tmp <dir>]
// (xenolith-service, which serves the window, is the one beside --bin)
//
// --check also exercises the window and owner controls against that isolated instance.
// Captures the window for the showcase (docs/showcase/demo-page.png) from a throwaway instance:
// a temp wiki holding only the fictional docs/showcase/weekend-studio.md, served by the Rust
// program (default rust/target/release/xenolith) on a free port, with the window from
// dist/runtime/ui (run `npm run build` first). XENOLITH_HOME and XENOLITH_DIR always point at the
// temp folder, so the capture never reads a real wiki. The Electron window stays hidden and muted.

import { app, BrowserWindow, nativeTheme } from 'electron';
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const args = process.argv.slice(2);
const opt = (n, d) => (args.includes(n) ? args[args.indexOf(n) + 1] : d);
const bin = path.resolve(opt('--bin', path.join(root, 'rust', 'target', 'release', process.platform === 'win32' ? 'xenolith.exe' : 'xenolith')));
const serviceBin = path.join(path.dirname(bin), process.platform === 'win32' ? 'xenolith-service.exe' : 'xenolith-service');
const out = path.resolve(opt('--out', path.join(root, 'docs', 'showcase', 'demo-page.png')));
const tmpBase = path.resolve(opt('--tmp', os.tmpdir()));
const ui = path.join(root, 'dist', 'runtime', 'ui');
// The tray window's size, at 1x, so the renderer's crop lines up.
const WIDTH = 449;
const HEIGHT = 884;

const work = fs.mkdtempSync(path.join(tmpBase, 'xenolith-showcase-'));
const home = path.join(work, 'home');
const wiki = path.join(work, 'wiki');
fs.mkdirSync(path.join(wiki, 'pages'), { recursive: true });
fs.mkdirSync(home);
fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify({ writeMode: 'curated' }));
fs.copyFileSync(path.join(root, 'docs', 'showcase', 'weekend-studio.md'), path.join(wiki, 'pages', 'weekend-studio.md'));

// Drop any inherited XENOLITH_* (a config or log dir override would point outside the temp folder).
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith('XENOLITH_')));
Object.assign(env, { XENOLITH_HOME: home, XENOLITH_DIR: wiki, XENOLITH_UI_DIR: ui });

// The page shows its frontmatter date; in UTC it reads the same on every machine.
process.env.TZ = 'UTC';
app.commandLine.appendSwitch('force-device-scale-factor', '1');
// Electron writes its profile until after it quits, so it gets one reused folder of its own.
app.setPath('userData', path.join(tmpBase, 'xenolith-showcase-electron'));
app.dock?.hide();

let server;

function startServer() {
  const init = spawnSync(bin, ['serve', '--init'], { env, encoding: 'utf8' });
  if (init.status !== 0) throw new Error(`${bin} serve --init failed: ${init.error?.message || init.stderr || init.stdout}`);
  server = spawn(serviceBin, ['serve', '--http', '--port', '0', '--parent-stdin'], { env, stdio: ['pipe', 'ignore', 'pipe'] });
  return new Promise((resolve, reject) => {
    let log = '';
    const timer = setTimeout(() => reject(new Error(`the server did not start:\n${log}`)), 15000);
    server.stderr.on('data', (d) => {
      log += d;
      const m = log.match(/listening on http:\/\/127\.0\.0\.1:([0-9]+)\//);
      if (m) {
        clearTimeout(timer);
        resolve(Number(m[1]));
      }
    });
    server.on('exit', (code) => reject(new Error(`the server exited (${code}):\n${log}`)));
  });
}

/** Stops the server (--parent-stdin: closing stdin is its stop signal; kill is the fallback), then removes the temp wiki. */
async function stop() {
  if (server && server.exitCode === null && server.signalCode === null) {
    const exited = new Promise((r) => server.once('exit', r));
    server.stdin.end();
    const timer = setTimeout(() => server.kill(), 3000);
    await exited;
    clearTimeout(timer);
  }
  fs.rmSync(work, { recursive: true, force: true });
}

async function capture(port) {
  nativeTheme.themeSource = 'dark';
  const win = new BrowserWindow({ width: WIDTH, height: HEIGHT, useContentSize: true, show: false, backgroundColor: '#15161b', webPreferences: { backgroundThrottling: false } });
  win.webContents.setAudioMuted(true);
  const key = JSON.parse(fs.readFileSync(path.join(home, 'runtime', 'owner.key'), 'utf8')).key;
  const base = 'http://127.0.0.1:' + port;
  await win.loadURL(base + '/ui/#/page/weekend-studio');
  const pair = await fetch(base + '/api/pair', {method:'POST',headers:{'X-Xenolith':'ui','X-Xenolith-Owner':key}});
  if (!pair.ok) throw new Error('Cannot create browser code');
  const {code} = await pair.json();
  await win.webContents.executeJavaScript('new Promise((resolve,reject)=>{const timer=setInterval(()=>{const input=document.querySelector("#pair-code");if(input){clearInterval(timer);input.value='+JSON.stringify(code)+';document.querySelector("[data-action=connect]").click();resolve()}},50);setTimeout(()=>{clearInterval(timer);reject(Error("No sign-in screen"))},5000)})');
  // Wait for the page and the service status to render, then for fonts and two frames.
  const ready = `(() => {
    const page = [...document.querySelectorAll('h1')].some((e) => e.textContent.includes('Weekend studio'));
    const pill = document.querySelector('header .pill');
    return page && !!pill && !pill.classList.contains('pill-wait');
  })()`;
  for (let i = 0; !(await win.webContents.executeJavaScript(ready)); i++) {
    if (i > 100) throw new Error('the page did not render');
    await new Promise((r) => setTimeout(r, 100));
  }
  await win.webContents.executeJavaScript('document.fonts.ready.then(() => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r))))');
  await new Promise((r) => setTimeout(r, 500));
  let image = await win.webContents.capturePage();
  if (image.getSize().width !== WIDTH) image = image.resize({ width: WIDTH, height: HEIGHT, quality: 'best' });
  fs.writeFileSync(out, image.toPNG());
  console.log(`captured ${image.getSize().width}x${image.getSize().height} -> ${out}`);
  if (args.includes('--check')) {
    const js = (code) => win.webContents.executeJavaScript(code);
    const waitFor = async (predicate, label) => {
      for (let i = 0; i < 100; i++) {
        if (await js(predicate)) return;
        await new Promise((r) => setTimeout(r, 100));
      }
      throw new Error('Window timed out on ' + label);
    };
    const tab = async (name, selector) => {
      await js("document.querySelector('nav [data-action=" + name + "]').click()");
      await waitFor("document.querySelector('nav .on')?.dataset.action === '" + name + "' && !!document.querySelector('" + selector + "')", name);
    };
    await waitFor("!!document.querySelector('#mineral img')?.naturalWidth", 'SVG logo');
    await js("document.querySelector('#mineral').click()");
    if (await js("!!document.querySelector('dialog[open], [data-action=motion]')")) throw new Error('Unexpected logo controls');
    await tab('pages', '.page-card');
    await tab('ask', '#question');
    await tab('activity', '.filters');
    await js("document.querySelectorAll('.filters button')[3].click()");
    await waitFor("!!document.querySelector('.reflection')", 'session history');
    await js("document.querySelectorAll('.filters button')[4].click()");
    await waitFor("!!document.querySelector('[data-action=guidance]')", 'curator review');
    await js("document.querySelector('[data-action=guidance]').click()");
    await waitFor("!!document.querySelector('.reflection [data-active=true]')", 'enable guidance');
    await js("document.querySelector('[data-action=guidance]').click()");
    await waitFor("!!document.querySelector('[data-action=guidance]') && !document.querySelector('.reflection [data-active=true]')", 'disable guidance');
    await tab('inbox', 'fieldset:not([disabled])');
    await tab('status', '#models');
    for (const width of [320, 390, WIDTH, 820]) {
      win.setContentSize(width, HEIGHT);
      await win.webContents.executeJavaScript('new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r)))');
      const fits = await js(`[...document.querySelectorAll('.location .btn')].every(b => {
        const label = b.querySelector('span');
        return getComputedStyle(label).whiteSpace === 'nowrap' && b.scrollWidth <= b.clientWidth &&
          b.getBoundingClientRect().right <= b.closest('.card').getBoundingClientRect().right;
      })`);
      if (!fits) throw new Error('Address overflow at ' + width);
    }
    win.setContentSize(WIDTH, HEIGHT);
    await js("const q=document.querySelector('#search'); q.value='bridge'; q.dispatchEvent(new Event('input',{bubbles:true}))");
    await waitFor("!!document.querySelector('a.hit.selected mark')", 'search');
    await js("document.querySelector('a.hit').click()");
    await waitFor(ready, 'search result');
    // The key comes only from this test service. A fresh navigation simulates
    // the tray, and the window must remove its fragment before it renders.
    await tab('status','[data-action=sign-out]');
    await js("document.querySelector('[data-action=sign-out]').click()");
    await waitFor("!!document.querySelector('#pair-code')", 'sign out');
    await win.loadURL('about:blank');
    await win.loadURL('http://127.0.0.1:' + port + '/ui/#owner=' + key);
    await waitFor("location.hash === '#/library' && !!document.querySelector('.page-card')", 'tray session');
    await tab('inbox', 'fieldset:not([disabled]) [data-action=settings]');
    await js("document.querySelector('.filing-settings').open=true; document.querySelector('[data-action=settings]').click()");
    await waitFor("document.querySelector('main').textContent.includes('Change approval · manual')", 'manual approvals');
    await tab('status', '#forget');
    await js("document.querySelector('#forget').value='lake trail'; document.querySelector('[data-action=find]').click()");
    await waitFor("!!document.querySelector('[data-action=redact]')", 'redaction preview');
    console.log('Window checks passed for navigation, search, logo, browser pairing, sign-out and owner actions.');
  }
  win.destroy();
}

app.on('window-all-closed', () => {});
app
  .whenReady()
  .then(startServer)
  .then(capture)
  .catch((e) => {
    console.error(String(e?.stack || e));
    process.exitCode = 1;
  })
  .finally(() => stop().finally(() => (process.exitCode ? app.exit(1) : app.quit())));
