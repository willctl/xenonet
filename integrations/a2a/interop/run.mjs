// Interop for real, both ways: XenoNet's A2A side behind its front door,
// called by the official SDKs' clients, and XenoNet's client calling agents
// on the same SDKs' servers. It prints the matrix and compares it with the
// one kept (contract/interop.json), or keeps it with --write.
//
//   cargo build -p xenonet-a2a -p xenonet-service --examples
//   node integrations/a2a/interop/run.mjs <scratch folder> <cargo's target folder> [--write]
//
// The SDKs go in the scratch folder, at the versions integration.json
// names, or are taken from it when they're there. Everything stays on
// 127.0.0.1.
import { spawn } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { startAgent } from './agents.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const root = join(here, '..', '..', '..');
const kept = join(here, '..', 'contract', 'interop.json');
const [dir, target] = process.argv.slice(2).map((p) => resolve(p));
const write = process.argv.includes('--write');
const python = join(dir, 'venv', process.platform === 'win32' ? 'Scripts/python.exe' : 'bin/python');
const js = join(dir, 'js');
const exe = (name) => join(target, 'debug', 'examples', process.platform === 'win32' ? `${name}.exe` : name);
const TOKEN = 'tok-remote-0123456789abcdef';

/** Runs a program to its end: its output's JSON lines. */
function lines(cmd, args, env = {}, timeout = 90_000) {
  return new Promise((done, fail) => {
    const p = spawn(cmd, args, { env: { ...process.env, ...env }, stdio: ['ignore', 'pipe', 'pipe'], timeout });
    let out = '';
    let err = '';
    p.stdout.on('data', (d) => (out += d));
    p.stderr.on('data', (d) => (err += d));
    p.on('error', fail);
    p.on('close', (code) => {
      const read = out.split('\n').filter((l) => l.startsWith('{')).map((l) => JSON.parse(l));
      if (code === 0) done(read);
      else fail(new Error(`${cmd} ${args[0] ?? ''} ended with ${code}:\n${err.slice(-2000)}`));
    });
  });
}

const versions = Object.fromEntries(JSON.parse(readFileSync(join(here, '..', 'integration.json'), 'utf8')).upstream.map((u) => [u.name, u.verified]));
mkdirSync(js, { recursive: true });
if (!existsSync(python)) {
  await lines('python3', ['-m', 'venv', join(dir, 'venv')]);
  await lines(python, ['-m', 'pip', '-q', 'install', `a2a-sdk[http-server]==${versions['a2a-sdk']}`, 'uvicorn'], {}, 300_000);
}
if (!existsSync(join(js, 'node_modules'))) {
  await lines('npm', ['install', '--prefix', js, '--no-audit', '--no-fund', `@a2a-js/sdk@${versions['@a2a-js/sdk']}`, 'express@5'], {}, 300_000);
}

/** The SDKs' clients, at XenoNet's door. */
async function inbound(cmd, script) {
  // A door each: an actor's messages are counted by the hour.
  const door = spawn(exe('a2a_door'), [], { stdio: ['pipe', 'pipe', 'inherit'] });
  try {
    const { url, token } = await new Promise((done, fail) => {
      door.stdout.once('data', (d) => done(JSON.parse(d)));
      door.once('error', fail);
      door.once('close', () => fail(new Error("XenoNet's door didn't open")));
    });
    const seen = await lines(cmd, [join(here, script), url], { A2A_JS: js, A2A_TOKEN: token });
    return seen.map((l) => JSON.parse(JSON.stringify(l).replaceAll(url, 'http://door')));
  } finally {
    door.stdin.end();
  }
}

/** XenoNet's client, at an agent on an SDK's server, over TLS. */
async function outbound(cmd, script) {
  const fixtures = join(root, 'adapters', 'a2a', 'tests', 'fixtures');
  const { port, stop } = await startAgent(cmd, script, {
    env: { ...process.env, A2A_JS: js, A2A_TOKEN: TOKEN },
    tls: [join(fixtures, 'localhost.pem'), join(fixtures, 'localhost.key')],
  });
  try {
    const seen = await lines(exe('a2a_call'), [`https://localhost:${port}`, `localhost:${port}`, join(fixtures, 'ca.pem')], { A2A_TOKEN: TOKEN });
    return JSON.parse(JSON.stringify(seen).replaceAll(`localhost:${port}`, 'agent'));
  } finally {
    stop();
  }
}

/** Task ids and the like differ by run. */
const steady = (list) =>
  JSON.parse(JSON.stringify(list).replace(/(?:msg_|ctx_)?[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g, '<id>'));

const matrix = {
  'calls XenoNet': { 'a2a-sdk': steady(await inbound(python, 'client.py')), '@a2a-js/sdk': steady(await inbound(process.execPath, 'client.mjs')) },
  'XenoNet calls': { 'a2a-sdk': steady(await outbound(python, 'agent.py')), '@a2a-js/sdk': steady(await outbound(process.execPath, 'agent.mjs')) },
};
// A case a line, so a change reads as one.
const text = `{\n${Object.entries(matrix)
  .map(([way, sdks]) => `  ${JSON.stringify(way)}: {\n${Object.entries(sdks).map(([sdk, list]) => `    ${JSON.stringify(sdk)}: [\n${list.map((l) => `      ${JSON.stringify(l)}`).join(',\n')}\n    ]`).join(',\n')}\n  }`)
  .join(',\n')}\n}\n`;
process.stdout.write(text);
if (write) writeFileSync(kept, text);
else if (!existsSync(kept) || readFileSync(kept, 'utf8') !== text) {
  console.error(`That isn't what ${kept} says: look at what changed, then keep it with --write.`);
  process.exitCode = 1;
}
