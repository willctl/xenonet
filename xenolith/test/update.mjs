// Installing and updating with nothing to answer: install.sh, install.ps1 and `xenolith update`,
// against a made-up releases server on this machine and into a fake home.

import assert from 'node:assert/strict';
import crypto from 'node:crypto';
import { spawn, spawnSync } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { after, before, describe, test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { buildIcons } from '../scripts/build-icons.mjs';
import { rustBin } from './impl.mjs';

const repo = fileURLToPath(new URL('..', import.meta.url));
const WIN = process.platform === 'win32';
const EXE = WIN ? '.exe' : '';
const VERSION = JSON.parse(fs.readFileSync(path.join(repo, 'package.json'), 'utf8')).version;
const target = WIN ? 'win32-x64' : `${process.platform}-${process.arch}`;
const tar = WIN ? path.join(process.env.SystemRoot, 'System32', 'tar.exe') : 'tar';
const tmp = fs.realpathSync.native(fs.mkdtempSync(path.join(os.tmpdir(), 'xenolith-update-')));
const files = new Map(); // a release's files, by "<tag>/<name>"
let releases = [];
let server;
let base;

/** Publishes `dir`'s contents as this machine's archive of `version`. `sum`: what SHA256SUMS says. */
function publish(version, dir, { sum, prerelease = false } = {}) {
  const folder = `xenolith-${version}-${target}`;
  const name = `${folder}.${WIN ? 'zip' : 'tar.gz'}`;
  const work = fs.mkdtempSync(path.join(tmp, 'archive-'));
  fs.cpSync(dir, path.join(work, folder), { recursive: true });
  const made = spawnSync(tar, [WIN ? '-acf' : '-czf', name, folder], { cwd: work, encoding: 'utf8' });
  assert.equal(made.status, 0, made.stderr);
  const bytes = fs.readFileSync(path.join(work, name));
  const tag = `xenolith-v${version}`;
  files.set(`${tag}/${name}`, bytes);
  files.set(`${tag}/SHA256SUMS`, `${sum ?? crypto.createHash('sha256').update(bytes).digest('hex')}  ${name}\n`);
  releases.unshift({ tag_name: tag, name: `Xenolith ${version}, a release`, draft: false, prerelease, assets: [{ name }, { name: 'SHA256SUMS' }] });
}

// The server answers while a program runs, so nothing here may block: spawn, not spawnSync.
function run(cmd, args, env) {
  return new Promise((resolve) => {
    const p = spawn(cmd, args, { env, stdio: ['ignore', 'pipe', 'pipe'] });
    let out = '';
    let err = '';
    p.stdout.on('data', (d) => (out += d));
    p.stderr.on('data', (d) => (err += d));
    p.on('error', (e) => resolve({ status: -1, out, err: e.message }));
    p.on('close', (status) => resolve({ status, out, err }));
  });
}

function home(name) {
  const dir = path.join(tmp, name);
  fs.mkdirSync(dir);
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith('XENOLITH_')));
  return { dir, env: { ...env, HOME: dir, XDG_CACHE_HOME: path.join(dir, '.cache'), XENOLITH_HOME: path.join(dir, 'home'), XENOLITH_RELEASES: base } };
}
const caches = (dir) => fs.readdirSync(dir, { recursive: true }).filter((f) => /update-[0-9a-f]{8}/.test(String(f)));

