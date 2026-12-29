import { enrollTest, testOwner } from './impl.mjs';
// The agents behind the curator and Ask, end to end against stand-ins for Claude Code and Codex
// (test/fixtures/): which one a default uses, how Claude Code is started, what happens when a
// sign-in goes, and the ways out /status offers (xenolith_core::agents, attention).

import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import fsp from 'node:fs/promises';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { after, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { curatorCmd, rustBin, srv, srvT } from './impl.mjs';

const fixtures = fileURLToPath(new URL('./fixtures/', import.meta.url));
const tmp = fs.realpathSync.native(await fsp.mkdtemp(path.join(os.tmpdir(), 'xenolith-agents-')));
if (!process.env.XENOLITH_KEEP_TEST_TMP) after(() => fsp.rm(tmp, { recursive: true, force: true, maxRetries: 5 }).catch(() => {}));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function waitFor(fn, label, timeoutMs = 25_000) {
  const deadline = Date.now() + timeoutMs;
  for (;;) {
    const v = await fn();
    if (v) return v;
    if (Date.now() > deadline) throw new Error(`timed out waiting for ${label}`);
    await sleep(100);
  }
}

/** A running service and curator with both agents. `claude`, `codex`: the stand-ins' modes. */
async function start(name, { claude = 'normal', codex = 'normal', curator = {} } = {}) {
  const dir = path.join(tmp, name);
  const [wikiDir, home] = [path.join(dir, 'wiki'), path.join(dir, 'home')];
  fs.mkdirSync(home, { recursive: true });
  const modes = { claude: path.join(dir, 'claude-mode'), codex: path.join(dir, 'codex-mode') };
  const setMode = (agent, mode) => fs.writeFileSync(modes[agent], mode);
  setMode('claude', claude);
  setMode('codex', codex);
  fs.writeFileSync(
    path.join(home, 'config.json'),
    JSON.stringify({
      writeMode: 'curated',
      curator: { claudePath: path.join(fixtures, 'fake-claude.mjs'), codexPath: path.join(fixtures, 'fake-codex.mjs'), codexUserHome: path.join(dir, 'user-codex'), lint: 'off', debounceSeconds: 0.2, maxWaitSeconds: 1, pollSeconds: 1, timeoutSeconds: 30, ...curator },
    }),
  );
  const env = {
    ...process.env,
    XENOLITH_DIR: wikiDir,
    XENOLITH_HOME: home,
    FAKE_CLAUDE_MODE_FILE: modes.claude,
    FAKE_CODEX_MODE_FILE: modes.codex,
    FAKE_CLAUDE_LOG: path.join(dir, 'claude.jsonl'),
    FAKE_CODEX_LOG: path.join(dir, 'codex.jsonl'),
    // What a session of the person's would leave in the environment.
    CLAUDECODE: '1',
    ANTHROPIC_API_KEY: 'not-a-key',
    ANTHROPIC_BASE_URL: 'http://127.0.0.1:9',
    CLAUDE_CODE_USE_BEDROCK: '1',
  };
  enrollTest(env);
  for (const k of ['XENOLITH_WRITE_MODE', 'XENOLITH_FAULT', 'FAKE_CODEX_MODE', 'FAKE_CLAUDE_MODE']) delete env[k];
  const server = spawn(...srv('--http', '--port', '0', '--parent-stdin'), { env, stdio: ['pipe', 'pipe', 'pipe'] });
  const port = await new Promise((resolve, reject) => {
    let err = '';
    server.stderr.on('data', (d) => {
      err += d;
      const m = err.match(/listening on http:\/\/127\.0\.0\.1:(\d+)\/mcp/);
      if (m) resolve(Number(m[1]));
    });
    server.on('exit', () => reject(new Error(err)));
  });
  const proc = spawn(...curatorCmd('--parent-stdin'), { env, stdio: ['pipe', 'pipe', 'pipe'] });
  let log = '';
  proc.stderr.on('data', (d) => (log += d));
  const ended = new Promise((r) => proc.on('exit', r));
  const client = new Client({ name: 'claude-code', version: '1.0.0' });
  await client.connect(new StdioClientTransport({ ...srvT(), env, stderr: 'pipe' }));
  const req = (method, p, body, headers = { 'X-Xenolith': 'ui' }) =>
    new Promise((resolve, reject) => {
      const r = http.request({ host: '127.0.0.1', port, path: p, method, headers: { 'Content-Type': 'application/json', ...testOwner(env), ...headers } }, (res) => {
        let text = '';
        res.on('data', (c) => (text += c));
        res.on('end', () => resolve({ status: res.statusCode, json: JSON.parse(text) }));
      });
      r.on('error', reject);
      r.end(body && JSON.stringify(body));
    });
  const lines = (agent) => (fs.existsSync(env[`FAKE_${agent}_LOG`]) ? fs.readFileSync(env[`FAKE_${agent}_LOG`], 'utf8').trim().split('\n').map((l) => JSON.parse(l)) : []);
  return {
    dir,
    home,
    wikiDir,
    env,
    req,
    setMode,
    log: () => log,
    status: async () => (await req('GET', '/api/status')).json,
    note: async (title, slug) => {
      const r = await client.callTool({ name: 'context_log', arguments: { app: 'claude-code', source: 'user', title, body: `${title}.`, pages: [slug] } });
      assert.ok(!r.isError, JSON.stringify(r.content));
    },
    filed: (slug) => waitFor(() => fs.existsSync(path.join(wikiDir, 'pages', `${slug}.md`)), `${slug} to be filed; the curator said:\n${log}`),
    runs: { claude: () => lines('CLAUDE').filter((l) => l.args.includes('--json-schema')), codex: () => lines('CODEX').filter((l) => l.args.includes('exec')) },
    stop: async () => {
      await client.close();
      proc.stdin.end();
      server.stdin.end();
      await ended;
    },
  };
}

const opt = (args, n) => args[args.indexOf(n) + 1];

describe('agents', { concurrency: 3 }, () => {
  test('by default the curator and Ask run on Claude Code with Sonnet 5.6, apart from the person’s own setup', async () => {
    const E = await start('default');
    try {
      await E.note('Fixed the shed roof', 'shed');
      await E.filed('shed');
      const [run] = E.runs.claude();
      assert.equal(E.runs.codex().length, 0);
      assert.deepEqual([opt(run.args, '--model'), opt(run.args, '--effort'), opt(run.args, '--setting-sources'), opt(run.args, '--tools')], ['claude-sonnet-5-6', 'medium', '', '']);
      for (const f of ['--strict-mcp-config', '--no-session-persistence', '--disable-slash-commands']) assert.ok(run.args.includes(f), f);
      assert.ok(!run.args.includes('--mcp-config'), 'the curator gets no tools');
      assert.deepEqual([run.claudecode, run.apiKey, run.elsewhere], [false, false, false], 'the sign-in is the account’s, never an API key, a gateway or a cloud provider left in the environment');

      const { json } = await E.req('POST', '/api/ask', { question: 'What was done to the shed roof?' });
      const a = await waitFor(async () => {
        const r = (await E.req('GET', `/api/ask?id=${json.id}`)).json;
        return !['queued', 'running'].includes(r.status) && r;
      }, 'the answer');
      assert.equal(a.status, 'done', JSON.stringify(a));
      assert.equal(a.result.sources[0].target, 'shed');
      const ask = E.runs.claude().at(-1).args;
      assert.deepEqual(Object.keys(JSON.parse(opt(ask, '--mcp-config')).mcpServers), ['wiki'], 'Ask gets the read-only wiki tools alone');
      assert.match(opt(ask, '--allowedTools'), /^mcp__wiki__context_\w+(,mcp__wiki__context_\w+)*$/);

      const m = await waitFor(async () => {
        const r = (await E.req('GET', '/api/models')).json;
        return r.available?.models.some((x) => x.harness === 'claude') && r;
      }, 'Claude’s model list');
      assert.deepEqual(m.available.models.filter((x) => x.harness === 'claude').map((x) => [x.slug, x.listed]), [['claude-opus-5-6', true], ['claude-sonnet-5-6', true], ['claude-sonnet-5-5', false]]);
      assert.deepEqual(m.agents.map((x) => [x.id, x.ready]), [['claude', true], ['codex', true]]);
      for (const f of ['models.json', 'agents.json']) assert.ok(!fs.readFileSync(path.join(E.wikiDir, '.curator', f), 'utf8').includes('someone@example.test'), f);
      // Switching takes one call and no restart.
      assert.equal((await E.req('POST', '/api/models', { role: 'curator', model: 'gpt-6.1-sol' })).status, 200);
      await E.note('Painted the fence', 'fence');
      await E.filed('fence');
      assert.equal(opt(E.runs.codex().at(-1).args, '-m'), 'gpt-6.1-sol');
      assert.deepEqual((await E.status()).attention, []);
    } finally {
      await E.stop();
    }
  });

  test('a default moves to the agent that can run, with nothing for the person to do', async () => {
    const E = await start('failover', { claude: 'refused' });
    try {
      await E.note('Fixed the shed roof', 'shed');
      await E.filed('shed');
      assert.equal(E.runs.claude().length, 1, 'it said it was signed in, so it was tried, once');
      assert.equal(opt(E.runs.codex()[0].args, '-m'), 'gpt-6.1-sol');
      const s = await waitFor(async () => {
        const r = await E.status();
        return r.queue.pending === 0 && r;
      }, 'an empty queue');
      assert.deepEqual(s.attention, []);
      assert.equal(s.health, 'ok');
    } finally {
      await E.stop();
    }
  });

  test('a chosen model stays with its maker: /status offers the other agent, and the button works', async () => {
    const E = await start('chosen');
    try {
      assert.equal((await E.req('POST', '/api/models', { role: 'curator', model: 'claude-opus-5-6' })).status, 200);
      E.setMode('claude', 'refused');
      await E.note('Fixed the shed roof', 'shed');
      const item = await waitFor(async () => (await E.status()).attention.find((a) => a.id === 'agent'), 'the item');
      assert.match(item.text, /signed out of Claude: its sign-in was refused \(1 note\(s\) waiting\)/);
      assert.match(item.command, /xenolith.* sign-in claude$/);
      assert.equal(E.runs.codex().length, 0, 'the notes never went to another company unasked');
      await sleep(2500);
      assert.equal(E.runs.claude().length, 1, 'a refused sign-in is not tried in a loop');
      const cli = spawnSync(rustBin(), ['models'], { env: E.env, encoding: 'utf8' });
      assert.match(cli.stdout, /Curator: claude-opus-5-6, medium reasoning \(chosen\)/);
      const fix = item.fixes[0];
      assert.equal(fix.do, 'model');
      assert.equal((await E.req('POST', '/api/models', { role: fix.role, model: fix.model })).status, 200);
      await E.filed('shed');
      assert.equal(E.runs.codex().length, 1);
      await waitFor(async () => (await E.status()).attention.length === 0, 'nothing left to attend to');
    } finally {
      await E.stop();
    }
  });

  test('`xenolith sign-in` ends it at once when no agent could run', async () => {
    const E = await start('sign-in', { claude: 'signed-out', codex: 'signed-out' });
    try {
      await E.note('Fixed the shed roof', 'shed');
      const item = await waitFor(async () => (await E.status()).attention.find((a) => a.id === 'agent' && /waiting/.test(a.text)), 'the item');
      assert.deepEqual(item.fixes.map((f) => f.do), ['copy', 'go', 'look']);
      assert.equal(E.runs.claude().length + E.runs.codex().length, 0, 'no run without a sign-in');
      const r = spawnSync(rustBin(), ['sign-in', 'claude'], { env: E.env, encoding: 'utf8' });
      assert.equal(r.status, 0, r.stderr);
      assert.match(r.stdout, /Claude Code is ready\./);
      await E.filed('shed');
      assert.equal(spawnSync(rustBin(), ['sign-in', 'grok'], { env: E.env }).status, 2);
    } finally {
      await E.stop();
    }
  });

  test('failed notes get another round, and looking again needs the window’s header', async () => {
    const E = await start('retry', { claude: 'signed-out', codex: 'bad-json', curator: { maxAttempts: 1 } });
    try {
      await E.note('Fixed the shed roof', 'shed');
      const item = await waitFor(async () => (await E.status()).attention.find((a) => a.id === 'failed-notes'), 'a failed note');
      assert.equal(item.fixes[0].do, 'retry');
      for (const p of ['/api/curator', '/api/agents']) assert.equal((await E.req('POST', p, { retry: true }, {})).status, 403, p);
      E.setMode('codex', 'normal');
      assert.deepEqual((await E.req('POST', '/api/curator', { retry: true })).json, { retried: 1 });
      await E.filed('shed');
      E.setMode('claude', 'normal');
      assert.deepEqual((await E.req('POST', '/api/agents', {})).json, { asked: true });
      await waitFor(async () => (await E.status()).curator.harness === 'claude', 'the default to come back to Claude');
    } finally {
      await E.stop();
    }
  });

  test('the curator’s Codex uses the person’s own sign-in through a link, and none of their setup', { skip: process.platform === 'win32' && 'a link needs rights there' }, async () => {
    const user = path.join(tmp, 'link', 'user-codex');
    fs.mkdirSync(user, { recursive: true });
    fs.writeFileSync(path.join(user, 'auth.json'), '{}');
    const E = await start('link', { claude: 'signed-out' });
    try {
      await E.note('Fixed the shed roof', 'shed');
      await E.filed('shed');
      const [run] = E.runs.codex();
      assert.notEqual(path.resolve(run.codexHome), user);
      assert.equal(fs.readlinkSync(path.join(run.codexHome, 'auth.json')), path.join(user, 'auth.json'));
      assert.ok(!run.args.some((a) => a.includes('forced_login_method')), 'that setting would sign the person out of an API key');
    } finally {
      await E.stop();
    }
  });
});
