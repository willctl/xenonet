// The window: the safe Markdown renderer, and the /ui + /api endpoints of the server (static files
// with CSP, JSON API, the pause guard, and the same Host/Origin refusals as /mcp), against a temp
// wiki.

import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import assert from 'node:assert/strict';
import { spawn, execFileSync, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { after, before, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { srv, rustBin } from './impl.mjs';

const repo = fileURLToPath(new URL('..', import.meta.url));
const dist = path.join(repo, 'dist', 'runtime');
if (!fs.existsSync(path.join(dist, 'ui', 'app.js'))) throw new Error('Run `npm run build` first.');

// Markdown and search tests live beside the Rust renderer in ui/src/markdown.rs.
describe('the /ui and /api endpoints', { timeout: 60_000 }, () => {
  let tmp;
  let wikiDir;
  let server;
  let port;
  before(async () => {
    tmp = fs.realpathSync.native(await fsp.mkdtemp(path.join(os.tmpdir(), 'xenolith-ui-')));
    wikiDir = path.join(tmp, 'wiki');
    const home = path.join(tmp, 'home');
    fs.mkdirSync(path.join(wikiDir, 'pages'), { recursive: true });
    fs.mkdirSync(home, { recursive: true });
    fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify({ writeMode: 'curated' }));
    const page = (slug, title, type, body) =>
      fs.writeFileSync(path.join(wikiDir, 'pages', `${slug}.md`), `---\ntitle: ${title}\ntype: ${type}\nsummary: About ${title}\ntags: ["t1"]\nupdated: 2026-10-02T10:00:00-05:00\nupdated_by: curator\n---\n\n# ${title}\n\n${body}\n`);
    page('alpha', 'Alpha', 'project', 'Links to [[beta]] and [[ghost]]. The tray logon task lives here.');
    page('beta', 'Beta', 'reference', 'Plain page.\n\n<!-- curator batch x -->');
    fs.mkdirSync(path.join(wikiDir, '.history', 'pages', 'alpha'), { recursive: true });
    fs.writeFileSync(path.join(wikiDir, '.history', 'pages', 'alpha', '2026-10-01_14-53-26-523.md'), 'old');
    const d = new Date();
    const date = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
    fs.mkdirSync(path.join(wikiDir, 'log', date.slice(0, 4)), { recursive: true });
    fs.writeFileSync(path.join(wikiDir, 'log', date.slice(0, 4), `${date}.md`), `# ${date}\n\n## 09:00 · codex · Did a thing\n\ntags: x\n\nBody about [[alpha]].\n`);
    const env = { ...process.env, XENOLITH_DIR: wikiDir, XENOLITH_HOME: home };
    delete env.XENOLITH_WRITE_MODE;
    server = spawn(...srv('--http', '--port', '0', '--parent-stdin'), { env, stdio: ['pipe', 'pipe', 'pipe'] });
    port = await new Promise((resolve, reject) => {
      let err = '';
      server.stderr.on('data', (c) => {
        err += c;
        const m = err.match(/127\.0\.0\.1:(\d+)\/mcp/);
        if (m) resolve(Number(m[1]));
      });
      server.on('exit', () => reject(new Error(err)));
    });
  });
  after(async () => {
    server?.kill();
    await fsp.rm(tmp, { recursive: true, force: true, maxRetries: 5 }).catch(() => {});
  });

  const owner = () => ({ 'X-Xenolith-Owner': JSON.parse(fs.readFileSync(path.join(tmp, 'home', 'runtime', 'owner.key'))).key });
  const req = (method, p, { signed = true, headers = {}, body } = {}) =>
    new Promise((resolve, reject) => {
      const r = http.request({ host: '127.0.0.1', port, path: p, method, headers: { Host: `127.0.0.1:${port}`, ...(signed ? owner() : {}), ...headers } }, (res) => {
        let text = '';
        res.setEncoding('utf8');
        res.on('data', (c) => (text += c));
        res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, text, json: /json/.test(res.headers['content-type'] || '') ? JSON.parse(text) : null }));
      });
      r.on('error', reject);
      if (body !== undefined) r.write(typeof body === 'string' ? body : JSON.stringify(body));
      r.end();
    });

  test('no implicit loopback access, single-use browser pairing and logout', async () => {
    const anon = {signed:false, headers:{'X-Xenolith':'ui'}};
    for(const url of ['/status','/health','/api/pages','/api/status','/api/held']){
      assert.equal((await req('GET',url,anon)).status,401,url);
      assert.equal((await req('GET',url,{headers:{'X-Xenolith-Owner':'wrong'}})).status,401);
    }
    assert.equal((await req('POST','/mcp',anon)).status,401);
    assert.equal((await req('POST','/api/pair',anon)).status,401);
    const env = {...process.env,XENOLITH_HOME:path.join(tmp,'home'),XENOLITH_DIR:wikiDir};
    const code=execFileSync(rustBin(),['pair'],{env,encoding:'utf8',stdio:['ignore','pipe','pipe']}).trim();
    const connect = () => req('POST','/api/connect',{...anon,body:{code}});
    const attempts=await Promise.all([connect(),connect()]);
    assert.deepEqual(attempts.map(r=>r.status).sort(),[200,401]);
    const session=attempts.find(r=>r.status===200).json.session;
    const browser={signed:false,headers:{'X-Xenolith-Session':session,'X-Xenolith':'ui'}};
    assert.equal((await req('GET','/api/pages',browser)).status,200);
    assert.equal((await req('POST','/api/pair',browser)).status,403);
    assert.equal((await req('POST','/mcp',browser)).status,401);
    assert.equal((await req('POST','/api/disconnect',browser)).status,200);
    assert.equal((await req('GET','/api/pages',browser)).status,401);
  });

  test('stdio requires enrollment and rejects a missing or replaced key', () => {
    const home=path.join(tmp,'fresh');
    const env={...process.env,XENOLITH_HOME:home,XENOLITH_DIR:path.join(tmp,'fresh-wiki')};
    const start=()=>spawnSync(rustBin(),['serve'],{env,input:''}).status;
    assert.equal(start(),1);
    execFileSync(rustBin(),['serve','--init'],{env});
    assert.equal(start(),0);
    fs.writeFileSync(path.join(home,'client.key'),'0'.repeat(64));
    assert.equal(start(),1);
    fs.unlinkSync(path.join(home,'client.key'));
    assert.equal(start(),1);
  });

  test('curator review is private and accepts only fixed guidance', async () => {
    const path='/api/reflection';
    assert.equal((await req('GET',path,{signed:false})).status,401);
    const headers={'X-Xenolith':'ui'};
    const choice = (id,enable) => req('POST',path,{headers,body:{id,enable}});
    assert.equal((await choice('new prompt',true)).status,400);
    assert.equal((await choice('repeat',true)).status,200);
    assert.ok((await req('GET',path)).json.rules.find(r=>r.id==='repeat').enabled);
    assert.equal((await choice('repeat',false)).status,200);
    assert.equal((await req('GET',path)).json.rules.find(r=>r.id==='repeat').enabled,false);
  });

  test('static app: index, bundle and icon, with CSP; nothing outside ui/', async () => {
    assert.equal((await req('GET', '/ui')).status, 308);
    const index = await req('GET', '/ui/');
    assert.equal(index.status, 200);
    assert.match(index.headers['content-type'], /^text\/html/);
    assert.match(index.headers['content-security-policy'], /script-src 'self'/);
    assert.match(index.headers['content-security-policy'], /frame-ancestors 'none'/);
    assert.equal(index.headers['x-content-type-options'], 'nosniff');
    assert.match(index.text, /<title>Xenolith<\/title>/);
    const js = await req('GET', '/ui/app.js');
    assert.equal(js.status, 200);
    assert.match(js.headers['content-type'], /^text\/javascript/);
    assert.match(index.text, /type="module"/);
    assert.match(index.headers['content-security-policy'], /'wasm-unsafe-eval'/);
    assert.ok(!index.headers['content-security-policy'].includes("'unsafe-eval'"));
    const wasm = await req('GET', '/ui/app_bg.wasm');
    assert.equal(wasm.status, 200);
    assert.equal(wasm.headers['content-type'], 'application/wasm');
    assert.equal(wasm.text.slice(0, 4), '\0asm');
    assert.equal((await req('GET', '/ui/app.css')).status, 200);
    assert.match((await req('GET', '/ui/icon.svg')).headers['content-type'], /image\/svg\+xml/);
    for (const p of ['/ui/..%2fserver.mjs', '/ui/..%5cserver.mjs', '/ui/%2e%2e/server.mjs', '/ui/.hidden', '/ui/nope.js']) {
      assert.equal((await req('GET', p)).status, 404, p);
    }
    assert.equal((await req('POST', '/ui/')).status, 405);
  });

  test('the same Host and Origin refusals as /mcp', async () => {
    assert.equal((await req('GET', '/ui/', { headers: { Host: 'evil.example' } })).status, 403);
    assert.equal((await req('GET', '/api/pages', { headers: { Host: `attacker.test:${port}` } })).status, 403);
    assert.equal((await req('GET', '/api/pages', { headers: { Origin: 'https://evil.example' } })).status, 403);
    assert.equal((await req('GET', '/api/pages', { headers: { Origin: `http://127.0.0.1:${port}` } })).status, 200);
    // Lookalikes are not this machine: matching must be exact, never a prefix.
    for (const Host of [`localhost.evil.example:${port}`, `127.0.0.1.nip.io:${port}`, `127.0.0.1:${port + 1}`, '127.0.0.1']) {
      assert.equal((await req('GET', '/api/pages', { headers: { Host } })).status, 403, Host);
    }
    for (const Origin of ['null', 'http://127.0.0.1.evil.example', `https://localhost.evil.example:${port}`]) {
      assert.equal((await req('GET', '/api/pages', { headers: { Origin } })).status, 403, Origin);
    }
    for (const Origin of [`http://127.0.0.1:${port + 1}`, `https://127.0.0.1:${port}`, `http://localhost:${port}`, 'http://127.0.0.1']) {
      assert.equal((await req('GET', '/api/pages', { headers: { Origin } })).status, 403, `another local origin: ${Origin}`);
      assert.equal((await req('POST', '/api/curator', { headers: { Origin, 'X-Xenolith': 'ui' }, body: { paused: true } })).status, 403, `mutation from ${Origin}`);
    }
    assert.equal((await req('GET', '/api/pages', { headers: { Host: `localhost:${port}`, Origin: `http://localhost:${port}` } })).status, 200);
    // What a browser says another site's page sent (an <img> needs no CORS approval) is refused.
    for (const site of ['cross-site', 'same-site']) assert.equal((await req('GET', '/api/held', { headers: { 'Sec-Fetch-Site': site } })).status, 403, site);
    for (const site of ['same-origin', 'none']) assert.equal((await req('GET', '/api/pages', { headers: { 'Sec-Fetch-Site': site } })).status, 200, site);
  });

  test('pages, a page with links, backlinks and history, search, activity, a log day', async () => {
    const pages = (await req('GET', '/api/pages')).json.pages;
    assert.deepEqual(pages.map((p) => p.slug).sort(), ['alpha', 'beta']);
    assert.deepEqual(Object.keys(pages[0]).sort(), ['created', 'slug', 'summary', 'tags', 'time', 'title', 'type', 'updated', 'updatedBy', 'words'].sort());
    const alpha = (await req('GET', '/api/page?slug=alpha')).json;
    assert.equal(alpha.title, 'Alpha');
    assert.equal(alpha.updatedBy, 'curator');
    assert.deepEqual(alpha.links, [{ slug: 'beta', exists: true, title: 'Beta' }, { slug: 'ghost', exists: false, title: 'ghost' }]);
    assert.equal(alpha.history.length, 1);
    assert.match(alpha.path, /\/wiki\/pages\/alpha\.md$/);
    const beta = (await req('GET', '/api/page?slug=beta')).json;
    assert.deepEqual(beta.backlinks, [{ slug: 'alpha', title: 'Alpha', type: 'project' }]);
    assert.ok(!beta.body.includes('<!--'), 'curator markers are stripped');
    assert.equal((await req('GET', '/api/page?slug=ghost')).status, 404);
    assert.equal((await req('GET', '/api/page?slug=..%2Fx')).status, 400);
    const s = (await req('GET', '/api/search?q=tray%20logon')).json;
    assert.deepEqual(s.terms, ['tray', 'logon']);
    assert.equal(s.results[0].target, 'alpha');
    assert.deepEqual((await req('GET', '/api/search?q=')).json.results, []);
    const act = (await req('GET', '/api/activity?days=3')).json.days;
    assert.equal(act[0].entries[0].title, 'Did a thing');
    assert.deepEqual(act[0].entries[0].pages, ['alpha']);
    assert.equal((await req('GET', `/api/log?date=${act[0].date}`)).json.entries.length, 1);
    assert.equal((await req('GET', '/api/log?date=1999-01-01')).status, 404);
    assert.equal((await req('GET', '/api/log?date=nope')).status, 400);
    // Digits from another script are not a date (Unicode \d once let them through to a byte slice: 500).
    assert.equal((await req('GET', `/api/log?date=${encodeURIComponent('१२३४-०१-०१')}`)).status, 400);
    assert.equal((await req('GET', '/api/nope')).status, 404);
  });

  test('inbox shows a note queued over MCP; status; pausing needs POST, JSON and the X-Xenolith header', async () => {
    const client = new Client({ name: 'ui-test', version: '1' });
    await client.connect(new StreamableHTTPClientTransport(new URL(`http://127.0.0.1:${port}/mcp`), {requestInit:{headers:owner()}}));
    await client.callTool({ name: 'context_log', arguments: { app: 'ui-test', title: 'Queued for the window', body: 'body', pages: ['alpha'] } });
    await client.close();
    const box = (await req('GET', '/api/inbox')).json;
    assert.equal(box.notes.length, 1);
    assert.equal(box.notes[0].title, 'Queued for the window');
    assert.equal(box.notes[0].status, 'pending');
    assert.equal(box.paused, false);
    assert.equal((await req('GET', '/api/status')).json.queue.pending, 1);

    assert.equal((await req('GET', '/api/curator')).status, 405);
    assert.equal((await req('POST', '/api/curator', { body: { paused: true } })).status, 403, 'no X-Xenolith header');
    assert.equal((await req('POST', '/api/curator', { headers: { 'X-Xenolith': '1', 'Content-Type': 'application/json' }, body: { paused: true } })).status, 403, 'only the exact value');
    assert.ok(!fs.existsSync(path.join(wikiDir, '.curator', 'paused')), 'a refused request changes nothing');
    assert.equal((await req('POST', '/api/curator', { headers: { 'X-Xenolith': 'ui', Origin: 'https://evil.example' }, body: { paused: true } })).status, 403);
    assert.equal((await req('POST', '/api/curator', { headers: { 'X-Xenolith': 'ui' }, body: 'not json' })).status, 400);
    const r = await req('POST', '/api/curator', { headers: { 'X-Xenolith': 'ui', 'Content-Type': 'application/json' }, body: { paused: true } });
    assert.deepEqual(r.json, { paused: true });
    assert.ok(fs.existsSync(path.join(wikiDir, '.curator', 'paused')));
    assert.equal((await req('GET', '/api/status')).json.curator.paused, true);
    assert.deepEqual((await req('POST', '/api/curator', { headers: { 'X-Xenolith': 'ui' }, body: { paused: false } })).json, { paused: false });
    assert.ok(!fs.existsSync(path.join(wikiDir, '.curator', 'paused')));
  });
});