describe('installing with nothing to answer', { timeout: 300_000 }, () => {
  before(async () => {
    server = http.createServer((req, res) => {
      if (req.url === '/releases') return res.setHeader('Content-Type', 'application/json').end(JSON.stringify(releases, null, 2));
      const body = files.get(decodeURIComponent(req.url.replace('/download/', '')));
      if (!body) res.statusCode = 404;
      res.end(body);
    });
    await new Promise((r) => server.listen(0, '127.0.0.1', r));
    base = `http://127.0.0.1:${server.address().port}`;
  });
  after(() => {
    server.close();
    fs.rmSync(tmp, { recursive: true, force: true, maxRetries: 5 });
  });

  test('the one-line installer gets the newest release, checks it and installs it', async () => {
    if (!fs.existsSync(path.join(repo, 'dist', 'icons', 'xenolith-healthy.ico'))) buildIcons({ outDir: path.join(repo, 'dist', 'icons'), preview: false });
    const payload = path.join(tmp, 'payload');
    fs.mkdirSync(payload);
    for (const n of [`xenolith${EXE}`, `xenolith-service${EXE}`, `xenolith-tray${EXE}`, 'WebView2Loader.dll']) {
      const from = path.join(path.dirname(rustBin()), n);
      if (fs.existsSync(from)) fs.copyFileSync(from, path.join(payload, n));
    }
    fs.cpSync(path.join(repo, 'dist', 'runtime', 'ui'), path.join(payload, 'ui'), { recursive: true });
    fs.cpSync(path.join(repo, 'dist', 'icons'), path.join(payload, 'icons'), { recursive: true });
    publish(VERSION, payload);
    publish('99.1.0', payload, { prerelease: true });
    releases.unshift({ tag_name: 'v99.0.0', name: 'XenoNet, not Xenolith', draft: false, prerelease: false, assets: [] });

    const h = home('fresh');
    const install = (...args) =>
      WIN
        ? run('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', path.join(repo, 'install.ps1'), ...args], h.env)
        : run('sh', [path.join(repo, 'install.sh'), ...args], h.env);
    let r = await install('--sandbox', h.dir, '--no-approve');
    assert.equal(r.status, 0, r.out + r.err);
    assert.match(r.out, new RegExp(`Getting Xenolith ${VERSION.replaceAll('.', '\\.')} `));
    assert.match(r.out, /MCP over stdio OK/);
    const settings = () => (fs.existsSync(path.join(h.dir, '.claude', 'settings.json')) ? fs.readFileSync(path.join(h.dir, '.claude', 'settings.json'), 'utf8') : '');
    assert.ok(!settings().includes('mcp__xenolith'));
    // Again, without the option: what the person chose stays, until they say otherwise.
    r = await install('--sandbox', h.dir);
    assert.equal(r.status, 0, r.out + r.err);
    assert.ok(!settings().includes('mcp__xenolith'), 'an update does not turn approval on again');
    r = await install('--sandbox', h.dir, '--approve');
    assert.ok(settings().includes('mcp__xenolith'), r.out + r.err);
    h.env.XENOLITH_RELEASES = 'http://example.test';
    assert.notEqual((await install('--sandbox', h.dir)).status, 0, 'no other server');
  });

  test('`xenolith update` says there is nothing newer, and never goes back', async () => {
    const h = home('current');
    releases = releases.filter((x) => x.tag_name !== 'xenolith-v0.1.0');
    releases.push({ tag_name: 'xenolith-v0.1.0', draft: false, prerelease: false, assets: releases.at(-1).assets });
    const r = await run(rustBin(), ['update'], h.env);
    assert.deepEqual([r.status, r.out.trim()], [0, `Xenolith ${VERSION} is up to date.`], r.err);
  });

  test('`xenolith update` installs a newer release, once it is what its sums say', { skip: WIN && 'the stand-in for a newer program is a shell script' }, async () => {
    const h = home('older');
    const next = path.join(tmp, 'next');
    fs.mkdirSync(next);
    fs.writeFileSync(path.join(next, 'xenolith'), `#!/bin/sh\n[ "$1" = --version ] && { echo xenolith 98.0.0; exit 0; }\necho "$@" > "${h.dir}/ran"\n`, { mode: 0o755 });
    publish('98.0.0', next, { sum: 'f'.repeat(64) });
    let r = await run(rustBin(), ['update', '--check', '--json'], h.env);
    assert.deepEqual(JSON.parse(r.out), { version: VERSION, latest: '98.0.0', update: true }, r.err);
    r = await run(rustBin(), ['update'], h.env);
    assert.equal(r.status, 1);
    assert.match(r.err, /is not what the release's SHA256SUMS says .*nothing was installed/);
    assert.ok(!fs.existsSync(path.join(h.dir, 'ran')));
    releases.shift();
    publish('98.0.0', next);
    r = await run(rustBin(), ['update', '--json', '--sandbox', h.dir], h.env);
    assert.deepEqual(JSON.parse(r.out), { version: '98.0.0', was: VERSION, updated: true }, r.err);
    assert.equal(fs.readFileSync(path.join(h.dir, 'ran'), 'utf8').trim(), `install --sandbox ${h.dir}`);
    assert.deepEqual(caches(h.dir), [], 'the download is gone');
    // A program that isn't the version its archive names is not installed.
    fs.writeFileSync(path.join(next, 'xenolith'), '#!/bin/sh\necho xenolith 1.0.0\n', { mode: 0o755 });
    publish('98.0.1', next);
    r = await run(rustBin(), ['update'], h.env);
    assert.equal(r.status, 1, r.out);
    assert.match(r.err, /98\.0\.1 does not run on this machine: xenolith 1\.0\.0/);
  });
});
