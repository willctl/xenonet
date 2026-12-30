import { enrollTest, testOwner } from './impl.mjs';
// Bearer tokens with ctx:* scopes (the Rust programs only): the HTTP service as an OAuth 2.1
// resource server the way MCP's authorization spec has it (resource metadata, 401 and 403
// challenges), XENOLITH_TOKEN for stdio, and the token commands. A token is a grant: a Biscuit
// rooted at this Xenolith's token root, which only the running service holds, so only it mints. A
// token reaches the lower of what it asks (its scopes) and what its subject is granted, never past
// its Biscuit's rights, and nothing by default.

import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import https from 'node:https';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { after, before, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { rustBin, serviceBin, srv, srvT, startService } from './impl.mjs';

const repo = fileURLToPath(new URL('..', import.meta.url));
const runtime = path.join(repo, 'dist', 'runtime');
const tmp = await fsp.mkdtemp(path.join(os.tmpdir(), 'xenolith-tokens-'));
after(() => fsp.rm(tmp, { recursive: true, force: true, maxRetries: 5 }).catch(() => {}));

let n = 0;
function makeEnv({ access } = {}) {
  const dir = path.join(tmp, `case-${++n}`);
  const wikiDir = path.join(dir, 'wiki');
  const home = path.join(dir, 'home');
  fs.mkdirSync(home, { recursive: true });
  fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify({ writeMode: 'curated' }));
  if (access) fs.writeFileSync(path.join(home, 'access.json'), JSON.stringify(access));
  const env = { ...process.env, XENOLITH_DIR: wikiDir, XENOLITH_HOME: home };
  enrollTest(env);
  delete env.XENOLITH_WRITE_MODE;
  delete env.XENOLITH_TOKEN;
  return { dir, wikiDir, home, env };
}

function cli(env, ...args) {
  const r = spawnSync(rustBin(), args, { env, encoding: 'utf8' });
  return { code: r.status, out: r.stdout, err: r.stderr };
}

/** A file only you may read: mode 0600, or on Windows an ACL of its own (nothing inherited) that
 * names no group of other users. */
function ownerOnly(file) {
  if (process.platform !== 'win32') {
    assert.equal(fs.statSync(file).mode & 0o777, 0o600, `${file} is readable by you alone`);
    return;
  }
  const acl = spawnSync('icacls', [file], { encoding: 'utf8' });
  assert.equal(acl.status, 0, acl.stderr);
  assert.doesNotMatch(acl.stdout, /\(I\)/, `${file} inherits nothing:\n${acl.stdout}`);
  assert.doesNotMatch(acl.stdout, /Everyone|BUILTIN\\Users|Authenticated Users|INTERACTIVE/i, `${file} names no other users:\n${acl.stdout}`);
}

function startHttp(env) {
  return new Promise((resolve, reject) => {
    const proc = spawn(...srv('--http', '--port', '0', '--parent-stdin'), { env, stdio: ['pipe', 'pipe', 'pipe'] });
    let err = '';
    const timer = setTimeout(() => reject(new Error(`server did not start:\n${err}`)), 10_000);
    proc.stderr.setEncoding('utf8');
    proc.stderr.on('data', (d) => {
      err += d;
      const m = err.match(/listening on (http:\/\/127\.0\.0\.1:(\d+)\/mcp)/);
      if (m) {
        clearTimeout(timer);
        resolve({ proc, url: m[1], port: Number(m[2]) });
      }
    });
    proc.on('exit', (code) => reject(new Error(`server exited ${code}:\n${err}`)));
  });
}

