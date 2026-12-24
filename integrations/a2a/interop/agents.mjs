// Starts an interop agent (agent.py, agent.mjs) and waits until it answers.
import { spawn } from 'node:child_process';
import http from 'node:http';
import { createServer } from 'node:net';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));

const freePort = () =>
  new Promise((done) => {
    const s = createServer().listen(0, '127.0.0.1', () => {
      const { port } = s.address();
      s.close(() => done(port));
    });
  });

const connects = (port) =>
  new Promise((done) => {
    const r = http.get({ host: '127.0.0.1', port, path: '/', timeout: 2000 }, (a) => (a.resume(), done(true)));
    // A TLS server hangs up on plain HTTP: it's there all the same.
    r.on('error', (e) => done(e.code !== 'ECONNREFUSED'));
    r.on('timeout', () => (r.destroy(), done(true)));
  });

/** `{ port, stop }` of the agent `script`, run by `cmd`. `tls` is its
 * certificate and key, for https. */
export async function startAgent(cmd, script, { env, tls = [] }) {
  const port = await freePort();
  const child = spawn(cmd, [join(here, script), String(port), ...tls], { env, stdio: ['ignore', 'ignore', 'pipe'] });
  let err = '';
  child.stderr.on('data', (d) => (err += d));
  let gone = false;
  child.on('close', () => (gone = true));
  child.on('error', (e) => (err += e.message));
  for (let tries = 0; !(await connects(port)); tries++) {
    if (gone || tries > 120) {
      child.kill();
      throw new Error(`${script} didn't start:\n${err.slice(-2000)}`);
    }
    await new Promise((done) => setTimeout(done, 250));
  }
  return { port, stop: () => child.kill() };
}
