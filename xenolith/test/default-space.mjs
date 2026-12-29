import { enrollTest, testOwner } from './impl.mjs';
// A per-machine default space (the Rust programs only): the "laptop" follows the "studio"'s
// machine:local, which it holds beside its own as machine:local~xxxxxx. With config.json's
// defaultSpace set to that address, a call that names no space works there, over stdio and over
// HTTP, in context_start, context_log and the hook; a space named explicitly still wins. Each
// machine has its own temp home and folder and its own endpoint on 127.0.0.1; nothing here
// touches the installed Xenolith.

import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { StreamableHTTPClientTransport } from '@modelcontextprotocol/sdk/client/streamableHttp.js';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import dgram from 'node:dgram';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import { after, before, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { curatorCmd, hookCmd, rustBin, srvT, startService } from './impl.mjs';

const repo = fileURLToPath(new URL('..', import.meta.url));
const fakeCodex = path.join(repo, 'test', 'fixtures', 'fake-codex.mjs');
const tmp = await fsp.mkdtemp(path.join(os.tmpdir(), 'xenolith-default-'));
after(() => fsp.rm(tmp, { recursive: true, force: true, maxRetries: 5 }).catch(() => {}));

const freePort = () =>
  new Promise((resolve) => {
    const s = dgram.createSocket('udp4');
    s.bind(0, '127.0.0.1', () => {
      const p = s.address().port;
      s.close(() => resolve(p));
    });
  });

async function machine(name) {
  const dir = path.join(tmp, name);
  const home = path.join(dir, 'home');
  fs.mkdirSync(home, { recursive: true });
  const port = await freePort();
  // The studio's curator waits a minute before it files, so its inbox still holds what arrived.
  const curator = { claudePath: 'off', codexPath: fakeCodex, lint: 'off', debounceSeconds: 60, maxWaitSeconds: 120, maxAttempts: 2, timeoutSeconds: 30 };
  fs.writeFileSync(path.join(home, 'config.json'), JSON.stringify({ writeMode: 'curated', curator, sync: { bind: `127.0.0.1:${port}` } }));
  const env = { ...process.env, XENOLITH_DIR: path.join(dir, 'wiki'), XENOLITH_HOME: home, FAKE_CODEX_LOG: path.join(dir, 'fake-codex.jsonl') };
  enrollTest(env);
  delete env.XENOLITH_TOKEN;
  delete env.XENOLITH_WRITE_MODE;
  return { name, dir, home, wiki: path.join(dir, 'wiki'), env, port, service: null };
}

function cli(m, args, input) {
  const r = spawnSync(rustBin(), args, { env: m.env, encoding: 'utf8', input: input ?? '' });
  return { code: r.status, out: r.stdout, err: r.stderr };
}

function ok(m, args, input) {
  const r = cli(m, args, input);
  assert.equal(r.code, 0, `${m.name}: xenolith ${args.join(' ')}: ${r.err}${r.out}`);
  return r;
}

const status = (m) => JSON.parse(ok(m, ['sync', 'status', '--json']).out).sync;
const config = (m) => JSON.parse(fs.readFileSync(path.join(m.home, 'config.json'), 'utf8'));

async function until(what, fn, ms = 20_000) {
  const t = Date.now();
  for (;;) {
    if (await fn()) return;
    if (Date.now() - t > ms) assert.fail(`${what}: not within ${ms} ms`);
    await new Promise((r) => setTimeout(r, 50));
  }
}

/** Runs `fn(call)` on a client over stdio, or over the machine's HTTP service. */
async function session(m, transport, fn) {
  const c = new Client({ name: 'default-space-test', version: '1' });
  await c.connect(transport === 'http' ? new StreamableHTTPClientTransport(new URL(m.service.url), { requestInit: { headers: testOwner(m.env) } }) : new StdioClientTransport({ ...srvT(), env: m.env, stderr: 'pipe' }));
  try {
    return await fn(async (name, args) => {
      const r = await c.callTool({ name, arguments: args });
      return { text: r.content.map((x) => x.text).join('\n'), isError: Boolean(r.isError) };
    });
  } finally {
    await c.close();
  }
}

const page = (title, body) => `---\ntitle: ${title}\ntype: project\n---\n\n# ${title}\n\n${body}\n`;
const md = (dir) => (fs.existsSync(dir) ? fs.readdirSync(dir).filter((f) => f.endsWith('.md')).map((f) => fs.readFileSync(path.join(dir, f), 'utf8')) : []);

describe('a per-machine default space', { timeout: 180_000 }, () => {
  let studio;
  let laptop;
  let followed; // the studio's machine:local, as the laptop holds it
  let followedDir;

  before(async () => {
    [studio, laptop] = await Promise.all([machine('studio'), machine('laptop')]);
    for (const m of [studio, laptop]) ok(m, ['serve', '--init']);
    fs.writeFileSync(path.join(studio.wiki, 'pages', 'studio-rack.md'), page('Studio rack', 'Rack three holds the render nodes.'));
    fs.writeFileSync(path.join(laptop.wiki, 'pages', 'laptop-dock.md'), page('Laptop dock', 'The dock has two monitors.'));
    for (const m of [studio, laptop]) m.service = await startService(m.env);
    await until('the studio founded machine:local', () => status(studio).spaces?.some((s) => s.address === 'machine:local'), 60_000);
    const inv = JSON.parse(ok(studio, ['invite', 'machine:local', '--level', 'write', '--json']).out);
    const r = cli(laptop, ['join', inv.invite, '--at', `127.0.0.1:${studio.port}`, '--json'], `${inv.code}\n`);
    assert.equal(r.code, 0, r.err);
    followed = JSON.parse(r.out).followed[0].address;
    assert.match(followed, /^machine:local~[a-z2-7]{6}$/, 'held beside the laptop\'s own machine:local');
    followedDir = path.join(laptop.wiki, 'spaces', 'machine', followed.split(':')[1]);
    await until('the studio rack page reached the laptop', () => fs.existsSync(path.join(followedDir, 'pages', 'studio-rack.md')), 60_000);
  });
  after(async () => {
    for (const m of [studio, laptop]) await m.service?.stop();
  });

  test('without a default, a call that names no space reads the laptop\'s own machine:local', async () => {
    await session(laptop, 'stdio', async (call) => {
      const start = await call('context_start', { app: 'test', topic: 'rack' });
      assert.match(start.text, /laptop-dock/);
      assert.doesNotMatch(start.text, /studio-rack/);
      assert.doesNotMatch(start.text, /default space/);
    });
    assert.match(ok(laptop, ['spaces', 'default']).out, /No default space is set/);
  });

  test('`spaces default` refuses a space this machine does not hold and writes nothing', () => {
    for (const bad of ['project:missing', 'machine:local~abc234', 'not-a-space']) {
      const r = cli(laptop, ['spaces', 'default', bad]);
      assert.notEqual(r.code, 0, bad);
    }
    assert.equal(config(laptop).defaultSpace, undefined);
  });

  test('a default set while the service runs applies to the next call, over stdio and HTTP', async () => {
    const r = ok(laptop, ['spaces', 'default', followed]);
    assert.match(r.out, /now this machine's default space/);
    assert.equal(config(laptop).defaultSpace, followed);
    assert.match(config(laptop).defaultSpaceId, /^spc_/, 'and the chain it was set for');
    // The followed space's own PROTOCOL.md may be a stale copy: a default serves this machine's.
    fs.writeFileSync(path.join(followedDir, 'PROTOCOL.md'), '# STALE RULES from a copy\n');
    assert.equal(config(laptop).writeMode, 'curated', 'the other keys are kept');
    assert.equal(ok(laptop, ['spaces', 'default']).out.trim(), followed);
    const list = JSON.parse(ok(laptop, ['spaces', '--json']).out);
    assert.deepEqual(list.spaces.filter((s) => s.default).map((s) => s.space), [followed]);
    assert.match(ok(laptop, ['spaces']).out, new RegExp(`${followed}.*this machine's default`));
    for (const transport of ['stdio', 'http']) {
      await session(laptop, transport, async (call) => {
        const start = await call('context_start', { app: 'test', topic: 'rack' });
        assert.equal(start.isError, false, start.text);
        assert.match(start.text, /studio-rack/, `${transport}: the followed space's pages`);
        assert.doesNotMatch(start.text, /laptop-dock/);
        assert.doesNotMatch(start.text, /STALE RULES/, `${transport}: the rules are this machine's`);
        assert.ok(start.text.includes(`Space: ${followed} (this machine's default space)`), `${transport}: says where it is\n${start.text}`);
        const search = await call('context_search', { query: 'render nodes' });
        assert.match(search.text, /Studio rack/);
        const read = await call('context_read', { target: 'studio-rack' });
        assert.match(read.text, /Rack three/);
      });
    }
  });

  test('a machine that follows its memory needs no agent; `xenolith root` says whose it uses', async () => {
    const proc = spawn(...curatorCmd('--parent-stdin'), { env: { ...laptop.env, FAKE_CODEX_MODE: 'signed-out' }, stdio: ['pipe', 'ignore', 'ignore'] });
    const ended = new Promise((r) => proc.on('exit', r));
    try {
      const report = async () => (await fetch(`http://127.0.0.1:${laptop.service.port}/api/status`, {headers:testOwner(laptop.env)})).json();
      await until("the laptop's curator found no agent", async () => (await report()).curator?.signedIn === false);
      assert.deepEqual((await report()).attention, [], 'its notes go to the studio');
      assert.deepEqual([JSON.parse(ok(laptop, ['root', '--json']).out).root, JSON.parse(ok(studio, ['root', '--json']).out).root], [false, true]);
      assert.notEqual(cli(laptop, ['root', 'follow', 'machine:local']).code, 0, 'its own memory is not followed');
      ok(laptop, ['root', 'here']);
      assert.deepEqual((await report()).attention.map((a) => a.id), ['agent'], 'its own memory does need one');
      ok(laptop, ['root', 'follow']);
      assert.equal(JSON.parse(ok(laptop, ['root', '--json']).out).space, followed);
    } finally {
      proc.stdin.end();
      await ended;
    }
  });

  test('a note with no space lands in the curator\'s inbox; an explicit space still wins', async () => {
    await session(laptop, 'stdio', async (call) => {
      const saved = await call('context_log', { app: 'test', title: 'Rack three gets a fan', body: 'Logged on the laptop with no space.' });
      assert.equal(saved.isError, false, saved.text);
      const own = await call('context_log', { app: 'test', space: 'machine:local', title: 'Dock needs a cable', body: 'Logged to the laptop itself.' });
      assert.equal(own.isError, false, own.text);
      const start = await call('context_start', { app: 'test', topic: 'dock', space: 'machine:local' });
      assert.match(start.text, /laptop-dock/, 'an explicit space reaches its own');
      assert.doesNotMatch(start.text, /default space/);
    });
    await until("the note reached the studio's inbox", () => md(path.join(studio.wiki, 'inbox')).some((n) => n.includes('Rack three gets a fan')));
    assert.ok(!md(path.join(studio.wiki, 'inbox')).some((n) => n.includes('Dock needs a cable')), 'the laptop\'s own note stayed on the laptop');
    assert.ok(md(path.join(laptop.wiki, 'inbox')).some((n) => n.includes('Dock needs a cable')), 'it is in the laptop\'s own inbox');
    assert.ok(!md(path.join(laptop.wiki, 'inbox')).some((n) => n.includes('Rack three gets a fan')));
  });

  test('`xenolith note` and the session hook use the default too', async () => {
    const noted = ok(laptop, ['note', 'Rack four is cold', '--body', 'From the laptop shell.']).out;
    assert.ok(noted.includes(`in ${followed}`), noted);
    await until("the note reached the studio's inbox", () => md(path.join(studio.wiki, 'inbox')).some((n) => n.includes('Rack four is cold')));
    assert.ok(!md(path.join(laptop.wiki, 'inbox')).some((n) => n.includes('Rack four is cold')), "not to the laptop's own inbox");
    const h = spawnSync(...hookCmd(), { env: laptop.env, encoding: 'utf8', input: '' });
    const ctx = JSON.parse(h.stdout).hookSpecificOutput.additionalContext;
    assert.ok(ctx.includes(`Space: ${followed} (this machine's default space)`), ctx);
  });

  test('the window stays on machine:local: only `xenolith note` takes the default', async () => {
    const key = JSON.parse(fs.readFileSync(path.join(laptop.home, 'runtime', 'owner.key'), 'utf8')).key;
    const owner = { 'X-Xenolith': 'ui', 'X-Xenolith-Owner': key, 'Content-Type': 'application/json' };
    const base = `http://127.0.0.1:${laptop.service.port}`;
    const posted = await fetch(`${base}/api/note`, { method: 'POST', headers: owner, body: JSON.stringify({ title: 'From the window', body: 'x' }) });
    assert.equal(posted.status, 201);
    assert.equal((await posted.json()).space, 'machine:local', 'the reply names the space');
    const inbox = async (q) => (await (await fetch(`${base}/api/inbox${q}`, { headers: owner })).json()).notes.map((n) => n.title).join('|');
    assert.match(await inbox(''), /From the window/, 'the window reads machine:local with no space');
    assert.match(await inbox(''), /Dock needs a cable/);
    assert.doesNotMatch(await inbox(`?space=${followed}`), /From the window/);
  });

  test('a default that names a space this machine does not hold falls back to machine:local, says so, and starts nothing', async () => {
    for (const bad of ['project:atlas', 'machine:local~abc234', 'nonsense']) {
      const c = config(laptop);
      c.defaultSpace = bad;
      fs.writeFileSync(path.join(laptop.home, 'config.json'), JSON.stringify(c));
      for (const transport of ['stdio', 'http']) {
        await session(laptop, transport, async (call) => {
          const start = await call('context_start', { app: 'test', topic: 'dock' });
          assert.equal(start.isError, false, start.text);
          assert.match(start.text, /laptop-dock/, `${bad} over ${transport}: machine:local`);
          assert.match(start.text, new RegExp(`Problem: .*defaultSpace "${bad}".*machine:local`), start.text);
          const saved = await call('context_log', { app: 'test', title: `Under ${bad.replace(/\W/g, ' ')}`, body: 'Goes to machine:local, whatever the setting says.' });
          assert.equal(saved.isError, false, saved.text);
        });
      }
      assert.ok(!fs.existsSync(path.join(laptop.wiki, 'spaces', 'project', 'atlas')), 'no space was started');
      assert.ok(!fs.existsSync(path.join(laptop.wiki, 'spaces', 'machine', 'local~abc234')));
      const doctor = ok(laptop, ['doctor']).out;
      assert.match(doctor, /! default space: .*defaultSpace/, doctor);
      assert.equal(JSON.parse(ok(laptop, ['doctor', '--json']).out).defaultSpace.set, true);
    }
    assert.ok(md(path.join(laptop.wiki, 'inbox')).some((n) => n.includes('Under project atlas')), 'the note went to machine:local');
  });

  test('a folder planted at an address this machine holds no chain for is never the default', async () => {
    const planted = path.join(laptop.wiki, 'spaces', 'project', 'planted');
    fs.mkdirSync(path.join(planted, 'pages'), { recursive: true });
    fs.mkdirSync(path.join(planted, 'inbox'), { recursive: true });
    assert.notEqual(cli(laptop, ['spaces', 'default', 'project:planted']).code, 0, 'the command refuses it');
    const c = config(laptop);
    c.defaultSpace = 'project:planted';
    c.defaultSpaceId = c.defaultSpaceId ?? 'spc_none';
    fs.writeFileSync(path.join(laptop.home, 'config.json'), JSON.stringify(c));
    await session(laptop, 'stdio', async (call) => {
      const start = await call('context_start', { app: 'test', topic: 'dock' });
      assert.match(start.text, /laptop-dock/);
      assert.match(start.text, /Problem: .*project:planted/);
      await call('context_log', { app: 'test', title: 'Not for the planted folder', body: 'x' });
    });
    assert.deepEqual(md(path.join(planted, 'inbox')), [], 'nothing went to the planted folder');
    assert.ok(md(path.join(laptop.wiki, 'inbox')).some((n) => n.includes('Not for the planted folder')));
    fs.rmSync(planted, { recursive: true, force: true });
  });

  test('a default whose folder has gone is not started again by a call', async () => {
    ok(laptop, ['spaces', 'default', followed]);
    // The service holds the folder open, and Windows won't move a folder with open handles: stop
    // it first, then make the folder go away, as a person deleting it would.
    await laptop.service.stop();
    laptop.service = null;
    const backup = path.join(tmp, 'followed-backup');
    fs.renameSync(followedDir, backup);
    try {
      await session(laptop, 'stdio', async (call) => {
        const saved = await call('context_log', { app: 'test', title: 'Written while the folder is gone', body: 'Goes to machine:local.' });
        assert.equal(saved.isError, false, saved.text);
        const start = await call('context_start', { app: 'test', topic: 'dock' });
        assert.match(start.text, /laptop-dock/, 'machine:local, not the missing space');
      });
      assert.ok(!fs.existsSync(followedDir), 'the call did not make the folder');
      assert.ok(md(path.join(laptop.wiki, 'inbox')).some((n) => n.includes('Written while the folder is gone')));
    } finally {
      fs.rmSync(followedDir, { recursive: true, force: true });
      fs.renameSync(backup, followedDir);
      laptop.service = await startService(laptop.env);
    }
  });

  test('--clear puts machine:local back', async () => {
    ok(laptop, ['spaces', 'default', '--clear']);
    assert.equal(config(laptop).defaultSpace, undefined);
    await session(laptop, 'http', async (call) => {
      const start = await call('context_start', { app: 'test', topic: 'dock' });
      assert.match(start.text, /laptop-dock/);
      assert.doesNotMatch(start.text, /Problem|default space/);
    });
  });
});
