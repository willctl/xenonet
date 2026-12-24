// What the official A2A SDKs say and send, for the snapshots in contract/:
//
// - protocol.json: the methods, states, error codes and fields of A2A 1.0.
// - clients.json: each call as an SDK's client sends it, which XenoNet's
//   front door has to take (crates/xenonet-service/src/a2a/tests.rs).
// - agents.json: the card and the events an agent on an SDK's server
//   answers with, which XenoNet's client has to read
//   (adapters/a2a/src/wire.rs).
//
// The interop with XenoNet itself needs it built: interop/run.mjs.
import http from 'node:http';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { startAgent } from './interop/agents.mjs';

const script = (name) => fileURLToPath(new URL(`interop/${name}`, import.meta.url));
const TOKEN = 'tok-0123456789abcdef';
const WORDS = ['hello', 'chunks', 'bare', 'more', 'sign in', 'fail', 'reject', 'message'];

/** Ids and times, which differ by run, made the same: ids numbered as they
 * first appear in `v`. */
export function steady(v) {
  const ids = new Map();
  const text = JSON.stringify(v)
    .replace(/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/g, (id) => {
      if (!ids.has(id)) ids.set(id, `id-${ids.size + 1}`);
      return ids.get(id);
    })
    .replace(/\d{4}-\d\d-\d\dT[\d:.]+Z/g, '2026-01-01T00:00:00Z')
    .replace(/(localhost|127\.0\.0\.1):\d+/g, 'agent.example.com');
  return sorted(JSON.parse(text));
}

function sorted(v) {
  if (Array.isArray(v)) return v.map(sorted);
  if (v === null || typeof v !== 'object') return v;
  return Object.fromEntries(Object.keys(v).sort().map((k) => [k, sorted(v[k])]));
}

/** An agent that writes down each request it's sent, and answers enough of
 * each for a client to go on to its next. */
async function recorder() {
  const requests = [];
  const task = (state) => ({ id: 'task-1', contextId: 'ctx-1', status: { state }, history: [], artifacts: [] });
  const answers = {
    SendMessage: { result: { task: task('TASK_STATE_COMPLETED') } },
    SendStreamingMessage: { result: { task: task('TASK_STATE_COMPLETED') } },
    SubscribeToTask: { result: { task: task('TASK_STATE_COMPLETED') } },
    GetTask: { result: task('TASK_STATE_COMPLETED') },
    CancelTask: { result: task('TASK_STATE_CANCELED') },
    ListTasks: { result: { tasks: [], nextPageToken: '313a31', pageSize: 2, totalSize: 0 } },
  };
  const server = http.createServer((req, res) => {
    let body = '';
    req.on('data', (d) => (body += d));
    req.on('end', () => {
      if (req.method === 'GET') {
        res.setHeader('content-type', 'application/json');
        return res.end(
          JSON.stringify({
            name: 'XenoNet on home',
            description: 'Sessions',
            version: '0',
            supportedInterfaces: [{ url: `http://${req.headers.host}/a2a`, protocolBinding: 'JSONRPC', protocolVersion: '1.0' }],
            capabilities: { streaming: true, pushNotifications: false, extendedAgentCard: false },
            securitySchemes: { gateway: { httpAuthSecurityScheme: { scheme: 'Bearer' } } },
            defaultInputModes: ['text/plain'],
            defaultOutputModes: ['text/plain'],
            skills: [{ id: 'message-session', name: 'Message', description: 'Message', tags: ['x'] }],
          }),
        );
      }
      const { method, params, id } = JSON.parse(body);
      const pick = Object.fromEntries(['a2a-version', 'accept', 'content-type'].map((k) => [k, req.headers[k] ?? null]));
      requests.push({ method, id: typeof id, headers: pick, params });
      const answer = JSON.stringify({ jsonrpc: '2.0', id, ...(answers[method] ?? { error: { code: -32004, message: 'no' } }) });
      const stream = ['SendStreamingMessage', 'SubscribeToTask'].includes(method);
      res.setHeader('content-type', stream ? 'text/event-stream' : 'application/json');
      res.end(stream ? `data: ${answer}\n\n` : answer);
    });
  });
  await new Promise((done) => server.listen(0, '127.0.0.1', done));
  return { requests, url: `http://127.0.0.1:${server.address().port}`, stop: () => server.close() };
}

/** What an agent answers to each of WORDS. */
async function answers(port) {
  const base = `http://127.0.0.1:${port}`;
  const ask = async (method, params) => {
    const r = await fetch(`${base}/rpc`, {
      method: 'POST',
      headers: { 'content-type': 'application/json', accept: 'text/event-stream', 'a2a-version': '1.0', authorization: `Bearer ${TOKEN}` },
      body: JSON.stringify({ jsonrpc: '2.0', id: '1', method, params }),
    });
    return r.text();
  };
  const events = {};
  for (const words of WORDS) {
    const text = await ask('SendStreamingMessage', { message: { messageId: 'm-1', role: 'ROLE_USER', parts: [{ text: words }] } });
    events[words] = steady(text.split(/\r?\n/).filter((l) => l.startsWith('data:')).map((l) => JSON.parse(l.slice(5)).result));
  }
  return {
    card: steady(await (await fetch(`${base}/.well-known/agent-card.json`, { headers: { 'a2a-version': '1.0' } })).json()),
    events,
    'no such task': steady(JSON.parse(await ask('SubscribeToTask', { id: 'nope' }))),
  };
}

export async function probe({ dir, versions, run }) {
  const windows = process.platform === 'win32';
  const python = join(dir, 'venv', windows ? 'Scripts/python.exe' : 'bin/python');
  const js = join(dir, 'js');
  const must = async (...args) => {
    const r = await run(...args);
    if (r.code !== 0) throw new Error(`${args[0]} ${args[1].slice(0, 3).join(' ')} ended with ${r.code}: ${r.stderr.slice(-800)}`);
    return r.stdout;
  };
  await must(windows ? 'python' : 'python3', ['-m', 'venv', join(dir, 'venv')], {});
  await Promise.all([
    must(python, ['-m', 'pip', '-q', 'install', `a2a-sdk[http-server]==${versions['a2a-sdk']}`, 'uvicorn'], { timeout: 110_000 }),
    must('npm', ['install', '--prefix', js, '--no-audit', '--no-fund', `@a2a-js/sdk@${versions['@a2a-js/sdk']}`, 'express@5'], { timeout: 110_000 }),
  ]);
  const sdks = { 'a2a-sdk': [python, 'py'], '@a2a-js/sdk': [process.execPath, 'mjs'] };
  const env = { A2A_JS: js, A2A_TOKEN: TOKEN };
  const [protocol, clients, agents] = [{}, {}, {}];
  for (const [sdk, [cmd, ext]] of Object.entries(sdks)) {
    protocol[sdk] = JSON.parse(await must(cmd, [script(`protocol.${ext}`)], { env, clean: true }));
    const agent = await recorder();
    try {
      await must(cmd, [script(`client.${ext}`), agent.url], { env, clean: true, timeout: 60_000 });
      clients[sdk] = steady(agent.requests);
    } finally {
      agent.stop();
    }
    const { port, stop } = await startAgent(cmd, `agent.${ext}`, { env: { PATH: process.env.PATH, HOME: dir, ...env } });
    try {
      agents[sdk] = await answers(port);
    } finally {
      stop();
    }
  }
  return { files: { 'contract/protocol.json': protocol, 'contract/clients.json': clients, 'contract/agents.json': agents }, notes: [] };
}