function request(port, { method = 'POST', path: p = '/mcp', headers = {}, body } = {}) {
  return new Promise((resolve, reject) => {
    const data = body === undefined ? undefined : typeof body === 'string' ? body : JSON.stringify(body);
    const req = http.request(
      { host: '127.0.0.1', port, method, path: p, headers: { ...(data ? { 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream' } : {}), ...headers } },
      (res) => {
        let text = '';
        res.setEncoding('utf8');
        res.on('data', (d) => (text += d));
        res.on('end', () => {
          let json;
          try {
            json = JSON.parse(text);
          } catch {}
          resolve({ status: res.statusCode, headers: res.headers, text, json });
        });
      },
    );
    req.on('error', reject);
    if (data) req.write(data);
    req.end();
  });
}

const toolCall = (name, args) => ({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name, arguments: args } });
const bearer = (t) => ({ Authorization: `Bearer ${t}` });
const textOf = (r) => r.json?.result?.content?.map((c) => c.text).join('\n') ?? '';

async function httpClient(url, token) {
  const c = new Client({ name: 'token-test', version: '1.0.0' });
  await c.connect(new StreamableHTTPClientTransport(new URL(url), { requestInit: { headers: token ? bearer(token) : {} } }));
  return c;
}

async function call(client, name, args) {
  const r = await client.callTool({ name, arguments: args });
  return { text: r.content.map((c) => c.text).join('\n'), isError: Boolean(r.isError) };
}

describe('tokens over HTTP', { timeout: 60_000 }, () => {
  let E;
  let server;
  let reader; // ctx:read on project:atlas, granted read there
  let writer; // asks ctx:write everywhere, granted append on its own space only
  before(async () => {
    E = makeEnv();
    for (const [space, title] of [['project:atlas', 'Atlas runs on Postgres 17'], [null, 'This machine has a home lab']]) {
      const c = new Client({ name: 'setup', version: '1' });
      await c.connect(new StdioClientTransport({ ...srvT(), env: E.env, stderr: 'pipe' }));
      await c.callTool({ name: 'context_log', arguments: { app: 'setup', title, body: 'x', ...(space ? { space } : {}) } });
      await c.close();
    }
    server = await startHttp(E.env);
    assert.equal(cli(E.env, 'grant', 'client:reader', 'ctx:read:project:atlas').code, 0);
    reader = JSON.parse(cli(E.env, 'token', 'create', 'client:reader', '--json').out).token;
    assert.equal(cli(E.env, 'grant', 'actor:hermes', 'ctx:append:by:hermes').code, 0);
    writer = JSON.parse(cli(E.env, 'token', 'create', 'actor:hermes', '--scope', 'ctx:write', '--json').out).token;
  });
  after(() => server?.proc.kill());

  test('remote configure keeps the grant private and refuses other destinations', () => {
    const { env, home } = makeEnv();
    const configure = (url, input = reader) => spawnSync(rustBin(), ['remote', 'configure', url], { env, input, encoding: 'utf8' });
    const profile = path.join(home, 'remote.json');
    assert.equal(cli(env, 'remote', 'serve').code, 1);
    const url = 'https://memory.example/context/mcp';
    const saved = configure(url);
    assert.equal(saved.status, 0);
    assert.equal(saved.stdout + saved.stderr, '');
    ownerOnly(profile);
    for (const bad of ['http://memory.example/mcp', 'https://user@memory.example/mcp', url + '?token=x', url + '#x', 'https://memory.example/api', 'https://{a,b}.example/mcp']) {
      assert.equal(configure(bad).status, 1);
    }
    assert.equal(configure(url, 'xenolith_grant_bad"').status, 1);
    assert.equal(JSON.parse(fs.readFileSync(profile)).url, url);
  });

  test('direct HTTPS pairs a browser and a remote app without local privileges', {skip: process.platform !== 'linux'}, async () => {
    const {env,home,dir}=makeEnv();
    const cert=path.join(dir,'chain.pem'), key=path.join(dir,'key.pem');
    const created=spawnSync('openssl',['req','-x509','-newkey','rsa:2048','-nodes','-days','1','-subj','/CN=localhost',
      '-addext','subjectAltName=IP:127.0.0.1','-keyout',key,'-out',cert]);
    assert.equal(created.status,0);
    const probe=http.createServer();
    await new Promise(resolve=>probe.listen(0,'127.0.0.1',resolve));
    const port=probe.address().port;
    await new Promise(resolve=>probe.close(resolve));
    const host='127.0.0.1',listen=host+':'+port, origin='https://'+listen;
    const config=path.join(home,'config.json');
    fs.writeFileSync(config,JSON.stringify({browserSessionHours:336,https:{host,listen,cert,key}}));
    const ca=fs.readFileSync(cert);
    const api=(path,headers={},body)=>new Promise((resolve,reject)=>{
      const q=https.request(origin+path,{ca,agent:false,method:body?'POST':'GET',
        headers:{'X-Xenolith':'ui',Origin:origin,'Content-Type':'application/json',...headers}},res=>{
        let text='';
        res.setEncoding('utf8');
        res.on('data',chunk=>text+=chunk);
        res.on('end',()=>resolve({status:res.statusCode,cookies:res.headers["set-cookie"],json:res.headers['content-type']?.includes('json')?JSON.parse(text):null}));
      });
      q.on('error',reject);
      q.end(body?JSON.stringify(body):undefined);
    });
    let server=await startService(env);
    const restart=async()=>{await server.stop();server=await startService(env);};
    try {
      assert.equal((await api('/ui/')).status,200);
      assert.equal((await api('/api/pages')).status,401);
      assert.equal((await api('/api/status',testOwner(env))).status,403);
      assert.equal((await api('/auth/proof')).status,404);
      assert.equal((await api('/status')).status,404);
      assert.equal((await api('/api/pages',{Host:'localhost:'+port})).status,403);
      assert.equal((await api('/api/pages',{'X-Forwarded-For':host})).status,403);
      assert.equal((await api('/mcp',{},{})).status,401);
      const issued=cli(env,'pair');
      assert.equal(issued.code,0);
      assert.ok(issued.err.includes(origin+'/ui/'));
      const code=issued.out.trim();
      assert.equal((await api('/api/connect',{Origin:'https://other.example'},{code})).status,403);
      const paired=await api('/api/connect',{},{code});
      assert.equal(paired.status,200);
      const auth={'X-Xenolith-Session':paired.json.session};
      assert.equal((await api('/api/connect',{},{code})).status,401);
      assert.equal((await api('/api/pages',auth)).status,200);
      assert.equal((await api('/api/pair',auth,{})).status,403);
      assert.equal((await api('/mcp',auth,{})).status,401);
      const invite=await api('/api/pair-client',auth,{access:'read'});
      assert.equal(invite.status,200);
      const profile=path.join(dir,'laptop');
      const client={...env,XENOLITH_CONFIG_DIR:profile,NO_PROXY:host,CURL_CA_BUNDLE:cert};
      const connect=()=>spawnSync(rustBin(),['remote','connect',origin+'/ui/'],{env:client,input:invite.json.code+'\n'});
      assert.equal(connect().status,0);
      const saved=JSON.parse(fs.readFileSync(path.join(profile,'remote.json')));
      assert.equal(saved.url,origin+'/mcp');
      const bearer={Authorization:'Bearer '+saved.token,Accept:'application/json, text/event-stream'};
      assert.equal((await api('/api/pages',bearer)).status,403);
      assert.equal((await api('/mcp',bearer,{jsonrpc:'2.0',method:'tools/list',id:1})).status,200);
      assert.equal((await api('/api/disconnect',auth,{})).status,200);
      assert.equal((await api('/api/pages',auth)).status,401);
      assert.equal(paired.cookies,undefined);
      assert.equal((await api('/api/pages')).json.browserSessionHours,336);
      const remember=await api('/api/connect',{},{code:cli(env,'pair').out.trim(),remember:true});
      assert.deepEqual(remember.json,{remembered:true});
      const cookie=remember.cookies[0];
      assert.match(cookie,/^__Host-xenolith=[a-f0-9]{64}; Path=\/; Secure; HttpOnly; SameSite=Strict; Max-Age=1209600$/);
      const browser={Cookie:cookie.split(';')[0]};
      assert.equal((await api('/api/pages',browser)).status,200);
      assert.equal((await api('/api/pages',{...browser,'X-Xenolith':''})).status,401);
      assert.equal((await api('/api/pages',{...browser,Origin:'https://other.example'})).status,403);
      assert.equal((await api('/mcp',browser,{})).status,401);
      assert.equal((await api('/api/pair',browser,{})).status,403);
      const raw=browser.Cookie.split('=')[1];
      const registry=path.join(home,'runtime','browser-sessions.json');
      ownerOnly(registry);
      ownerOnly(path.join(home,'runtime','browser.key'));
      assert.ok(!fs.readFileSync(registry,'utf8').includes(raw));
      const tab=await api('/api/connect',{},{code:cli(env,'pair').out.trim()});
      const unused=cli(env,'pair').out.trim();
      const before=(await api('/api/status',browser)).json.browserExpiresAt;
      assert.ok(Date.parse(before)>Date.now()+13*86400000);
      await restart();
      assert.equal((await api('/api/status',browser)).json.browserExpiresAt,before);
      assert.equal((await api('/api/pages',browser)).status,200);
      assert.equal((await api('/api/pages',{'X-Xenolith-Session':raw})).status,401);
      assert.equal((await api('/api/pages',{'X-Xenolith-Session':tab.json.session})).status,401);
      assert.equal((await api('/api/connect',{},{code:unused})).status,401);
      assert.equal((await api('/mcp',browser,{})).status,401);
      assert.equal((await api('/api/pages',{...browser,'X-Xenolith':''})).status,401);
      assert.equal((await api('/api/disconnect-all',{},{})).status,401);
      const second=await api('/api/connect',{},{code:cli(env,'pair').out.trim(),remember:true});
      const other={Cookie:second.cookies[0].split(';')[0]};
      assert.match((await api('/api/disconnect',browser,{})).cookies[0],/Max-Age=0$/);
      await restart();
      assert.equal((await api('/api/pages',browser)).status,401);
      assert.equal((await api('/api/pages',other)).status,200);
      const pending=cli(env,'pair').out.trim();
      assert.equal((await api('/api/disconnect-all',other,{})).status,200);
      assert.equal((await api('/api/connect',{},{code:pending})).status,401);
      await restart();
      assert.equal((await api('/api/pages',other)).status,401);
      assert.equal((await api('/mcp',bearer,{jsonrpc:'2.0',method:'tools/list',id:2})).status,200);
    } finally { await server.stop(); }
    fs.writeFileSync(config,JSON.stringify({https:{host,listen,cert,key:cert}}));
    const invalid=await startService(env);
    try {
      assert.equal((await request(invalid.port,{method:'GET',path:'/status',headers:testOwner(env)})).status,200);
      await assert.rejects(api('/ui/'));
    } finally {await invalid.stop()}
  });

  // Linux curl takes a temporary CA bundle. No changes to the system trust store.
  test('remote hook and stdio use only the saved grant over HTTPS', { skip: process.platform !== 'linux' }, async (t) => {
    const { env, dir, wikiDir } = makeEnv();
    const key = path.join(dir, 'key');
    const cert = path.join(dir, 'cert');
    const pair = spawnSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-days', '1', '-subj', '/CN=localhost',
      '-addext', 'subjectAltName=IP:127.0.0.1', '-keyout', key, '-out', cert]);
    assert.equal(pair.status, 0);
    env.NO_PROXY = '127.0.0.1';
    let redirect = false;
    let outages = 0;
    const seen = [];
    const proxy = https.createServer({ key: fs.readFileSync(key), cert: fs.readFileSync(cert) }, (req, res) => {
      assert.equal(req.url, '/context/mcp');
      assert.ok(req.headers.authorization?.startsWith('Bearer '));
      assert.ok(req.headers.via);
      if (outages > 0) {
        outages--;
        return res.writeHead(503).end();
      }
      if (redirect) return res.writeHead(307, { Location: '/other' }).end();
      const headers = { ...req.headers, host: '127.0.0.1:' + server.port };
      const upstream = http.request(server.url, { method: 'POST', headers }, (reply) => {
        res.writeHead(reply.statusCode, reply.headers);
        reply.pipe(res);
      });
      let body = '';
      req.on('data', chunk => { body += chunk; });
      req.on('end', () => seen.push({ msg: JSON.parse(body), sid: headers['mcp-session-id'] }));
      req.pipe(upstream);
    });
    await new Promise(resolve => proxy.listen(0, '127.0.0.1', resolve));
    t.after(() => proxy.close());
    const url = 'https://127.0.0.1:' + proxy.address().port + '/context/mcp';
    assert.equal(cli(E.env, 'grant', 'client:remote', 'ctx:read:project:atlas').code, 0);
    const made = JSON.parse(cli(E.env, 'token', 'create', 'client:remote', '--json').out);
    assert.equal(spawnSync(rustBin(), ['remote', 'configure', url], { env, input: made.token }).status, 0);
    const hook = () => new Promise((resolve, reject) => {
      const child = spawn(rustBin(), ['remote', 'hook'], { env });
      child.stdin.end('{"session_id":"private-event"}');
      let output = '';
      child.stdout.on('data', chunk => { output += chunk; });
      child.once('close', code => code ? reject(new Error('hook failed')) : resolve(output));
    });
    assert.match(await hook(), /could not be read/);
    const page = path.join(E.wikiDir, 'spaces', 'project', 'atlas', 'pages', 'style.md');
    fs.writeFileSync(page, '---\ntype: preference\nsummary: "Keep replies brief"\n---\nPrivate page body\n');
    t.after(() => fs.rmSync(page, { force: true }));
    env.CURL_CA_BUNDLE = cert;
    const start = await hook();
    assert.match(start, /Keep replies brief/);
    assert.doesNotMatch(start, /Private page body|Atlas runs on Postgres|home lab/);
    assert.deepEqual(seen[0].msg, toolCall('context_start', { app: 'hook' }));
    outages = 1;
    const client = new Client({ name: 'remote', version: '1' });
    await client.connect(new StdioClientTransport({ command: rustBin(), args: ['remote', 'serve'], env, stderr: 'pipe' }));
    try {
      const result = await call(client, 'context_start', { app: 'test' });
      assert.match(result.text, /Atlas runs on Postgres/);
      assert.doesNotMatch(result.text, /home lab/);
      assert.ok(seen.at(-1).sid);
      assert.ok((await call(client, 'context_log', { app: 'test', title: 'Denied', body: 'x' })).isError);
      outages = 1;
      assert.match((await call(client, 'context_search', {query:'postgres'})).text,/Atlas runs on Postgres/);
      outages = 2;
      await assert.rejects(call(client, 'context_log', {app:'test',title:'No retry',body:'x'}), /503/);
      assert.equal(outages,1);
      assert.match((await call(client,'context_search',{query:'postgres'})).text,/Atlas runs on Postgres/);
      redirect = true;
      assert.match(await hook(), /could not be read/);
      redirect = false;
      assert.equal(cli(E.env, 'token', 'revoke', made.id).code, 0);
      assert.match(await hook(), /could not be read/);
      await assert.rejects(call(client, 'context_start', { app: 'test' }));
      assert.equal(fs.existsSync(wikiDir), false);

      const headers = { ...testOwner(E.env), 'X-Xenolith': 'ui' };
      const issued = await request(server.port, {path:'/api/pair-client',headers,body:{access:'read'}});
      assert.equal(issued.status,200);
      const code=issued.json.code;
      const pairApp = (profile) => new Promise(resolve => {
        const child=spawn(rustBin(),['remote','connect',url],{env:{...env,XENOLITH_CONFIG_DIR:path.join(dir,profile)},stdio:['pipe','ignore','ignore']});
        child.once('close',resolve);
        child.stdin.end(code+'\n');
      });
      assert.equal(await pairApp('new-client'),0);
      assert.equal(await pairApp('replay'),1);
      const saved=JSON.parse(fs.readFileSync(path.join(dir,'new-client','remote.json')));
      assert.equal(saved.url,url);
      assert.ok(saved.token.startsWith('xenolith_grant_'));
      const read = await request(server.port,{headers:bearer(saved.token),body:toolCall('context_search',{query:'home lab'})});
      assert.match(textOf(read),/This machine has a home lab/);
      const write = await request(server.port,{headers:bearer(saved.token),body:toolCall('context_log',{app:'test',title:'Denied',body:'x'})});
      assert.equal(write.status,403);
    } finally {
      await client.close();
    }
  });

  test('the resource metadata names the endpoint and its scopes', async () => {
    for (const p of ['/.well-known/oauth-protected-resource', '/.well-known/oauth-protected-resource/mcp']) {
      const r = await request(server.port, { method: 'GET', path: p, headers: { Host: `127.0.0.1:${server.port}` } });
      assert.equal(r.status, 200);
      assert.equal(r.json.resource, `http://127.0.0.1:${server.port}/mcp`);
      assert.deepEqual(r.json.scopes_supported, ['ctx:read', 'ctx:append', 'ctx:write', 'ctx:admin']);
      assert.deepEqual(r.json.bearer_methods_supported, ['header']);
    }
  });

  test('a token reads what it was granted, and no other space exists for it', async () => {
    const c = await httpClient(server.url, reader);
    try {
      assert.doesNotMatch(c.getInstructions(), new RegExp(E.wikiDir.replace(/[\\/]/g, '.')), "no folder of this machine's");
      const start = await call(c, 'context_start', { app: 'phone' });
      assert.equal(start.isError, false, start.text);
      assert.match(start.text, /^Space: project:atlas\. No other space is open to you\.$/m, 'its only space is the default');
      assert.doesNotMatch(start.text, /Folder:/);
      assert.match((await call(c, 'context_search', { space: 'project:atlas', query: 'postgres' })).text, /Atlas runs on Postgres 17/);
      for (const space of ['machine:local', 'project:nope', 'actor:hermes']) {
        const r = await call(c, 'context_search', { space, query: 'home lab' });
        assert.deepEqual([r.isError, r.text], [true, `Refused: no space "${space}" that you can read.`], 'the same answer whether it exists or not');
      }
    } finally {
      await c.close();
    }
  });

  test('a call beyond the scopes is a 403 with insufficient_scope; beyond the grant, a refusal', async () => {
    const r = await request(server.port, { headers: bearer(reader), body: toolCall('context_log', { app: 'phone', space: 'project:atlas', title: 'x' }) });
    assert.equal(r.status, 403);
    assert.match(r.headers['www-authenticate'], /^Bearer error="insufficient_scope", error_description="[^"]+", scope="ctx:append", resource_metadata="http:\/\/127\.0\.0\.1:\d+\/\.well-known\/oauth-protected-resource\/mcp"$/);
    assert.match(textOf(r), /^Refused: this token's scopes don't include ctx:append\./);
    // The writer asks for ctx:write everywhere, but holds only append on its own space.
    const c = await httpClient(server.url, writer);
    try {
      assert.match((await call(c, 'context_log', { app: 'hermes', title: 'Backups checked' })).text, /^Saved note/, 'its own space is its default');
      assert.ok(fs.readdirSync(path.join(E.wikiDir, 'spaces', 'actor', 'hermes', 'inbox')).length === 1);
      const replace = await call(c, 'context_upsert_page', { app: 'hermes', space: 'actor:hermes', title: 'Backups', content: 'x', mode: 'replace' });
      assert.deepEqual([replace.isError, replace.text], [true, 'Refused: no space "actor:hermes" that you can write.']);
      const there = await call(c, 'context_log', { app: 'hermes', space: 'project:atlas', title: 'x' });
      assert.deepEqual([there.isError, there.text], [true, 'Refused: no space "project:atlas" that you can append.']);
      const start = await call(c, 'context_start', { app: 'hermes' });
      assert.match(start.text, /^Space: actor:hermes\. No other space is open to you\./m, 'append implies read');
    } finally {
      await c.close();
    }
  });

  test('backfill links private pages once and sends only supported topics to workers', async () => {
    const { createHash } = await import('node:crypto');
    const repository = createHash('sha256').update('remote/github.com/demo/quartz').digest('hex').slice(0,48);
    const pages=path.join(E.wikiDir,'pages');
    const write=(name,text)=>fs.writeFileSync(path.join(pages,name+'.md'),'---\ntype: reference\ntitle: Quartz design\n---\n'+text);
    write('quartz','https://github.com/demo/quartz Rust chartreuse person@example.invalid');
    write('quartz-tests','Rust test suite chartreuse');
    write('quartz-unrelated','https://github.com/other/unrelated Rust chartreuse');
    const refresh=(...args)=>{
      const res=spawnSync(serviceBin(),['curator','--project-history',...args],{env:E.env,encoding:'utf8'});
      assert.equal(res.status,0,res.stderr);
      return JSON.parse(res.stdout);
    };
    const preview=refresh();
    assert.equal(preview.applied,false);
    assert.equal(preview.linked,2);
    assert.equal(refresh('--apply').applied,true);
    assert.equal(refresh('--apply').changed,false);
    const headers={...testOwner(E.env),'X-Xenolith':'ui'};
    const issued=await request(server.port,{path:'/api/pair-client',headers,body:{access:'projects'}});
    const rpc=(token,body)=>request(server.port,{headers:bearer(token),body});
    const parent=(await rpc(issued.json.code,{jsonrpc:'2.0',id:1,method:'xenolith/connect'})).json.result;
    const grant=(await rpc(parent.token,{jsonrpc:'2.0',id:1,method:'xenolith/project',params:{mode:'worker',repository}})).json.result;
    const search=toolCall('context_search',{query:'chartreuse',space:'history:'+repository});
    const hits=textOf(await rpc(parent.token,search));
    assert.match(hits,/Private project history/);
    assert.match(hits,/person@example.invalid/);
    assert.doesNotMatch(hits,/quartz-unrelated/);
    const start=toolCall('context_start',{app:'test'});
    assert.match(textOf(await rpc(grant.token,start)),/Rust/);
    for(const body of [start,search,toolCall('context_search',{query:'overview'}),toolCall('context_read',{target:'quartz'}),toolCall('context_search',{query:'chartreuse'})]){
      const r=await rpc(grant.token,body);
      assert.doesNotMatch(textOf(r),/person@example|Quartz design|demo\/quartz|suite chartreuse/);
    }
    assert.ok((await rpc(grant.token,search)).json.result.isError);
    fs.unlinkSync(path.join(pages,'quartz-tests.md'));
    assert.equal(refresh('--apply').linked,1);
    assert.doesNotMatch(textOf(await rpc(grant.token,start)),/Rust/);
    for(const slug of ['quartz','quartz-unrelated']) fs.unlinkSync(path.join(pages,slug+'.md'));
    assert.equal(refresh('--apply').linked,0);
  });

  test('project grants are bounded by their paired broker and disappear with it', async () => {
    const headers = { ...testOwner(E.env), 'X-Xenolith': 'ui' };
    const issued = await request(server.port, { path: '/api/pair-client', headers, body: {access:'projects'} });
    const rpc = (token, body) => request(server.port,{ headers:bearer(token),body });
    const pair = (await rpc(issued.json.code,{jsonrpc:'2.0',id:1,method:'xenolith/connect'})).json.result;
    assert.equal(pair.projects,true);
    const project = (mode,repository='a'.repeat(48)) => ({jsonrpc:'2.0',id:1,method:'xenolith/project',params:{mode,repository}});
    assert.equal((await rpc(reader,project('worker'))).status,403);
    for (const msg of [project('worker','machine:local'),project('admin'),project('parent','../outside')]) {
      assert.equal((await rpc(pair.token,msg)).status,403);
    }
    const get = async (mode,repo) => (await rpc(pair.token,project(mode,repo))).json.result;
    const writer = await get('parent');
    const child = await get('worker');
    const sibling = await get('worker','b'.repeat(48));
    assert.ok(child.expiresAt<=Date.now()+600000);
    assert.equal(child.space,writer.space);
    assert.notEqual(child.space,sibling.space);
    const save=toolCall('context_log',{app:'test',title:'Tangerine fixture',body:'private to the project'});
    assert.equal((await rpc(writer.token,save)).json.result.isError,undefined);
    const find=toolCall('context_search',{query:'Tangerine'});
    assert.match(textOf(await rpc(child.token,find)),/Tangerine fixture/);
    assert.doesNotMatch(textOf(await rpc(sibling.token,find)),/Tangerine fixture/);
    for(const space of ['machine:local',sibling.space,'project:atlas']) {
      assert.ok((await rpc(child.token,toolCall('context_search',{space,query:'launch'}))).json.result.isError);
    }
    assert.ok((await rpc(child.token,save)).json.result.isError);
    assert.equal((await rpc(child.token,project('parent'))).status,403);
    await rpc(pair.token,{jsonrpc:'2.0',id:1,method:'xenolith/release',params:{id:sibling.id}});
    assert.equal((await rpc(sibling.token,find)).status,401);
    assert.equal(cli(E.env,'token','revoke',pair.id).code,0);
    assert.equal((await rpc(child.token,find)).status,401);
    assert.equal((await rpc(writer.token,save)).status,401);
  });

  test('project workers see one project and cannot save or change memory', async () => {
    const headers = { ...testOwner(E.env), 'X-Xenolith': 'ui' };
    const issue = project => request(server.port, {path:'/api/pair-client',headers,body:{access:'worker',project}});
    for (const bad of ['machine:local','project:missing','*','project:atlas:*']) assert.equal((await issue(bad)).status,400);
    const issued = await issue('project:atlas');
    assert.equal(issued.status,200);
    const pair = await request(server.port, {headers:bearer(issued.json.code),body:{jsonrpc:'2.0',id:1,method:'xenolith/connect'}});
    const grant=pair.json.result;
    assert.equal(grant.worker,true);
    assert.ok(grant.expiresAt<=Date.now()+86400000);
    const rpc=body=>request(server.port,{headers:bearer(grant.token),body});
    const list=await rpc({jsonrpc:'2.0',id:1,method:'tools/list'});
    assert.deepEqual(list.json.result.tools.map(t=>t.name).sort(),['context_read','context_search','context_start']);
    const start=textOf(await rpc(toolCall('context_start',{app:'worker'})));
    assert.match(start,/Read-only project project:atlas/);
    assert.doesNotMatch(start,/home lab|context_log/);
    assert.match(textOf(await rpc(toolCall('context_search',{query:'postgres'}))),/Atlas runs on Postgres/);
    const outside=await rpc(toolCall('context_search',{query:'home lab',space:'machine:local'}));
    assert.ok(outside.json.result.isError);
    assert.doesNotMatch(textOf(outside),/This machine has a home lab/);
    const denied=await rpc(toolCall('context_log',{app:'x',title:'Do not save',body:'example'}));
    assert.ok(denied.json.result.isError);
    const review=await request(server.port,{method:'GET',path:'/api/reflection',headers});
    assert.ok(review.json.workerCalls>=2);
    const deniedHistory = await request(server.port, {method:'GET',path:'/api/reflection?session=test',headers:bearer(grant.token)});
    assert.equal(deniedHistory.status, 403);
    assert.ok(!review.json.sessions.some(s=>s.app==='worker'));
    assert.equal(cli(E.env,'token','revoke',grant.id).code,0);
    assert.equal((await rpc(toolCall('context_search',{query:'postgres'}))).status,401);
  });

  test('a missing or bad token always receives a 401', async () => {
    const plain = await request(server.port, { body: toolCall('context_search', { query: 'home lab' }) });
    assert.equal(plain.status, 401);
    assert.ok(!plain.text.includes("home lab"));
    for (const [headers, error] of [[bearer(`xenolith_${'0'.repeat(64)}`), 'invalid_token'], [bearer('nonsense'), 'invalid_token'], [{ Authorization: 'Basic eDp5' }, 'invalid_request']]) {
      const r = await request(server.port, { headers, body: toolCall('context_search', { query: 'x' }) });
      assert.equal(r.status, 401, JSON.stringify(headers));
      assert.match(r.headers['www-authenticate'], new RegExp(`^Bearer error="${error}", error_description="[^"]+", resource_metadata="`));
      assert.equal(r.json.error, error);
    }
    const E2 = makeEnv({ access: { local: 'none' } });
    const s2 = await startHttp(E2.env);
    try {
      const r = await request(s2.port, { body: toolCall('context_search', { query: 'x' }) });
      assert.equal(r.status, 401);
      assert.match(r.headers['www-authenticate'], /^Bearer error_description="This server needs a token\.", resource_metadata="http:\/\/127\.0\.0\.1:\d+\/\.well-known\/oauth-protected-resource\/mcp"$/, 'no error code without credentials');
    } finally {
      s2.proc.kill();
    }
  });

  test('tokens only in the header, and only at /mcp', async () => {
    const inUrl = await request(server.port, { path: `/mcp?access_token=${reader}`, body: toolCall('context_search', { query: 'x' }) });
    assert.equal(inUrl.status, 400);
    assert.equal(inUrl.json.error, 'invalid_request');
    for (const p of ['/status', '/health', '/api/pages', '/api/held', '/ui/']) {
      const r = await request(server.port, { method: 'GET', path: p, headers: bearer(reader) });
      assert.equal(r.status, 403, p);
    }
    for (const p of ['/api/held', '/api/settings', '/api/forget']) {
      const r = await request(server.port, { path: p, headers: { ...bearer(reader), 'X-Xenolith': 'ui' }, body: { approvals: 'auto' } });
      assert.equal(r.status, 403, `POST ${p}: a token never decides anything in the window's API`);
    }
  });

  test("a read token reads content only: never the curator's held changes, history or locks", async () => {
    const atlas = path.join(E.wikiDir, 'spaces', 'project', 'atlas');
    fs.mkdirSync(path.join(atlas, '.curator', 'held'), { recursive: true });
    fs.writeFileSync(path.join(atlas, '.curator', 'held', '2026-10-03_10-00-00-000-bbbbbb.json'), '{"held":"a change waiting for the owner"}');
    fs.mkdirSync(path.join(atlas, '.history', 'pages', 'db'), { recursive: true });
    fs.writeFileSync(path.join(atlas, '.history', 'pages', 'db', 'old.md'), 'an older version');
    const c = await httpClient(server.url, reader);
    try {
      for (const target of ['.curator/held/2026-10-03_10-00-00-000-bbbbbb.json', '.curator/held', '.history/pages/db/old.md', '.locks']) {
        const r = await call(c, 'context_read', { space: 'project:atlas', target });
        assert.equal(r.isError, true, target);
        assert.match(r.text, /^Not found/, target);
      }
      const listing = await call(c, 'context_read', { space: 'project:atlas', target: '.' });
      assert.doesNotMatch(listing.text, /\.curator|\.history|\.locks/);
      assert.equal((await call(c, 'context_read', { space: 'project:atlas', target: 'index.md' })).isError, false);
      // The window's page view (with its .history list) is this machine's own, never a token's.
      assert.equal((await request(server.port, { method: 'GET', path: '/api/page?slug=db', headers: bearer(reader) })).status, 403);
    } finally {
      await c.close();
    }
  });

  test('a token reads machine:local only when its grant and scopes name it exactly', async () => {
    assert.equal(cli(E.env, 'grant', 'client:wide', 'ctx:read').code, 0);
    assert.equal(cli(E.env, 'grant', 'client:wide', 'ctx:read:machine:*').code, 0);
    const wide = JSON.parse(cli(E.env, 'token', 'create', 'client:wide', '--json').out).token;
    assert.equal(cli(E.env, 'grant', 'client:mine', 'ctx:read:machine:local').code, 0);
    const mine = JSON.parse(cli(E.env, 'token', 'create', 'client:mine', '--json').out).token;
    const search = (token, space, query) => request(server.port, { headers: bearer(token), body: toolCall('context_search', { space, query }) }).then(textOf);
    assert.equal(await search(wide, 'machine:local', 'home lab'), 'Refused: no space "machine:local" that you can read.', '"all" and machine:* do not reach it');
    assert.match(await search(wide, 'project:atlas', 'postgres'), /Atlas runs on Postgres 17/, '"all" still reaches the other spaces');
    assert.match(await search(mine, 'machine:local', 'home lab'), /This machine has a home lab/, 'a grant that names it');
  });

  test('a request a proxy forwarded is never this machine\'s own, whatever address it comes from', async () => {
    const plain = await request(server.port, { body: toolCall('context_search', { query: 'home lab' }) });
    assert.equal(plain.status, 401, 'loopback alone proves nothing');
    for (const via of [{ Forwarded: 'for=192.0.2.7;proto=https' }, { 'X-Forwarded-For': '192.0.2.7' }, { 'X-Forwarded-Host': 'studio.example' }, { Via: '1.1 gateway' }]) {
      const r = await request(server.port, { headers: via, body: toolCall('context_search', { query: 'home lab' }) });
      assert.equal(r.status, 401, JSON.stringify(via));
      assert.match(r.headers['www-authenticate'], /error_description="This server needs a token: a forwarded request is never this machine's own\."/);
      assert.doesNotMatch(r.text, /home lab/);
      for (const p of ['/status', '/api/pages', '/api/held', '/ui/']) {
        assert.equal((await request(server.port, { method: 'GET', path: p, headers: via })).status, 403, `${p} ${JSON.stringify(via)}`);
      }
    }
    // A token works through a proxy: it is what scopes remote access.
    const viaToken = await request(server.port, { headers: { ...bearer(reader), Forwarded: 'for=192.0.2.7' }, body: toolCall('context_search', { space: 'project:atlas', query: 'postgres' }) });
    assert.equal(viaToken.status, 200);
    assert.match(textOf(viaToken), /Atlas runs on Postgres 17/);
    // Health is private.
    const h = await request(server.port, { method: 'GET', path: '/health', headers: { Forwarded: 'for=192.0.2.7' } });
    assert.equal(h.status, 403);
    assert.equal(h.json.wikiDir, undefined, 'no folder of this machine\'s');
    assert.ok(!h.text.includes(E.wikiDir) && !h.text.includes(E.home), h.text);
  });

  test('20 bad tokens a minute from one source, then 429 for a minute; other sources and tokenless calls go on', async () => {
    const E4 = makeEnv();
    const s4 = await startHttp(E4.env);
    try {
      const bad = bearer(`xenolith_${'1'.repeat(64)}`);
      for (let i = 0; i < 20; i++) {
        assert.equal((await request(s4.port, { headers: bad, body: toolCall('context_search', { query: 'x' }) })).status, 401, `bad token ${i + 1}`);
      }
      const limited = await request(s4.port, { headers: bad, body: toolCall('context_search', { query: 'x' }) });
      assert.equal(limited.status, 429);
      assert.equal(limited.json.error, 'too_many_requests');
      assert.ok(Number(limited.headers['retry-after']) > 50, limited.headers['retry-after']);
      // Behind a proxy, the client it names is its own source.
      assert.equal((await request(s4.port, { headers: { ...bad, Forwarded: 'for=192.0.2.9' }, body: toolCall('context_search', { query: 'x' }) })).status, 401);
      assert.equal((await request(s4.port, { body: toolCall('context_search', { query: 'x' }) })).status, 401, 'missing credentials are always rejected');
      const chain = fs.readFileSync(path.join(E4.home, 'audit', 'chain.jsonl'), 'utf8').trim().split('\n').map((l) => JSON.parse(l));
      assert.equal(chain.filter((l) => l.why === 'too many bad tokens').length, 1, 'the block is in the audit chain, once');
    } finally {
      s4.proc.kill();
    }
  });

  test('the resource metadata a forwarded caller sees follows config.json\'s publicUrl', async () => {
    const E5 = makeEnv();
    fs.writeFileSync(path.join(E5.home, 'config.json'), JSON.stringify({ writeMode: 'curated', publicUrl: 'https://studio.example/xenolith/' }));
    const s5 = await startHttp(E5.env);
    try {
      const via = { Forwarded: 'for=192.0.2.7;proto=https' };
      const remote = await request(s5.port, { method: 'GET', path: '/.well-known/oauth-protected-resource/xenolith/mcp', headers: via });
      assert.equal(remote.status, 200);
      assert.equal(remote.json.resource, 'https://studio.example/xenolith/mcp');
      const r = await request(s5.port, { headers: via, body: toolCall('context_search', { query: 'x' }) });
      assert.equal(r.status, 401);
      assert.match(r.headers['www-authenticate'], /resource_metadata="https:\/\/studio\.example\/\.well-known\/oauth-protected-resource\/xenolith\/mcp"$/);
      const here = await request(s5.port, { method: 'GET', path: '/.well-known/oauth-protected-resource' });
      assert.equal(here.json.resource, `http://127.0.0.1:${s5.port}/mcp`, 'this machine sees the address it used');
    } finally {
      s5.proc.kill();
    }
  });

  test("the service's keys are files only you can read, and /status names them, never their secrets", async () => {
    const st = (await request(server.port, { method: 'GET', path: '/status', headers:testOwner(E.env) })).json;
    const ids = ['context', 'transport', 'owner'].map((k) => st.keys?.[k]?.id);
    for (const id of ids) assert.match(String(id), /^xns1_[a-z2-7]{32}$/, JSON.stringify(st.keys));
    assert.equal(new Set(ids).size, 3, 'a key for each use');
    assert.equal(st.keys.owner.weaker, true, 'the standalone owner key counts for less than a person');
    for (const name of ['context', 'transport', 'owner-signing']) {
      const file = path.join(E.home, 'keys', `${name}.key`);
      const key = JSON.parse(fs.readFileSync(file, 'utf8'));
      assert.equal(key.use, name);
      assert.ok(!JSON.stringify(st).includes(key.seed), 'no secret in /status');
      ownerOnly(file);
    }
  });

  test('an audit chain that cannot be written is never silent: /status and `xenolith status` say so', async () => {
    const E6 = makeEnv();
    fs.mkdirSync(path.join(E6.home, 'audit', 'chain.jsonl'), { recursive: true }); // a folder where the chain goes
    const s6 = await startHttp(E6.env);
    try {
      await request(s6.port, { headers: bearer(`xenolith_${'2'.repeat(64)}`), body: toolCall('context_search', { query: 'x' }) });
      const st = (await request(s6.port, { method: 'GET', path: '/status', headers:testOwner(E6.env) })).json;
      assert.equal(st.audit.ok, false);
      assert.equal(st.audit.writable, false);
      assert.ok(st.audit.failures >= 1);
      assert.equal(st.health, 'degraded');
      assert.ok(st.reasons.some((x) => /^the audit chain can't be written: /.test(x)), JSON.stringify(st.reasons));
      const out = cli(E6.env, 'status', '--port', String(s6.port));
      assert.equal(out.code, 1);
      assert.match(out.out, /^Audit chain: ! /m);
      assert.match(out.out, /^  ! the audit chain can't be written/m);
      fs.rmSync(path.join(E6.home, 'audit', 'chain.jsonl'), { recursive: true });
      const fine = cli(E6.env, 'status', '--port', String(s6.port), '--json');
      assert.equal(JSON.parse(fine.out).audit.writable, true);
    } finally {
      s6.proc.kill();
    }
  });

  test('an unknown "local" value in access.json means none', async () => {
    const E3 = makeEnv({ access: { local: 'everything' } });
    const s3 = await startHttp(E3.env);
    try {
      const r = await request(s3.port, { body: toolCall('context_search', { query: 'x' }) });
      assert.equal(r.status, 401);
      // `xenolith access local` sets it in one line, and the service reads it on the next request.
      assert.deepEqual(JSON.parse(cli(E3.env, 'access', 'local', 'read', '--json').out), { local: 'read' });
      assert.equal((await request(s3.port, { body: toolCall('context_search', { query: 'x' }) })).status, 401);
      const write = await request(s3.port, { body: toolCall('context_log', { app: 'x', title: 'x' }) });
      assert.equal(write.status, 401);
      assert.equal(cli(E3.env, 'access', 'local', 'everything').code, 1);
      // The window always needs credentials.
      const owner = { 'X-Xenolith': 'ui', 'X-Xenolith-Owner': JSON.parse(fs.readFileSync(path.join(E3.home, 'runtime', 'owner.key'), 'utf8')).key };
      assert.equal((await request(s3.port, { method: 'GET', path: '/api/pages' })).status, 401);
      const pause = await request(s3.port, { path: '/api/curator', headers: { 'X-Xenolith': 'ui' }, body: { paused: true } });
      assert.equal(pause.status, 401);
      assert.equal((await request(s3.port, { path: '/api/curator', headers: owner, body: { paused: false } })).status, 200);
      assert.equal(cli(E3.env, 'access', 'local', 'none').code, 0);
      assert.equal((await request(s3.port, { body: toolCall('context_search', { query: 'x' }) })).status, 401);
      // "none": the window's API reads nothing without the key, including /status.
      assert.equal((await request(s3.port, { method: 'GET', path: '/api/pages' })).status, 401);
      assert.equal((await request(s3.port, { method: 'GET', path: '/api/pages', headers: owner })).status, 200);
      const bare = await request(s3.port, { method: 'GET', path: '/status' });
      assert.equal(bare.status, 401);
      assert.ok(Array.isArray((await request(s3.port, { method: 'GET', path: '/status', headers: owner })).json.recent), 'the owner sees all of it');
    } finally {
      s3.proc.kill();
    }
  });

  test('revoking a token, or its grant, takes effect on an open connection', async () => {
    assert.equal(cli(E.env, 'grant', 'client:temp', 'ctx:read:project:atlas').code, 0);
    const made = JSON.parse(cli(E.env, 'token', 'create', 'client:temp', '--json').out);
    const c = await httpClient(server.url, made.token);
    try {
      assert.equal((await call(c, 'context_search', { space: 'project:atlas', query: 'postgres' })).isError, false);
      assert.equal(cli(E.env, 'revoke', 'client:temp').code, 0);
      assert.match((await call(c, 'context_search', { space: 'project:atlas', query: 'postgres' })).text, /^Refused: no space "project:atlas"/, 'the grant is gone');
      assert.equal(cli(E.env, 'grant', 'client:temp', 'ctx:read:project:atlas').code, 0);
      assert.equal((await call(c, 'context_search', { space: 'project:atlas', query: 'postgres' })).isError, false);
      assert.deepEqual(JSON.parse(cli(E.env, 'token', 'revoke', made.id, '--json').out), { revoked: 1 });
      const r = await request(server.port, { headers: bearer(made.token), body: toolCall('context_search', { space: 'project:atlas', query: 'x' }) });
      assert.equal(r.status, 401, 'a revoked token is unknown');
    } finally {
      await c.close().catch(() => {});
    }
  });
});

describe('XENOLITH_TOKEN for a stdio server, and the token commands', { timeout: 60_000 }, () => {
  test('a stdio server started with a token works as its holder; an unknown one does not start', async () => {
    const E = makeEnv();
    assert.equal(cli(E.env, 'grant', 'actor:hermes', 'ctx:append:by:hermes').code, 0);
    // The service mints it and stops: the stdio server checks it against the root's certificate.
    const service = await startService(E.env);
    const { token } = JSON.parse(cli(E.env, 'token', 'create', 'actor:hermes', '--json').out);
    await service.stop();
    const c = new Client({ name: 'hermes', version: '1' });
    await c.connect(new StdioClientTransport({ ...srvT(), env: { ...E.env, XENOLITH_TOKEN: token }, stderr: 'pipe' }));
    try {
      assert.match((await call(c, 'context_log', { app: 'hermes', title: 'Night run done' })).text, /^Saved note/);
      assert.match((await call(c, 'context_search', { space: 'machine:local', query: 'x' })).text, /^Refused: no space "machine:local" that you can read\.$/);
      assert.equal(cli(E.env, 'token', 'revoke', 'actor:hermes').code, 0);
      assert.match((await call(c, 'context_search', { query: 'night' })).text, /^Refused: this token has been revoked or has expired/);
    } finally {
      await c.close();
    }
    const bad = spawnSync(rustBin(), ['serve'], { env: { ...E.env, XENOLITH_TOKEN: token }, input: '', encoding: 'utf8' });
    assert.equal(bad.status, 1);
    assert.match(bad.stderr, /XENOLITH_TOKEN is not a token Xenolith knows/);
  });

  test("token create takes the subject's grants as its scopes, shows the token once, keeps only its revocation id", async () => {
    const E = makeEnv();
    const none = cli(E.env, 'token', 'create', 'actor:hermes');
    assert.equal(none.code, 1);
    assert.match(none.err, /has no grants, so a token would reach nothing/);
    cli(E.env, 'grant', 'actor:hermes', 'ctx:append:by:hermes');
    cli(E.env, 'grant', 'actor:hermes', 'ctx:read:project:atlas');
    const off = cli(E.env, 'token', 'create', 'actor:hermes');
    assert.equal(off.code, 1, 'only the running service mints');
    assert.match(off.err, /No running Xenolith service/);
    const service = await startService(E.env);
    try {
      const plain = cli(E.env, 'token', 'create', 'actor:hermes', '--label', 'Hermes on the server', '--days', '7');
      assert.equal(plain.code, 0, plain.err);
      assert.match(plain.out, /^xenolith_grant_[A-Za-z0-9_-]{100,}\n$/);
      assert.match(plain.err, /^Token tok_[0-9a-f]{12} for actor:hermes \(ctx:append:by:hermes ctx:read:project:atlas\), until \S+\. It is shown once/);
      const policy = JSON.parse(cli(E.env, 'access', '--json').out);
      assert.equal(policy.tokens.length, 1);
      assert.equal(policy.tokens[0].label, 'Hermes on the server');
      assert.match(policy.tokens[0].revocation, /^[0-9a-f]{64,}$/);
      assert.equal(policy.tokens[0].id, `tok_${policy.tokens[0].revocation.slice(0, 12)}`);
      assert.ok(Math.abs(policy.tokens[0].expiresAt - (Date.now() + 7 * 86_400_000)) < 120_000, 'seven days');
      const kept = fs.readFileSync(path.join(E.home, 'access.json'), 'utf8');
      assert.ok(!kept.includes(plain.out.trim().slice(20, 80)), 'never the token');
      ownerOnly(path.join(E.home, 'access.json'));
      ownerOnly(path.join(E.home, 'keys', 'token-roots.json'));
      assert.match(cli(E.env, 'token', 'create', 'actor:hermes', '--scope', 'ctx:read nope').err, /"nope" is not a scope/);
      assert.equal(cli(E.env, 'token', 'revoke', 'tok_000000000000').code, 1, 'nothing to revoke');
      // The old hex tokens are no tokens.
      assert.equal(cli(E.env, 'grant', 'machine:laptop', 'ctx:read').code, 1, 'machines no longer hold grants');
    } finally {
      await service.stop();
    }
  });

  test('a token is a secret: the wiki refuses to store one', async () => {
    const E = makeEnv();
    const c = new Client({ name: 'x', version: '1' });
    await c.connect(new StdioClientTransport({ ...srvT(), env: E.env, stderr: 'pipe' }));
    try {
      for (const token of [`xenolith_grant_${'Ab3_-'.repeat(30)}`, `xenonet_actor_${'Zz9-_'.repeat(30)}`, `xenolith_${'ab'.repeat(32)}`]) {
        const r = await call(c, 'context_log', { app: 'x', title: 'Token for hermes', body: `It is ${token}` });
        assert.equal(r.isError, true, token.slice(0, 20));
        assert.match(r.text, /^Refused: `body` looks like it contains a Xenolith or XenoNet token\./);
      }
    } finally {
      await c.close();
    }
  });
});
