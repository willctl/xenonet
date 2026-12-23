// What the evals with real models share (stale-eval.mjs, drift-eval.mjs): a made-up shared context in a
// folder of its own, notes sent the way an app sends them, the real curator, and fresh Claude Code
// sessions that know only the memory. Nothing outside .tmp/ is written.

import { spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { rustBin } from '../test/impl.mjs';

export const repo = fileURLToPath(new URL('..', import.meta.url));
const EXE = process.platform === 'win32' ? '.exe' : '';
const rpc = (id, method, params) => JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n';
const init = rpc(1, 'initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'eval', version: '1' } });

/** The programs in `bin` (default: this checkout's build), at work in a new folder under .tmp/. `max`: how many model processes at once. */
export function realCurator(name, { bin = path.dirname(rustBin()), max = Infinity } = {}) {
  const cli = path.join(bin, `xenolith${EXE}`);
  const svc = path.join(bin, `xenolith-service${EXE}`);
  const pointer = fs.readFileSync(path.join(repo, 'protocol', 'POINTER.md'), 'utf8');
  fs.mkdirSync(path.join(repo, '.tmp'), { recursive: true });
  const W = fs.mkdtempSync(path.join(repo, '.tmp', `${name}-`));

  const run = (cmd, argv, env, input, ms = 240_000) => new Promise((ok) => {
    const p = spawn(cmd, argv, { env, stdio: ['pipe', 'pipe', 'pipe'], cwd: W });
    let o = '', e = '';
    p.stdout.on('data', (d) => (o += d)); p.stderr.on('data', (d) => (e += d));
    const k = setTimeout(() => p.kill(), ms);
    p.on('close', (c) => { clearTimeout(k); ok({ c, o, e }); });
    if (input?.hold) { p.stdin.write(input.text); setTimeout(() => p.stdin.end(), input.hold); } else p.stdin.end(input ?? '');
  });

  let busy = 0;
  const waiting = [];
  // "first" goes before what already waits: for the long chains, which decide how long a run takes.
  const model = async (first, ...a) => {
    if (busy >= max) await new Promise((go) => (first ? waiting.unshift(go) : waiting.push(go))); else busy++;
    try { return await run(...a); } finally { const next = waiting.shift(); if (next) next(); else busy--; }
  };

  return {
    W,
    /** A copy of the evals' made-up folder, and the environment that points the programs at it. */
    folder(id) {
      const d = path.join(W, id);
      fs.cpSync(`${repo}/eval/synthetic/wiki`, `${d}/wiki`, { recursive: true });
      fs.mkdirSync(`${d}/home`, { recursive: true });
      const env = { ...process.env, XENOLITH_DIR: `${d}/wiki`, XENOLITH_HOME: `${d}/home` };
      delete env.CLAUDECODE;
      return { wiki: `${d}/wiki`, home: `${d}/home`, env };
    },
    /** Sends a note, as an app does with context_log. */
    send: (env, note) => run(cli, ['serve'], env, { text: init + rpc(2, 'tools/call', { name: 'context_log', arguments: { app: 'claude-code', ...note } }), hold: 1200 }),
    /** Files what waits, and what that replaced on other pages. */
    file: (env, first) => model(first, svc, ['curator', '--once'], env),
    /** A cleanup's look at these pages. */
    clean: (env, slugs) => model(false, svc, ['curator', '--lint', ...slugs], env, null, 600_000),
    /** What a fresh session answers. */
    async ask(env, q) {
      const mcp = { mcpServers: { xenolith: { type: 'stdio', command: cli, args: ['serve'], env: { XENOLITH_DIR: env.XENOLITH_DIR, XENOLITH_HOME: env.XENOLITH_HOME } } } };
      const r = await model(false, 'claude', ['-p', '--model', 'claude-sonnet-5-6', '--effort', 'low', '--output-format', 'json', '--setting-sources', '', '--strict-mcp-config', '--mcp-config', JSON.stringify(mcp), '--allowedTools', 'mcp__xenolith', '--no-session-persistence', '--permission-mode', 'dontAsk', '--append-system-prompt', pointer], env, q);
      try { const j = JSON.parse(r.o); return String((Array.isArray(j) ? j.find((x) => x.type === 'result') : j).result || '').replace(/\n?Noted:.*$/s, '').trim(); } catch { return `(no answer: ${r.e.slice(-120)})`; }
    },
  };
}

/** Writes a page the way the curator does. */
export const writePage = (d, slug, title, type, summary, updated, body) => fs.writeFileSync(`${d}/pages/${slug}.md`, `---\ntitle: ${title}\ntype: ${type}\nsummary: "${summary}"\ntags: []\ncreated: 2026-01-10T10:00:00-05:00\nupdated: ${updated}T10:00:00-05:00\nupdated_by: curator\n---\n\n# ${title}\n\n${body}\n`);
/** What a page says now: without its frontmatter and its History. */
export const strip = (t) => t.replace(/^---\n[\s\S]*?\n---\n/, '').replace(/\n## History\n[\s\S]*?(?=\n## |$)/i, '');
